//! Engine tests for saving a form, against the real PDFium library: a save without some pages
//! keeps nothing of them, and the pages it keeps stay fillable.

mod common;

use common::form::{has_ink, summary};
use common::raw_pdf::{raw_pdf, stream};
use egui::{Rect, pos2};
use folio::doc::{PageRef, SourceId};
use folio::engine::{Fill, FillValue, Library};

/// Whether the PDF `bytes` holds `text`, in its streams too, which PDFium compresses.
fn contains(bytes: &[u8], text: &[u8]) -> bool {
    let mut doc = lopdf::Document::load_mem(bytes).unwrap();
    doc.decompress();
    let mut unpacked = Vec::new();
    doc.save_to(&mut unpacked).unwrap();
    unpacked.windows(text.len()).any(|w| w == text)
}

fn fill_text(lib: &mut Library, id: SourceId, index: u32, text: &str) -> SourceId {
    let fill = Fill {
        index,
        annot: 0,
        value: FillValue::Text(text.into()),
    };
    lib.fill(id, &fill).unwrap().id
}

/// A form of two pages, each with a text field. Page 2 prints a line of its own, and its field
/// has a value that is worked out from others. The form's XFA copy holds the values too, and its
/// tags, as a tagged PDF has, refer to that field and describe it. A bookmark and a named place
/// lead to page 2, and an article runs from page 1 to page 2.
fn two_page_form() -> Vec<u8> {
    form_listing("3 0 R 4 0 R", 2)
}

/// The form of `two_page_form`, with `kids` and `count` in its list of pages.
fn form_listing(kids: &str, count: usize) -> Vec<u8> {
    let text = stream("", b"BT /F1 12 Tf 72 720 Td (PAGE-TWO-TEXT) Tj ET");
    let xfa = stream("", b"<xfa:datasets><data><id>ID-NUMBER-1234</id></data></xfa:datasets>");
    let list = format!("<< /Type /Pages /Kids [{kids}] /Count {count} /MediaBox [0 0 612 792] >>");
    raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /Outlines 11 0 R /Names << /Dests 13 0 R >> /StructTreeRoot 9 0 R /MarkInfo << /Marked true >> /Threads [14 0 R]           /AcroForm << /Fields [5 0 R 6 0 R] /CO [6 0 R] /XFA 8 0 R           /DA (/Helv 12 Tf 0 g) /DR << /Font << /Helv << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >> >>",
        list.as_bytes(),
        b"<< /Type /Page /Parent 2 0 R /Annots [5 0 R] /B [15 0 R] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [6 0 R] /B [16 0 R] /Contents 7 0 R          /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /F 4 /P 3 0 R /Rect [72 700 300 724] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (id) /V (ID-NUMBER-1234) /F 4 /P 4 0 R           /Rect [72 650 300 674] >>",
        &text,
        &xfa,
        b"<< /Type /StructTreeRoot /K 10 0 R >>",
        b"<< /Type /StructElem /S /Form /P 9 0 R /Pg 4 0 R /Alt (PAGE-TWO-ALT) /K << /Type /OBJR /Obj 6 0 R /Pg 4 0 R >> >>",
        b"<< /Type /Outlines /First 12 0 R /Last 12 0 R /Count 1 >>",
        b"<< /Title (PAGE-TWO-BOOKMARK) /Parent 11 0 R /Dest [4 0 R /Fit] >>",
        b"<< /Names [(PAGE-TWO-PLACE) [4 0 R /Fit]] >>",
        b"<< /Type /Thread /F 15 0 R /I << /Title (PAGE-TWO-THREAD) >> >>",
        b"<< /Type /Bead /T 14 0 R /N 16 0 R /V 16 0 R /P 3 0 R /R [72 72 540 720] >>",
        b"<< /Type /Bead /T 14 0 R /N 15 0 R /V 15 0 R /P 4 0 R /R [72 72 540 720] >>",
    ])
}

