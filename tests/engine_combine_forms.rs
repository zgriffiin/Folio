//! Engine tests, against the real PDFium library, for saving pages of several forms in one PDF:
//! the fields of every form can still be filled in (#39).

mod common;

use common::form::{form_pdf, has_ink, summary};
use common::raw_pdf::{contains, raw_pdf, stream};
use egui::{Rect, pos2};
use folio::doc::{PageRef, SourceId};
use folio::engine::{Fill, FillValue, Library};
use lopdf::{Document, Object};

fn fill(lib: &mut Library, source: SourceId, index: u32, annot: u32, value: FillValue) -> SourceId {
    lib.fill(source, &Fill { index, annot, value }).unwrap().id
}

fn text(value: &str) -> FillValue {
    FillValue::Text(value.into())
}

fn names(lib: &Library, source: SourceId, index: u32) -> Vec<String> {
    summary(lib, source, index).into_iter().map(|f| f.0).collect()
}

/// A form with the fields "name" and, in the group "home", "city" on page 1, and in the same group
/// "SECRET-FIELD" on page 2. Its fields are typed in a font of its own called Helv, which is Courier.
fn other_form() -> Vec<u8> {
    raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R] /CO [8 0 R 7 0 R] /NeedAppearances true \
          /DA (/Helv 10 Tf 0 g) /DR << /Font << /Helv 9 0 R >> >> >> >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [5 0 R 10 0 R 7 0 R] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [8 0 R] /Contents 11 0 R >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (Bea) /F 4 /P 3 0 R /Rect [72 700 300 724] \
          /A << /S /GoTo /D [4 0 R /Fit] >> >>",
        b"<< /T (home) /FT /Tx /Kids [7 0 R 8 0 R] >>",
        b"<< /Type /Annot /Subtype /Widget /Parent 6 0 R /T (city) /F 4 /P 3 0 R /Rect [72 650 300 674] \
          /A << /S /ResetForm /Fields [8 0 R] >> >>",
        b"<< /Type /Annot /Subtype /Widget /Parent 6 0 R /T (SECRET-FIELD) /V (SECRET-VALUE) /F 4 /P 4 0 R \
          /Rect [72 650 300 674] >>",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
        b"<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] >>",
        &stream("", b"% SECRET-PAGE"),
    ])
}

/// Issue #39: pages of two forms in one PDF. Both forms' fields are listed, keep their values, and
/// can be filled in, each on its own, and nothing of the page left out comes along.
#[test]
fn the_fields_of_two_forms_can_both_be_filled_in_after_a_save() {
    let mut lib = Library::new().unwrap();
    let a = lib.open_bytes(form_pdf()).unwrap().id;
    let b = lib.open_bytes(other_form()).unwrap().id;
    let bytes = lib
        .build(&[PageRef::new(a, 0), PageRef::new(b, 0), PageRef::new(a, 1)])
        .unwrap();
    for gone in [&b"SECRET-FIELD"[..], b"SECRET-VALUE", b"SECRET-PAGE"] {
        assert!(!contains(&bytes, gone), "{}", String::from_utf8_lossy(gone));
    }
    let saved = lib.open_bytes(bytes).unwrap().id;
    let first = names(&lib, saved, 0);
    assert_eq!(first, names(&lib, a, 0), "the fields of the first form");
    let fields = summary(&lib, saved, 1);
    let fields: Vec<_> = fields.iter().map(|f| (f.0.as_str(), f.2.as_str())).collect();
    assert_eq!(
        fields,
        [("name_2", "Bea"), ("home.city", "")],
        "the fields of the second form"
    );

    // Each "name" field is filled in on its own.
    let filled = fill(&mut lib, saved, 0, 0, text("Ann"));
    let filled = fill(&mut lib, filled, 1, 0, text("Cid"));
    let filled = fill(&mut lib, filled, 1, 2, text("Oslo"));
    let filled = fill(&mut lib, filled, 0, 2, FillValue::On(true));
    let again = lib.build(&[0, 1, 2].map(|i| PageRef::new(filled, i))).unwrap();
    let again = lib.open_bytes(again).unwrap().id;
    let values = |index| -> Vec<String> { summary(&lib, again, index).into_iter().map(|f| f.2).collect() };
    assert_eq!(values(0)[0], "Ann");
    assert_eq!(values(1), ["Cid", "Oslo"]);
    let city = Rect::from_min_max(pos2(72.0, 118.0), pos2(300.0, 142.0));
    assert!(has_ink(&lib, PageRef::new(again, 1), city), "the new value shows");
}

