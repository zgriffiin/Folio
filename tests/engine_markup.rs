//! Highlights, notes and ink through real PDFium: what goes into the file, how it looks, and
//! reading, changing and deleting markups, also those of other programs.

mod common;

use common::form::form_pdf;
use common::raw_pdf::{contains, raw_pdf, stream};
use egui::{Pos2, Rect, pos2};
use folio::doc::{PageRef, SourceId};
use folio::engine::{Change, Library, Markup, MarkupChange, MarkupKind, NewMarkup, PageSize, Shape, Way};
use folio::worker::{Command, RenderKey, Reply, Worker};
use std::time::{Duration, Instant};

const PAGE: PageSize = PageSize {
    width: 300.0,
    height: 400.0,
};

/// A PDF of two pages of text, each turned `turns` in the file.
fn text_source(lib: &mut Library, turns: u8) -> SourceId {
    let line: &[(f32, f32, f32, &str)] = &[(50.0, 100.0, 20.0, "Mooring lines")];
    let bytes = lib.text_pdf(PAGE, turns, &[line, line]).unwrap();
    lib.open_bytes(bytes).unwrap().id
}

fn change(lib: &mut Library, source: SourceId, change: MarkupChange) -> SourceId {
    lib.change(source, &Change::Markup(change)).unwrap().id
}

fn add(lib: &mut Library, source: SourceId, index: u32, shape: Shape, text: &str) -> SourceId {
    let new = NewMarkup {
        index,
        shape,
        text: text.into(),
    };
    change(lib, source, MarkupChange::Add(vec![new]))
}

fn highlight(x0: f32, y0: f32, x1: f32, y1: f32) -> Shape {
    Shape::Highlight(vec![Rect::from_min_max(pos2(x0, y0), pos2(x1, y1))])
}

fn close(a: Pos2, b: Pos2) -> bool {
    a.distance(b) < 0.1
}

/// The color at `at`, in points of the page as shown with the turns of `page`.
fn pixel(lib: &Library, page: PageRef, at: Pos2) -> [u8; 3] {
    let width = if page.turns % 2 == 1 { PAGE.height } else { PAGE.width };
    let bitmap = lib.render(page, width as u32 * 4).unwrap();
    let i = ((at.y * 4.0) as usize * bitmap.width + (at.x * 4.0) as usize) * 4;
    [bitmap.rgba[i], bitmap.rgba[i + 1], bitmap.rgba[i + 2]]
}

const COMMENT: &str = "Check the chain\nbefore winter – 2027";

/// Saves a PDF of two pages, turned `turns` in the file, with a highlight in `marked`, a note at
/// `noted` and ink along `line` on the first page, and returns the file.
fn saved_with_markups(name: &str, turns: u8, (marked, noted, line): (Rect, Pos2, &[Pos2])) -> Vec<u8> {
    let mut lib = Library::new().unwrap();
    let source = text_source(&mut lib, turns);
    let source = add(&mut lib, source, 0, Shape::Highlight(vec![marked]), "");
    let source = add(&mut lib, source, 0, Shape::Note { at: noted, turns: 0 }, COMMENT);
    let source = add(&mut lib, source, 0, Shape::Ink(vec![line.to_vec()]), "");
    let path = common::test_folder("folio-test", name).join("m.pdf");
    let pages: Vec<PageRef> = (0..2).map(|i| PageRef::new(source, i)).collect();
    lib.save(&pages, &path).unwrap();
    std::fs::read(&path).unwrap()
}

/// What is added is read back at the same place, on pages turned in the file and after a save,
/// and only on its own page.
#[test]
fn markups_are_read_back_where_they_were_put() {
    let marked = Rect::from_min_max(pos2(50.0, 80.0), pos2(120.0, 105.0));
    let noted = pos2(200.0, 60.0);
    let line = [pos2(30.0, 200.0), pos2(90.0, 230.0), pos2(150.0, 200.0)];
    for turns in 0..4 {
        let bytes = saved_with_markups(&format!("markup-saved-{turns}"), turns, (marked, noted, &line));
        let mut lib = Library::new().unwrap();
        let saved = lib.open_bytes(bytes).unwrap().id;
        let found = lib.markups(saved, 0).unwrap();
        let what: Vec<_> = found.iter().map(|m| (m.kind, m.text.as_str())).collect();
        let expected = [
            (MarkupKind::Highlight, ""),
            (MarkupKind::Note, COMMENT),
            (MarkupKind::Ink, ""),
        ];
        assert_eq!(what, expected, "turned {turns}");
        let ink = &found[2].parts[0];
        assert_eq!(ink.len(), line.len());
        let places = [
            (found[0].rect.min, marked.min),
            (found[0].rect.max, marked.max),
            (found[1].rect.center(), noted),
        ];
        for (read, put) in places.into_iter().chain(ink.iter().copied().zip(line)) {
            assert!(close(read, put), "turned {turns}: {read:?} for {put:?}");
        }
        assert!(lib.markups(saved, 1).unwrap().is_empty(), "the other page has none");
    }
}