/// A saved form keeps nothing of a page the user removed, or of a value typed over.
#[test]
fn a_saved_form_keeps_nothing_of_removed_pages_or_replaced_values() {
    let mut lib = Library::new().unwrap();
    let id = lib.open_bytes(two_page_form()).unwrap().id;
    // Nothing filled in, so only the removed page takes out the XFA copy.
    let unfilled = lib.build(&[PageRef::new(id, 0)]).unwrap();
    let page_two = [
        "PAGE-TWO-TEXT",
        "ID-NUMBER-1234",
        "PAGE-TWO-ALT",
        "PAGE-TWO-BOOKMARK",
        "PAGE-TWO-PLACE",
        "PAGE-TWO-THREAD",
    ];
    for gone in page_two {
        assert!(
            !contains(&unfilled, gone.as_bytes()),
            "{gone} is not in the unfilled file"
        );
    }
    let first = fill_text(&mut lib, id, 0, "FIRST-ANSWER");
    let second = fill_text(&mut lib, first, 0, "SECOND-ANSWER");
    let saved = lib.build(&[PageRef::new(second, 0)]).unwrap();
    for gone in ["PAGE-TWO-TEXT", "ID-NUMBER-1234", "FIRST-ANSWER"] {
        assert!(!contains(&saved, gone.as_bytes()), "{gone} is not in the file");
    }
    let saved = lib.open_bytes(saved).unwrap();
    assert!(saved.form);
    assert_eq!(saved.sizes.len(), 1);
    let fields = summary(&lib, saved.id, 0);
    assert_eq!(
        fields.iter().map(|f| (f.0.as_str(), f.2.as_str())).collect::<Vec<_>>(),
        [("name", "SECOND-ANSWER")]
    );
}

/// A removed page's field goes from a saved form even when its widget names no page, or names a
/// kept page by mistake: the widget is in the removed page's annotations.
#[test]
fn a_removed_pages_field_goes_whatever_page_its_widget_names() {
    for named in ["", "/P 3 0 R"] {
        let gone = format!(
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (ssn) /V (SSN-123-45) /F 4 {named} /Rect [72 650 300 674] >>"
        );
        let pdf = raw_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R] >> >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
            b"<< /Type /Page /Parent 2 0 R /Annots [5 0 R] >>",
            b"<< /Type /Page /Parent 2 0 R /Annots [6 0 R] >>",
            b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /F 4 /Rect [72 700 300 724] >>",
            gone.as_bytes(),
        ]);
        let mut lib = Library::new().unwrap();
        let id = lib.open_bytes(pdf).unwrap().id;
        let saved = lib.build(&[PageRef::new(id, 0)]).unwrap();
        assert!(!contains(&saved, b"SSN-123-45"), "widget with {named:?}");
        let saved = lib.open_bytes(saved).unwrap().id;
        assert_eq!(summary(&lib, saved, 0).len(), 1, "the kept field stays");
    }
}

/// Issue #14: a form page that shows twice does not cost the pages next to it their fields.
#[test]
fn pages_next_to_a_page_that_shows_twice_keep_their_fields() {
    let pdf = raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R 7 0 R 8 0 R] >> >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [6 0 R] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [7 0 R] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [8 0 R] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (a) /F 4 /P 3 0 R /Rect [72 700 300 724] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (b) /F 4 /P 4 0 R /Rect [72 700 300 724] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (c) /F 4 /P 5 0 R /Rect [72 700 300 724] >>",
    ]);
    let mut lib = Library::new().unwrap();
    let id = lib.open_bytes(pdf).unwrap().id;
    let pages = [1, 0, 1, 2].map(|i| PageRef::new(id, i));
    let saved = lib.open_bytes(lib.build(&pages).unwrap()).unwrap();
    for (index, name) in [(1, "a"), (3, "c")] {
        let fields = summary(&lib, saved.id, index);
        assert_eq!(fields.first().map(|f| f.0.as_str()), Some(name), "page {index}");
        // The field is still in the form, so it can be filled in.
        fill_text(&mut lib, saved.id, index, "x");
    }
}

