//! Engine tests for form fields, against the real PDFium library: reading fields, filling them
//! in, and saving a filled form that stays a form. Saves without some pages are tested in
//! `engine_form_save.rs`.

mod common;

use common::form::{Summary, form_pdf, has_ink, summary};
use common::raw_pdf::{raw_pdf, stream};
use egui::{Rect, pos2};
use folio::doc::{PageRef, SourceId};
use folio::engine::{FieldKind, Fill, FillValue, Library, PageSize};

fn text() -> FieldKind {
    FieldKind::Text {
        multiline: false,
        password: false,
    }
}

/// Page 1's fields, with the text of "name" and "city", the radio button that is on (0 or 1),
/// the check box, and the chosen color.
fn page_one(name: &str, agree: bool, radio: usize, city: &str, color: &str) -> Vec<Summary> {
    let colors = FieldKind::Choice {
        options: vec!["Red".into(), "Green".into()],
        list: false,
    };
    vec![
        ("name".into(), text(), name.into(), false),
        ("agree".into(), FieldKind::Check, String::new(), agree),
        ("choice".into(), FieldKind::Radio, String::new(), radio == 0),
        ("choice".into(), FieldKind::Radio, String::new(), radio == 1),
        ("city".into(), text(), city.into(), false),
        ("color".into(), colors, color.into(), false),
        ("sig".into(), FieldKind::Signature, String::new(), false),
    ]
}

#[test]
fn fields_are_read_with_their_kind_value_and_place() {
    let mut lib = Library::new().unwrap();
    let opened = lib.open_bytes(form_pdf()).unwrap();
    assert!(opened.form);
    assert_eq!(summary(&lib, opened.id, 0), page_one("", false, 0, "", "Red"));
    assert_eq!(
        summary(&lib, opened.id, 1),
        [("city".into(), text(), String::new(), false)]
    );
    let name = &lib.fields(opened.id, 0).unwrap()[0];
    assert_eq!((name.annot, name.read_only), (0, false));
    let expected = Rect::from_min_max(pos2(72.0, 68.0), pos2(300.0, 92.0));
    assert!((name.rect.min - expected.min).length() < 0.5 && (name.rect.max - expected.max).length() < 0.5);
    let blank = lib
        .blank_pdf(&[PageSize {
            width: 612.0,
            height: 792.0,
        }])
        .unwrap();
    assert!(!lib.open_bytes(blank).unwrap().form);
}

/// Issue #14: a filled field gets its value for all its widgets, on every page; a radio button
/// turns the others of its group off. A save keeps the form: the fields can still be filled,
/// even after the pages were reordered and a page of another PDF was added.
#[test]
fn filled_fields_show_their_values_and_a_save_keeps_the_form() {
    let mut lib = Library::new().unwrap();
    let mut id = lib.open_bytes(form_pdf()).unwrap().id;
    let name_rect = Rect::from_min_max(pos2(72.0, 68.0), pos2(300.0, 92.0));
    assert!(!has_ink(&lib, PageRef::new(id, 0), name_rect));
    let fills = [
        (0, 0, FillValue::Text("Zoë Lee".into())),
        (0, 1, FillValue::On(true)),
        (0, 3, FillValue::On(true)),
        (1, 0, FillValue::Text("Oslo".into())),
        (0, 5, FillValue::Choice("Green".into())),
    ];
    for (index, annot, value) in fills {
        id = lib.fill(id, &Fill { index, annot, value }).unwrap().id;
    }
    let filled = page_one("Zoë Lee", true, 1, "Oslo", "Green");
    assert_eq!(summary(&lib, id, 0), filled);
    assert_eq!(summary(&lib, id, 1)[0].2, "Oslo");
    assert!(has_ink(&lib, PageRef::new(id, 0), name_rect), "the filled text shows");
    saved_form_stays_fillable(&mut lib, id, &filled, name_rect);
}