/// Other programs know markups by these entries of the PDF standard.
#[test]
fn markups_are_saved_as_standard_annotations() {
    let marked = Rect::from_min_max(pos2(50.0, 80.0), pos2(120.0, 105.0));
    let line = [pos2(30.0, 200.0), pos2(90.0, 230.0)];
    let bytes = saved_with_markups("markup-standard", 0, (marked, pos2(200.0, 60.0), &line));
    for entry in [
        "/Highlight",
        "/QuadPoints",
        "/Text",
        "/Contents",
        "/Ink",
        "/InkList",
        "/AP",
    ] {
        assert!(contains(&bytes, entry.as_bytes()), "the file has {entry}");
    }
}

/// A highlight colors the paper and leaves the text dark; ink and the note show; a note is
/// upright on a page with extra turns.
#[test]
fn markups_show_on_the_page_as_drawn() {
    let mut lib = Library::new().unwrap();
    let source = text_source(&mut lib, 0);
    let plain = PageRef::new(source, 0);
    let dark = |c: [u8; 3]| c.iter().all(|&v| v < 90);
    // A dark spot inside a letter.
    let spot = (0..280)
        .flat_map(|x| (0..60).map(move |y| pos2(50.0 + x as f32 / 2.0, 82.0 + y as f32 / 3.0)))
        .find(|&at| dark(pixel(&lib, plain, at)))
        .unwrap();
    let source = add(&mut lib, source, 0, highlight(45.0, 80.0, 200.0, 105.0), "");
    let line = vec![pos2(30.0, 200.0), pos2(150.0, 200.0)];
    let source = add(&mut lib, source, 0, Shape::Ink(vec![line, vec![pos2(40.0, 250.0)]]), "");
    let page = PageRef::new(source, 0);
    let [r, g, b] = pixel(&lib, page, pos2(47.0, 83.0));
    assert!(r > 230 && g > 190 && b < 100, "the paper is yellow: {r} {g} {b}");
    assert!(dark(pixel(&lib, page, spot)), "the text stays dark");
    for at in [pos2(100.0, 200.0), pos2(40.0, 250.0)] {
        let [r, g, b] = pixel(&lib, page, at);
        assert!(r > 180 && g < 90 && b < 90, "the ink is red at {at:?}: {r} {g} {b}");
    }

    // The lowest line of writing on the note's icon is short, so its right end is yellow.
    for turns in 0..4 {
        let at = pos2(150.0, 300.0);
        let noted = add(&mut lib, source, 0, Shape::Note { at, turns }, "x");
        let page = PageRef {
            turns,
            ..PageRef::new(noted, 0)
        };
        let shown = match turns {
            0 => at,
            1 => pos2(PAGE.height - at.y, at.x),
            2 => pos2(PAGE.width - at.x, PAGE.height - at.y),
            _ => pos2(at.y, PAGE.width - at.x),
        };
        let writing = |x: f32, y: f32| dark(pixel(&lib, page, shown + egui::vec2(x, y)));
        assert!(writing(4.0, -4.0), "turned {turns}: the first line is long");
        assert!(
            writing(-4.0, 4.0) && !writing(4.0, 4.0),
            "turned {turns}: the last is short"
        );
    }
}

/// Two pages that share one list of annotations: a highlight with a comment, its window, which names another
/// annotation as after some saves, a reply
/// to it, a reply to that one, and a link. The tags name the highlight too.
fn commented_pdf() -> Vec<u8> {
    let look = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 100 20]",
        b"1 1 0 rg 0 0 100 20 re f",
    );
    raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 11 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 300 400] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots 5 0 R >>",
        b"<< /Type /Page /Parent 2 0 R /Annots 5 0 R >>",
        b"[6 0 R 7 0 R 8 0 R 9 0 R 10 0 R]",
        b"<< /Type /Annot /Subtype /Highlight /Rect [50 300 150 320] /QuadPoints [50 320 150 320 50 300 150 300] \
          /Contents (Private remark) /RC (<p>Private remark</p>) /Popup 7 0 R /AP << /N 12 0 R >> >>",
        b"<< /Type /Annot /Subtype /Popup /Rect [200 300 280 380] /Parent 10 0 R >>",
        b"<< /Type /Annot /Subtype /Text /Rect [50 300 70 320] /Contents (First reply) /IRT 6 0 R >>",
        b"<< /Type /Annot /Subtype /Text /Rect [50 300 70 320] /Contents (Second reply) /IRT 8 0 R >>",
        b"<< /Type /Annot /Subtype /Link /Rect [10 10 50 50] /Contents (Kept link) >>",
        b"<< /Type /StructTreeRoot /K << /Type /StructElem /S /Annot /P 11 0 R /K << /Type /OBJR /Obj 6 0 R >> >> >>",
        &look,
    ])
}