/// A form whose list of pages is damaged, so the removed page's fields cannot be taken out, is not
/// saved without that page; it is saved as it is when no page is removed.
#[test]
fn a_damaged_form_is_not_saved_with_what_is_left_of_a_removed_page() {
    // The list names a page that is not in the file; PDFium reads two pages, lopdf another number.
    let mut lib = Library::new().unwrap();
    let id = lib.open_bytes(form_listing("3 0 R 4 0 R 99 0 R", 2)).unwrap().id;
    let first = PageRef::new(id, 0);
    let error = lib.build(&[first]).unwrap_err();
    assert!(error.contains("removed"), "{error}");
    assert!(lib.build(&[first, PageRef::new(id, 1)]).is_ok());
}

/// A damaged list of fields that names what is not a field, here the drawing of a kept page,
/// loses that thing from the list only, so the saved page still shows it.
#[test]
fn a_save_without_a_page_keeps_what_a_damaged_list_of_fields_names_besides_fields() {
    let ink = stream("", b"0 g 0 0 612 792 re f");
    let pdf = raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R] >> >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [7 0 R] /Contents 6 0 R >>",
        b"<< /Type /Page /Parent 2 0 R >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (gone) /F 4 /P 4 0 R /Rect [72 700 300 724] >>",
        &ink,
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (kept) /F 4 /P 3 0 R /Rect [72 650 300 674] >>",
    ]);
    let mut lib = Library::new().unwrap();
    let id = lib.open_bytes(pdf).unwrap().id;
    let saved = lib.build(&[PageRef::new(id, 0)]).unwrap();
    let saved = lib.open_bytes(saved).unwrap().id;
    let middle = Rect::from_min_max(pos2(300.0, 300.0), pos2(310.0, 310.0));
    assert!(has_ink(&lib, PageRef::new(saved, 0), middle), "the page is still black");
}

/// A form saved with all its pages keeps its XFA copy, which some viewers need.
#[test]
fn a_form_saved_with_all_its_pages_keeps_the_xfa_form() {
    let mut lib = Library::new().unwrap();
    let id = lib.open_bytes(two_page_form()).unwrap().id;
    let saved = lib.build(&[PageRef::new(id, 1), PageRef::new(id, 0)]).unwrap();
    assert!(contains(&saved, b"/XFA"));
}

/// A form whose page takes its size and turn from a page list below the top one keeps them when
/// it is saved.
#[test]
fn a_saved_form_keeps_what_its_pages_take_from_the_page_list() {
    let pdf = raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Pages /Parent 2 0 R /Kids [4 0 R] /Count 1 /MediaBox [0 0 300 500] /Rotate 90 >>",
        b"<< /Type /Page /Parent 3 0 R /Annots [5 0 R] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /F 4 /P 4 0 R /Rect [20 20 200 44] >>",
    ]);
    let mut lib = Library::new().unwrap();
    let opened = lib.open_bytes(pdf).unwrap();
    let saved = lib
        .open_bytes(lib.build(&[PageRef::new(opened.id, 0)]).unwrap())
        .unwrap();
    assert_eq!(saved.sizes, opened.sizes);
}

/// Filling in a field takes out the form's XFA copy, which some viewers show instead.
#[test]
fn filling_in_a_field_removes_the_xfa_form() {
    let pdf = raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /XFA 5 0 R >> >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [4 0 R] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /F 4 /P 3 0 R /Rect [72 700 300 724] >>",
        &stream("", b"<xdp:xdp/>"),
    ]);
    let mut lib = Library::new().unwrap();
    let id = lib.open_bytes(pdf).unwrap().id;
    let filled = fill_text(&mut lib, id, 0, "Ann");
    let saved = lib.build(&[PageRef::new(filled, 0)]).unwrap();
    assert!(!contains(&saved, b"/XFA") && !contains(&saved, b"xdp:xdp"));
}