/// Saves the filled form after reordering its pages and adding a page of another PDF, and
/// fills a field of the saved copy.
fn saved_form_stays_fillable(lib: &mut Library, id: SourceId, filled: &[Summary], name_rect: Rect) {
    let blank = lib
        .blank_pdf(&[PageSize {
            width: 612.0,
            height: 792.0,
        }])
        .unwrap();
    let blank = lib.open_bytes(blank).unwrap().id;
    let pages = [PageRef::new(id, 1), PageRef::new(blank, 0), PageRef::new(id, 0)];
    let saved = lib.open_bytes(lib.build(&pages).unwrap()).unwrap();
    assert!(saved.form);
    assert_eq!(saved.sizes.len(), 3);
    assert_eq!(summary(lib, saved.id, 2), filled);
    assert_eq!(summary(lib, saved.id, 0)[0].2, "Oslo");
    assert!(
        has_ink(lib, PageRef::new(saved.id, 2), name_rect),
        "the saved text shows"
    );

    let again = lib
        .fill(
            saved.id,
            &Fill {
                index: 2,
                annot: 2,
                value: FillValue::On(true),
            },
        )
        .unwrap();
    assert_eq!(summary(lib, again.id, 2), page_one("Zoë Lee", true, 0, "Oslo", "Green"));
}

/// A check box turns off again, and a field that cannot be found is reported, not guessed.
#[test]
fn a_check_box_turns_off_and_a_missing_field_is_an_error() {
    let mut lib = Library::new().unwrap();
    let id = lib.open_bytes(form_pdf()).unwrap().id;
    let on = lib
        .fill(
            id,
            &Fill {
                index: 0,
                annot: 1,
                value: FillValue::On(true),
            },
        )
        .unwrap()
        .id;
    let off = lib
        .fill(
            on,
            &Fill {
                index: 0,
                annot: 1,
                value: FillValue::On(false),
            },
        )
        .unwrap()
        .id;
    assert!(!summary(&lib, off, 0)[1].3);
    let missing = Fill {
        index: 0,
        annot: 40,
        value: FillValue::On(true),
    };
    assert!(lib.fill(id, &missing).is_err());
}

/// Radio buttons of one group that share an "on" look turn on one at a time, unless the form
/// says they go on and off together.
#[test]
fn radio_buttons_with_the_same_look_turn_on_together_only_when_the_form_says_so() {
    let on = "/AP << /N << /Yes 6 0 R /Off 6 0 R >> >>";
    let (radio, unison) = (1 << 15, (1 << 15) | (1 << 25));
    // (the flags of the group, the flags of the field above it, whether both go on); flags kept
    // in an object of their own are read from there.
    let cases = [
        (Some(radio.to_string()), None, false),
        (Some(unison.to_string()), None, true),
        (None, Some(radio), false),
        (Some("9 0 R".into()), None, false),
    ];
    for (flags, above, together) in cases {
        let flags = flags.map_or(String::new(), |f| format!("/Ff {f}"));
        let above = above.map_or(String::new(), |f| format!("/Ff {f}"));
        let group = format!("<< /FT /Btn {flags} /T (pick) /Parent 8 0 R /Kids [4 0 R 5 0 R] >>");
        let parent = format!("<< /T (form) {above} /Kids [7 0 R] >>");
        let one = format!("<< /Type /Annot /Subtype /Widget /Parent 7 0 R /F 4 /Rect [72 700 92 720] {on} >>");
        let two = format!("<< /Type /Annot /Subtype /Widget /Parent 7 0 R /F 4 /Rect [72 650 92 670] {on} >>");
        let pdf = raw_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [8 0 R] >> >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>",
            b"<< /Type /Page /Parent 2 0 R /Annots [4 0 R 5 0 R] >>",
            one.as_bytes(),
            two.as_bytes(),
            &stream("/Type /XObject /Subtype /Form /BBox [0 0 20 20]", b"0 g 0 0 20 20 re f"),
            group.as_bytes(),
            parent.as_bytes(),
            radio.to_string().as_bytes(),
        ]);
        let mut lib = Library::new().unwrap();
        let id = lib.open_bytes(pdf).unwrap().id;
        let fill = Fill {
            index: 0,
            annot: 0,
            value: FillValue::On(true),
        };
        let filled = lib.fill(id, &fill).unwrap().id;
        let ons: Vec<bool> = summary(&lib, filled, 0).iter().map(|f| f.3).collect();
        assert_eq!(ons, [true, together], "{flags} {above}");
    }
}
