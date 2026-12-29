//! Markups in PDFs that are written in different ways, through real PDFium, and pages drawn while a
//! markup is made.

mod common;

use common::form::{form_pdf, has_ink};
use common::raw_pdf::{contains, raw_pdf, stream};
use egui::{Rect, pos2, vec2};
use folio::doc::{PageRef, SourceId};
use folio::engine::{Change, Library, MarkupChange, NewMarkup, Shape, Way};
use folio::worker::{Command, RenderKey, Reply, Worker};
use lopdf::encryption::crypt_filters::{Aes128CryptFilter, CryptFilter};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn change(lib: &mut Library, source: SourceId, change: MarkupChange) -> SourceId {
    lib.change(source, &Change::Markup(change)).unwrap().id
}

fn highlight(x0: f32, y0: f32, x1: f32, y1: f32) -> Shape {
    Shape::Highlight(vec![Rect::from_min_max(pos2(x0, y0), pos2(x1, y1))])
}

/// The form with its objects packed together and listed in a stream, as newer programs write it.
fn packed_form() -> Vec<u8> {
    let mut out = Vec::new();
    let mut doc = lopdf::Document::load_mem(&form_pdf()).unwrap();
    doc.save_modern(&mut out).unwrap();
    out
}

/// Two pages with a blue square each, and a line after it that draws nothing. The length of the
/// drawing of page 2 is `length`.
fn drawn_pdf(length: &str) -> Vec<u8> {
    let square = "stream\n0 0 1 rg 100 100 200 200 re f\n% The rest of the drawing\nendstream";
    let pages = ["3 0 R 4 0 R", "5 0 R", "6 0 R", "56", length];
    let [kids, one, two, first, second] = pages;
    raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        format!("<< /Type /Pages /Kids [{kids}] /Count 2 /MediaBox [0 0 612 792] >>").as_bytes(),
        format!("<< /Type /Page /Parent 2 0 R /Contents {one} >>").as_bytes(),
        format!("<< /Type /Page /Parent 2 0 R /Contents {two} >>").as_bytes(),
        format!("<< /Length {first} >>\n{square}").as_bytes(),
        format!("<< /Length {second} >>\n{square}").as_bytes(),
    ])
}

/// The PDF of `drawn_pdf`, in which page 2 also refers to the objects `more`, and `extra` is there.
fn drawn_pdf_with(more: &[u32], extra: Option<u32>) -> Vec<u8> {
    let mut doc = lopdf::Document::load_mem(&drawn_pdf("56")).unwrap();
    let parts: Vec<lopdf::Object> = [&[6], more].concat().iter().map(|&id| (id, 0).into()).collect();
    doc.get_dictionary_mut((4, 0)).unwrap().set("Contents", parts);
    let stream = lopdf::Stream::new(lopdf::Dictionary::new(), Vec::new());
    doc.objects.extend(extra.map(|id| ((id, 0), stream.into())));
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// `bytes`, encrypted as a PDF is that opens without a password but restricts what may be done, and
/// then with the last `cut` bytes of the drawing of page 2 gone.
fn restricted(bytes: &[u8], aes: bool, cut: usize) -> Vec<u8> {
    let mut doc = lopdf::Document::load_mem(bytes).unwrap();
    doc.trailer.set("ID", vec![lopdf::Object::string_literal("a"); 2]);
    let (owner_password, user_password) = ("owner", "");
    let permissions = lopdf::Permissions::PRINTABLE;
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes128CryptFilter);
    let version = if aes {
        lopdf::EncryptionVersion::V4 {
            document: &doc,
            encrypt_metadata: true,
            crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
            stream_filter: b"StdCF".to_vec(),
            string_filter: b"StdCF".to_vec(),
            owner_password,
            user_password,
            permissions,
        }
    } else {
        lopdf::EncryptionVersion::V2 {
            document: &doc,
            owner_password,
            user_password,
            key_length: 128,
            permissions,
        }
    };
    let state = lopdf::EncryptionState::try_from(version).unwrap();
    doc.encrypt(&state).unwrap();
    if cut > 0 {
        let drawing = doc
            .get_object_mut((6, 0))
            .and_then(lopdf::Object::as_stream_mut)
            .unwrap();
        let left = drawing.content.len() - cut;
        drawing.set_content(drawing.content[..left].to_vec());
    }
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// `bytes`, a PDF whose table of objects comes last, with one byte less at the end of each line of
/// that table. Many programs write it so.
fn with_short_lines(bytes: &[u8]) -> Vec<u8> {
    let table = bytes.windows(6).rposition(|w| w == b"\nxref\n").unwrap();
    let text = String::from_utf8(bytes[table..].to_vec()).unwrap();
    let text = text.replace(" \n", "\n");
    [&bytes[..table], text.as_bytes()].concat()
}

/// `bytes`, a PDF of `all` objects, with only the first `listed` ones in its table and short lines
/// there, so PDFium looks for the others.
fn with_table_of(listed: usize, all: usize, bytes: &[u8]) -> Vec<u8> {
    let text = String::from_utf8(with_short_lines(bytes)).unwrap();
    let text = text
        .replace(&format!("xref\n0 {}\n", all + 1), &format!("xref\n0 {}\n", listed + 1))
        .replace(&format!("/Size {}", all + 1), &format!("/Size {}", listed + 1));
    let end = text.rfind("\ntrailer").unwrap();
    let lines: usize = text[..end]
        .rsplit('\n')
        .take(all - listed)
        .map(|line| line.len() + 1)
        .sum();
    [&text[..end - lines], &text[end..]].concat().into_bytes()
}

/// Two pages. The drawing of page 2 is in a list, and neither is in the table.
fn hidden_drawing_pdf() -> Vec<u8> {
    let objects: [&[u8]; 7] = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R >>",
        b"<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
        b"null",
        b"[7 0 R]",
        &stream("", b"0 0 1 rg 100 100 200 200 re f"),
    ];
    with_table_of(5, objects.len(), &raw_pdf(&objects))
}