/// The second form's fields keep their font, though the first form has another one of that name, and
/// the form's order of worked out fields holds the ones that came along.
#[test]
fn copied_fields_keep_their_font_and_their_place_in_the_calculation() {
    let mut lib = Library::new().unwrap();
    let a = lib.open_bytes(form_pdf()).unwrap().id;
    let b = lib.open_bytes(other_form()).unwrap().id;
    let bytes = lib.build(&[0, 1].map(|i| PageRef::new(a, i))).unwrap();
    let whole = Document::load_mem(&bytes).unwrap();
    assert!(
        !whole
            .catalog()
            .unwrap()
            .get(b"AcroForm")
            .unwrap()
            .as_dict()
            .is_ok_and(|f| f.has(b"CO"))
    );

    let pages = [PageRef::new(a, 0), PageRef::new(a, 1), PageRef::new(b, 0)];
    let doc = Document::load_mem(&lib.build(&pages).unwrap()).unwrap();
    let at = |object: &Object| doc.dereference(object).unwrap().1.clone();
    let form = at(doc.catalog().unwrap().get(b"AcroForm").unwrap());
    let form = form.as_dict().unwrap();
    let fields = at(form.get(b"Fields").unwrap());
    let name = at(&fields.as_array().unwrap()[6]);
    let look = name.as_dict().unwrap().get(b"DA").unwrap().as_str().unwrap().to_vec();
    let look = String::from_utf8(look).unwrap();
    let font = look
        .strip_prefix('/')
        .and_then(|l| l.strip_suffix(" 10 Tf 0 g"))
        .unwrap();
    assert_ne!(font, "Helv", "the name is taken");
    let fonts = at(at(form.get(b"DR").unwrap()).as_dict().unwrap().get(b"Font").unwrap());
    let base = |name: &str| {
        let font = at(fonts.as_dict().unwrap().get(name.as_bytes()).unwrap());
        font.as_dict()
            .unwrap()
            .get(b"BaseFont")
            .unwrap()
            .as_name()
            .unwrap()
            .to_vec()
    };
    assert_eq!((base("Helv"), base(font)), (b"Helvetica".to_vec(), b"Courier".to_vec()));
    let order = at(form.get(b"CO").unwrap());
    assert_eq!(order.as_array().unwrap().len(), 1, "only the city field came along");
}

/// A button that clears its form names the fields it clears. When a field gets another name because
/// the first form has that one, the button clears its own field, not the first form's.
#[test]
fn a_button_that_clears_fields_follows_their_new_names() {
    let other = raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R] >> >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [4 0 R 5 0 R] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /F 4 /P 3 0 R /Rect [72 700 300 724] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Btn /Ff 65536 /T (clear) /F 4 /P 3 0 R /Rect [72 650 300 674] \
          /A 6 0 R >>",
        b"<< /S /Hide /T (name) /Next << /S /ResetForm /Fields 7 0 R >> >>",
        b"[(name) 8 0 R (other)]",
        b"(name.part)",
    ]);
    let mut lib = Library::new().unwrap();
    let a = lib.open_bytes(form_pdf()).unwrap().id;
    let b = lib.open_bytes(other.clone()).unwrap().id;
    let c = lib.open_bytes(other).unwrap().id;
    let pages = [(a, 0), (a, 1), (b, 0), (c, 0)].map(|(source, index)| PageRef::new(source, index));
    let bytes = lib.build(&pages).unwrap();
    let doc = Document::load_mem(&bytes).unwrap();
    let kind = |object: &&Object| {
        object
            .as_dict()
            .is_ok_and(|d| d.get(b"S").and_then(Object::as_name).is_ok_and(|s| s == b"Hide"))
    };
    let text = |object: &Object| lopdf::decode_text_string(doc.dereference(object).unwrap().1).unwrap();
    let mut buttons: Vec<Vec<String>> = Vec::new();
    for hide in doc.objects.values().filter(kind) {
        let hide = hide.as_dict().unwrap();
        let reset = hide.get(b"Next").unwrap().as_dict().unwrap();
        let fields = doc.dereference(reset.get(b"Fields").unwrap()).unwrap().1;
        let fields = fields.as_array().unwrap();
        buttons.push([hide.get(b"T").unwrap()].into_iter().chain(fields).map(text).collect());
    }
    buttons.sort();
    let second = ["name_2", "name_2", "name_2.part", "other"];
    let third = ["name_3", "name_3", "name_3.part", "other"];
    assert_eq!(
        buttons,
        [second, third],
        "each button is for the fields of its own form"
    );
}