/// A markup of another program can be read, its comment changed, and the markup deleted with
/// its window and replies. Nothing of it stays in the file, and other pages keep theirs.
#[test]
fn a_comment_of_another_program_can_be_changed_and_deleted() {
    let mut lib = Library::new().unwrap();
    let source = lib.open_bytes(commented_pdf()).unwrap().id;
    let texts = |lib: &Library, source, index| -> Vec<String> {
        let found: Vec<Markup> = lib.markups(source, index).unwrap();
        found.into_iter().map(|m| m.text).collect()
    };
    assert_eq!(texts(&lib, source, 0), ["Private remark"], "replies are not markups");

    let text = "Seen".to_string();
    let set = MarkupChange::SetText {
        index: 0,
        annot: 0,
        text,
    };
    let changed = change(&mut lib, source, set);
    assert_eq!(texts(&lib, changed, 0), ["Seen"]);
    assert_eq!(
        texts(&lib, changed, 1),
        ["Private remark"],
        "the other page keeps its own"
    );

    let only_first = change(&mut lib, source, MarkupChange::Delete { index: 0, annot: 0 });
    assert!(texts(&lib, only_first, 0).is_empty());
    assert_eq!(
        texts(&lib, only_first, 1),
        ["Private remark"],
        "the other page keeps its own"
    );

    // A PDF with one page, so nothing else can name what was deleted.
    let single = String::from_utf8_lossy(&commented_pdf()).replace("[3 0 R 4 0 R] /Count 2", "[3 0 R]       /Count 1");
    let source = lib.open_bytes(single.into_bytes()).unwrap().id;
    let deleted = change(&mut lib, source, MarkupChange::Delete { index: 0, annot: 0 });
    let path = common::test_folder("folio-test", "markup-deleted").join("d.pdf");
    lib.save(&[PageRef::new(deleted, 0)], &path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    for gone in ["Private remark", "First reply", "Second reply", "/Popup"] {
        assert!(!contains(&bytes, gone.as_bytes()), "{gone} is gone from the file");
    }
    assert!(contains(&bytes, b"Kept link"), "the link stays");
}

/// A markup on a page with form fields leaves the fields where they were, and a markup that is
/// no longer there is an error, not a change to another annotation.
#[test]
fn a_markup_leaves_the_form_fields_as_they_are() {
    let mut lib = Library::new().unwrap();
    let source = lib.open_bytes(form_pdf()).unwrap().id;
    let before = lib.fields(source, 0).unwrap();
    assert!(!before.is_empty());
    let marked = add(&mut lib, source, 0, highlight(50.0, 50.0, 100.0, 60.0), "");
    assert_eq!(lib.fields(marked, 0).unwrap(), before);
    let annot = lib.markups(marked, 0).unwrap()[0].annot;
    let deleted = change(&mut lib, marked, MarkupChange::Delete { index: 0, annot });
    assert_eq!(lib.fields(deleted, 0).unwrap(), before);
    let again = Change::Markup(MarkupChange::Delete { index: 0, annot });
    assert!(lib.change(deleted, &again).is_err());
}

/// The form with its objects packed together and listed in a stream, as newer programs write it.
fn packed_form() -> Vec<u8> {
    let mut out = Vec::new();
    let mut doc = lopdf::Document::load_mem(&form_pdf()).unwrap();
    doc.save_modern(&mut out).unwrap();
    out
}

/// A markup goes at the end of a PDF where that is safe; any other PDF is written again. Either
/// way it can be added, changed and deleted, and the rest of the PDF stays as it was.
#[test]
fn markups_go_into_pdfs_however_they_are_written() {
    let form = form_pdf();
    let after_other_bytes = [b"mail header\n".as_slice(), &form].concat();
    let start = form.windows(9).rposition(|w| w == b"startxref").unwrap();
    let wrong_place = [&form[..start], b"startxref\n7\n%%EOF\n".as_slice()].concat();
    let no_end = form[..start].to_vec();
    let cases = [
        ("plain", form, true),
        ("packed", packed_form(), true),
        ("after other bytes", after_other_bytes, false),
        ("wrong place of the table", wrong_place, false),
        ("no end", no_end, false),
    ];
    for (name, bytes, at_end) in cases {
        let mut lib = Library::new().unwrap();
        let source = lib.open_bytes(bytes).unwrap().id;
        let first = MarkupChange::Add(vec![remark(0, "Private remark")]);
        let job = lib.markup_job(source, &first, Way::Append).unwrap();
        assert_eq!(job.run().is_ok(), at_end, "{name}: added at the end");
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