/// A markup goes at the end of a PDF, unless the PDF is too damaged for that; then it is written
/// again. Either way it can be added, changed and deleted, and the rest of the PDF stays as it was,
/// also what only PDFium can read.
#[test]
fn markups_go_into_pdfs_however_they_are_written() {
    let form = form_pdf();
    let after_other_bytes = [b"mail header\n".as_slice(), &form].concat();
    let start = form.windows(9).rposition(|w| w == b"startxref").unwrap();
    let wrong_place = [&form[..start], b"startxref\n7\n%%EOF\n".as_slice()].concat();
    let no_end = form[..start].to_vec();
    let mut bad_object = with_short_lines(&form);
    let name = bad_object.windows(4).position(|w| w == b"/Tx ").unwrap();
    bad_object[name - 2..name + 2].copy_from_slice(b">> <");
    let missing = drawn_pdf_with(&[7, 8, 9, 10, 4_000_000], None);
    let cases = [
        ("plain", form, true),
        ("packed", packed_form(), true),
        ("restricted", restricted(&form_pdf(), false, 0), true),
        ("restricted, newer", restricted(&form_pdf(), true, 0), true),
        (
            "restricted, with a drawing cut off",
            restricted(&drawn_pdf("56"), true, 5),
            true,
        ),
        ("short lines in the table", with_short_lines(&form_pdf()), true),
        (
            "a drawing without its length",
            with_short_lines(&drawn_pdf("99 0 R")),
            false,
        ),
        (
            "a drawing with a wrong length",
            with_short_lines(&drawn_pdf("1.0")),
            true,
        ),
        (
            "a drawing that is not in the table",
            with_table_of(5, 6, &drawn_pdf("56")),
            false,
        ),
        (
            "a drawing in a list that is not in the table",
            hidden_drawing_pdf(),
            false,
        ),
        ("a drawing with missing parts", missing.clone(), false),
        (
            "restricted, a drawing with missing parts",
            restricted(&missing, true, 0),
            false,
        ),
        (
            "a drawing with a part that has a very high number",
            drawn_pdf_with(&[99_999_999], Some(99_999_999)),
            false,
        ),
        ("a damaged object", bad_object, false),
        ("after other bytes", after_other_bytes, true),
        ("wrong place of the table", wrong_place, false),
        ("no end", no_end, false),
    ];
    for (name, bytes, at_end) in cases {
        let mut lib = Library::new().unwrap();
        let source = lib.open_bytes(bytes).unwrap().id;
        let square = Rect::from_min_size(pos2(100.0, 492.0), vec2(200.0, 200.0));
        let drawn = has_ink(&lib, PageRef::new(source, 1), square);
        assert_eq!(drawn, name.contains("drawing"), "{name}");
        let first = MarkupChange::Add(vec![remark(0, "Private remark")]);
        let job = lib.markup_job(source, &first, Way::Append).unwrap();
        assert_eq!(job.run().is_ok(), at_end, "{name}: added at the end");
        let id = change(&mut lib, source, first);
        let next = MarkupChange::Add(vec![remark(0, "Next")]);
        let job = lib.markup_job(id, &next, Way::Append).unwrap();
        assert!(job.run().is_ok(), "{name}: the next one goes at the end");
        let page_two = |id| lib.render(PageRef::new(id, 1), 300).unwrap().rgba;
        assert!(page_two(id) == page_two(source), "{name}: page 2 as before");
        let id = change(&mut lib, id, MarkupChange::Add(vec![remark(1, "On page two")]));
        change_and_delete_the_first(&mut lib, name, source, id);
    }
}