/// A part of the second form's page list does not say what it is, which is read in two ways. Each
/// page still gets its own fields.
#[test]
fn pages_of_an_unusual_page_list_keep_their_own_fields() {
    let mut lib = Library::new().unwrap();
    let a = lib.open_bytes(form_pdf()).unwrap().id;
    let field = |name: &str, page: u32| {
        format!(
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T ({name}) /V ({name}) /F 4 /P {page} 0 R /Rect [72 700 300 724] >>"
        )
    };
    let fields = [field("one", 4), field("two", 5), field("three", 6)];
    let b = raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [7 0 R 8 0 R 9 0 R] >> >>",
        b"<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 3 /MediaBox [0 0 612 792] >>",
        b"<< /Parent 2 0 R /Kids [4 0 R 5 0 R] /Count 2 >>",
        b"<< /Type /Page /Parent 3 0 R /Annots [7 0 R] >>",
        b"<< /Type /Page /Parent 3 0 R /Annots [8 0 R] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [9 0 R] >>",
        fields[0].as_bytes(),
        fields[1].as_bytes(),
        fields[2].as_bytes(),
    ]);
    let b = lib.open_bytes(b).unwrap().id;
    for (index, name) in (0..).zip(["one", "two", "three"]) {
        let pages = [PageRef::new(a, 0), PageRef::new(a, 1), PageRef::new(b, index)];
        let saved = lib.build(&pages).unwrap();
        let saved = lib.open_bytes(saved).unwrap().id;
        assert_eq!(names(&lib, saved, 2), [name]);
    }
}

/// A radio button group, a check box, a list, and a field on two pages keep working when their form
/// is not the one with the most pages; a page that shows twice has its fields once.
#[test]
fn every_kind_of_field_comes_along() {
    let mut lib = Library::new().unwrap();
    let a = lib.open_bytes(other_form()).unwrap().id;
    let b = lib.open_bytes(form_pdf()).unwrap().id;
    let places = [(a, 0), (a, 1), (b, 1), (b, 0), (a, 0), (b, 1), (a, 1)];
    let pages = places.map(|(source, index)| PageRef::new(source, index));
    let saved = lib.build(&pages).unwrap();
    let saved = lib.open_bytes(saved).unwrap().id;
    let names = names(&lib, saved, 3);
    assert_eq!(names, ["name_2", "agree", "choice", "choice", "city", "color", "sig"]);
    let filled = fill(&mut lib, saved, 3, 1, FillValue::On(true));
    let filled = fill(&mut lib, filled, 3, 3, FillValue::On(true));
    let filled = fill(&mut lib, filled, 3, 5, FillValue::Choice("Green".into()));
    let filled = fill(&mut lib, filled, 3, 4, text("Rome"));
    let fields = summary(&lib, filled, 3);
    let on: Vec<bool> = fields.iter().map(|f| f.3).collect();
    assert_eq!(
        &on[1..4],
        [true, false, true],
        "the check box, and the second radio button"
    );
    assert_eq!((fields[4].2.as_str(), fields[5].2.as_str()), ("Rome", "Green"));
    assert_eq!(summary(&lib, filled, 2)[0].2, "Rome", "the same field on another page");
}

/// Pages of a form keep their fields next to pages of a PDF without one, and next to a form that
/// lists no fields yet.
#[test]
fn a_form_without_fields_takes_in_the_fields_of_another() {
    let empty = raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] >> >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R >>",
        b"<< /Type /Page /Parent 2 0 R >>",
    ]);
    let mut lib = Library::new().unwrap();
    let a = lib.open_bytes(empty).unwrap().id;
    let b = lib.open_bytes(other_form()).unwrap().id;
    let saved = lib
        .build(&[PageRef::new(a, 0), PageRef::new(b, 0), PageRef::new(a, 1)])
        .unwrap();
    let saved = lib.open_bytes(saved).unwrap().id;
    let filled = fill(&mut lib, saved, 1, 0, text("Ann"));
    assert_eq!(summary(&lib, filled, 1)[0].2, "Ann");
}
