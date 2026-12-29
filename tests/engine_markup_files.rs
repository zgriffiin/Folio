//! Markups in PDFs that are written in different ways, through real PDFium, and pages drawn while a
//! markup is made.

mod common;

use common::form::form_pdf;
use common::raw_pdf::{contains, raw_pdf};
use egui::{Rect, pos2};
use folio::doc::{PageRef, SourceId};
use folio::engine::{Change, Library, MarkupChange, NewMarkup, Shape, Way};
use folio::worker::{Command, RenderKey, Reply, Worker};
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

/// The form, encrypted as a PDF is that opens without a password but restricts what may be done.
fn restricted_form() -> Vec<u8> {
    let mut doc = lopdf::Document::load_mem(&form_pdf()).unwrap();
    doc.trailer.set("ID", vec![lopdf::Object::string_literal("a"); 2]);
    let version = lopdf::EncryptionVersion::V2 {
        document: &doc,
        owner_password: "owner",
        user_password: "",
        key_length: 128,
        permissions: lopdf::Permissions::PRINTABLE,
    };
    let state = lopdf::EncryptionState::try_from(version).unwrap();
    doc.encrypt(&state).unwrap();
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

/// A markup goes into a PDF as it is written, which a damaged PDF does not allow: that one is
/// repaired first. Either way it can be added, changed and deleted, and the rest of the PDF stays
/// as it was.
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
    let cases = [
        ("plain", form, true),
        ("packed", packed_form(), true),
        ("restricted", restricted_form(), true),
        ("short lines in the table", with_short_lines(&form_pdf()), true),
        ("a damaged object", bad_object, false),
        ("after other bytes", after_other_bytes, true),
        ("wrong place of the table", wrong_place, false),
        ("no end", no_end, false),
    ];
    for (name, bytes, as_written) in cases {
        let mut lib = Library::new().unwrap();
        let source = lib.open_bytes(bytes).unwrap().id;
        let first = MarkupChange::Add(vec![remark(0, "Private remark")]);
        let job = lib.markup_job(source, &first, Way::AsWritten).unwrap();
        assert_eq!(job.run().is_ok(), as_written, "{name}: as it is written");
        let id = change(&mut lib, source, first);
        let id = change(&mut lib, id, MarkupChange::Add(vec![remark(1, "On page two")]));
        change_and_delete_the_first(&mut lib, name, source, id);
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
    let picture = |lib: &Library, id| lib.render(PageRef::new(id, 0), 300).unwrap().rgba;
    let before = picture(lib, source);
    let annot = lib.markups(marked, 0).unwrap()[0].annot;
    let text = "Seen".to_string();
    let seen = change(lib, marked, MarkupChange::SetText { index: 0, annot, text });
    assert_eq!(lib.markups(seen, 0).unwrap()[0].text, "Seen", "{name}");
    assert_ne!(picture(lib, seen), before, "{name}: the highlight shows");

    let id = change(lib, seen, MarkupChange::Delete { index: 0, annot });
    assert!(lib.markups(id, 0).unwrap().is_empty(), "{name}: deleted");
    assert_eq!(lib.markups(id, 1).unwrap()[0].text, "On page two", "{name}");
    assert_eq!(picture(lib, id), before, "{name}: page 1 as before");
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