#[test]
fn a_markup_that_would_get_too_high_a_number_is_refused() {
    let mut lib = Library::new().unwrap();
    let bytes = drawn_pdf_with(&[4_194_303], Some(4_194_303));
    let source = lib.open_bytes(bytes).unwrap().id;
    let add = MarkupChange::Add(vec![remark(0, "Lost")]);
    assert!(lib.change(source, &Change::Markup(add)).is_err());
}

/// The list of annotations of a page can have a mistake that PDFium reads past. A new markup leaves
/// the ones in it.
#[test]
fn a_new_markup_leaves_the_others_when_their_list_has_a_mistake() {
    let lists = [
        "[4 0 R 5 0 R]",
        "[4 0 R 5 0 R >> ]",
        "[4 0 R 5 0 R word]",
        "[4 0 R 5 0 R",
        "[4 0 R 5 0 R 1.2.3]",
    ];
    let note = b"<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (Note) >>";
    for list in lists {
        let pdf = raw_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>",
            b"<< /Type /Page /Parent 2 0 R /Annots 6 0 R >>",
            note,
            note,
            list.as_bytes(),
        ]);
        let mut lib = Library::new().unwrap();
        let source = lib.open_bytes(pdf).unwrap().id;
        let id = change(&mut lib, source, MarkupChange::Add(vec![remark(0, "New")]));
        let saved = lib.build(&[PageRef::new(id, 0)]).unwrap();
        let id = lib.open_bytes(saved).unwrap().id;
        let texts: Vec<String> = lib.markups(id, 0).unwrap().into_iter().map(|m| m.text).collect();
        assert_eq!(texts, ["Note", "Note", "New"], "{list}");
    }
}

/// Pages can share a list of annotations, and one of them can name it by a number that it does not
/// quite have. A markup on the other page leaves its annotations.
#[test]
fn a_new_markup_leaves_the_list_that_another_page_uses() {
    let pdf = raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots 6 0 R >>",
        b"<< /Type /Page /Parent 2 0 R /Annots 6 1 R >>",
        b"<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (Note) >>",
        b"[5 0 R]",
    ]);
    let mut lib = Library::new().unwrap();
    let source = lib.open_bytes(pdf).unwrap().id;
    let id = change(&mut lib, source, MarkupChange::Add(vec![remark(0, "New")]));
    let counts = [0, 1].map(|page| lib.markups(id, page).unwrap().len());
    assert_eq!(counts, [2, 1]);
}

/// A page can use the drawing of a markup through a part of the PDF that only PDFium can read. It
/// keeps the drawing when the markup is deleted.
#[test]
fn a_deleted_markup_leaves_a_drawing_that_a_page_uses() {
    // The second one names the drawing by a number that it does not quite have.
    for resources in [
        "<< /XObject << /Square 8 0 R >> /Without_value >>",
        "<< /XObject << /Square 8 1 R >> >>",
    ] {
        let pdf = raw_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
            b"<< /Type /Page /Parent 2 0 R /Annots [5 0 R] >>",
            b"<< /Type /Page /Parent 2 0 R /Resources 6 0 R /Contents 7 0 R >>",
            b"<< /Type /Annot /Subtype /Text /Rect [0 0 612 792] /Contents (Note) /AP << /N 8 0 R >> >>",
            resources.as_bytes(),
            &stream("", b"/Square Do"),
            &stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 612 792]",
                b"0 0 1 rg 100 100 200 200 re f",
            ),
        ]);
        let mut lib = Library::new().unwrap();
        let source = lib.open_bytes(pdf).unwrap().id;
        let square = Rect::from_min_size(pos2(100.0, 492.0), vec2(200.0, 200.0));
        let drawn = |lib: &Library, id, page| has_ink(lib, PageRef::new(id, page), square);
        assert!(drawn(&lib, source, 0) && drawn(&lib, source, 1), "on both pages");
        let deleted = change(&mut lib, source, MarkupChange::Delete { index: 0, annot: 0 });
        assert!(!drawn(&lib, deleted, 0), "the note is deleted");
        assert!(drawn(&lib, deleted, 1), "{resources}: page 2 keeps the drawing");
    }
}

fn remark(index: u32, text: &str) -> NewMarkup {
    NewMarkup {
        index,
        shape: highlight(50.0, 50.0, 100.0, 60.0),
        text: text.into(),
    }
}

/// Changes and deletes the markup on page 1 of `marked`, made from `source`, which has another one
/// on page 2.
fn change_and_delete_the_first(lib: &mut Library, name: &str, source: SourceId, marked: SourceId) {
    let page = |lib: &Library, id, index| lib.render(PageRef::new(id, index), 300).unwrap().rgba;
    let picture = |lib: &Library, id| page(lib, id, 0);
    let before = picture(lib, source);
    let annot = lib.markups(marked, 0).unwrap()[0].annot;
    let text = "Seen".to_string();
    let seen = change(lib, marked, MarkupChange::SetText { index: 0, annot, text });
    assert_eq!(lib.markups(seen, 0).unwrap()[0].text, "Seen", "{name}");
    assert_ne!(picture(lib, seen), before, "{name}: the highlight shows");

    let id = change(lib, seen, MarkupChange::Delete { index: 0, annot });
    assert!(lib.markups(id, 0).unwrap().is_empty(), "{name}: deleted");
    assert_eq!(lib.markups(id, 1).unwrap()[0].text, "On page two", "{name}");
    assert!(picture(lib, id) == before, "{name}: page 1 as before");
    assert!(page(lib, id, 1) == page(lib, marked, 1), "{name}: page 2 as before");
    assert_eq!(lib.fields(id, 0).unwrap(), lib.fields(source, 0).unwrap(), "{name}");
    let saved = lib.build(&[PageRef::new(id, 0), PageRef::new(id, 1)]).unwrap();
    for gone in ["Private remark", "Seen"] {
        assert!(
            !contains(&saved, gone.as_bytes()),
            "{name}: {gone} is gone from the file"
        );
    }
}

/// In a long PDF a markup takes a while to make. Pages are drawn meanwhile.
#[test]
fn pages_are_drawn_while_a_markup_is_made() {
    let many = 60_000;
    let list: String = (4..4 + many).map(|n| format!("{n} 0 R ")).collect();
    let catalog = format!("<< /Type /Catalog /Pages 2 0 R /Extra [{list}] >>");
    let mut objects: Vec<&[u8]> = vec![
        catalog.as_bytes(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 300 400] >>",
        b"<< /Type /Page /Parent 2 0 R >>",
    ];
    objects.extend(vec![b"<< /Some (thing) >>".as_slice(); many]);
    let path = common::test_folder("folio-test", "markup-long").join("long.pdf");
    std::fs::write(&path, raw_pdf(&objects)).unwrap();

    let mut worker = Worker::start(|| {}).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let pause = || {
        assert!(Instant::now() < deadline, "the worker did not answer");
        std::thread::sleep(Duration::from_millis(1));
    };
    worker.send(Command::Open(path));
    let source = loop {
        if let Some(Reply::Opened { result, .. }) = worker.replies().next() {
            break result.unwrap().1.id;
        }
        pause();
    };
    let shape = highlight(50.0, 50.0, 100.0, 60.0);
    let text = String::new();
    let new = NewMarkup { index: 0, shape, text };
    let change = Change::Markup(MarkupChange::Add(vec![new]));
    worker.send(Command::Change { tab: 0, source, change });
    let page = RenderKey {
        page: PageRef::new(source, 0),
        width: 300,
    };
    while worker.exchange(vec![page]).is_empty() {
        pause();
    }
    assert!(worker.replies().next().is_none(), "the page came before the markup");
    loop {
        if let Some(Reply::Changed { result, .. }) = worker.replies().next() {
            assert!(result.is_ok(), "the markup is made too");
            break;
        }
        pause();
    }
}
