//! Highlights, notes and ink through real PDFium: what goes into the file, how it looks, and
//! reading, changing and deleting markups, also those of other programs.

mod common;

use common::form::{form_pdf, has_ink, summary};
use common::raw_pdf::{contains, raw_pdf, stream};
use egui::{Pos2, Rect, pos2};
use folio::doc::{PageRef, SourceId};
use folio::engine::{Change, Library, Markup, MarkupChange, MarkupKind, NewMarkup, PageSize, Shape, Way};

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

/// Two pages that share annotations: a highlight with a comment, its window, which names another
/// annotation as after some saves, a reply to it, a reply to that one, a link, and a reply written
/// in the list itself. The tags name the highlight too. The list is an object of its own, or, when
/// `in_page`, written in the first page.
fn commented_pdf(in_page: bool) -> Vec<u8> {
    let look = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 100 20]",
        b"1 1 0 rg 0 0 100 20 re f",
    );
    let list = "[6 0 R 7 0 R 8 0 R 9 0 R 10 0 R \
        << /Type /Annot /Subtype /Text /Rect [50 300 70 320] /Contents (Third reply) /IRT 6 0 R >>]";
    let of_first = if in_page { list } else { "5 0 R" };
    raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 11 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 300 400] >>",
        format!("<< /Type /Page /Parent 2 0 R /Annots {of_first} >>").as_bytes(),
        b"<< /Type /Page /Parent 2 0 R /Annots 5 0 R >>",
        list.as_bytes(),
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

/// A comment changed on one of the pages that share it gets its own replies and window there, which
/// go with it when it is deleted.
#[test]
fn a_changed_comment_takes_its_replies_along() {
    let mut lib = Library::new().unwrap();
    let (index, annot) = (0, 0);
    let set = MarkupChange::SetText {
        index,
        annot,
        text: "Seen".into(),
    };
    let delete = MarkupChange::Delete { index, annot };
    for in_page in [false, true] {
        for changes in [vec![&set, &delete], vec![&delete]] {
            let mut id = lib.open_bytes(commented_pdf(in_page)).unwrap().id;
            for change in changes {
                let made = lib.markup_job(id, change, Way::Append).unwrap().run().unwrap();
                id = lib.open_made(made).expect("the PDF is whole").id;
            }
            let page = lib.build(&[PageRef::new(id, 0)]).unwrap();
            for gone in ["Seen", "First reply", "Second reply", "Third reply", "/Popup"] {
                assert!(!contains(&page, gone.as_bytes()), "{gone} is gone from the page");
            }
            assert!(contains(&page, b"Kept link"), "the link stays");
        }
    }
}

/// A markup of another program can be read, its comment changed, and the markup deleted with
/// its window and replies. Nothing of it stays in the file, and other pages keep theirs.
#[test]
fn a_comment_of_another_program_can_be_changed_and_deleted() {
    let mut lib = Library::new().unwrap();
    let source = lib.open_bytes(commented_pdf(false)).unwrap().id;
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
    let single =
        String::from_utf8_lossy(&commented_pdf(false)).replace("[3 0 R 4 0 R] /Count 2", "[3 0 R]       /Count 1");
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

/// PDFium skips an entry whose object is missing. A markup on page 1 keeps what page 2 shows then.
#[test]
fn a_markup_leaves_what_refers_to_a_missing_part() {
    let square = "/DeviceRGB cs 0 0 1 sc 100 100 200 200 re f";
    let palette = "/P cs 0 sc 100 100 200 200 re f";
    let picture = "q 200 0 0 200 100 100 cm /I Do Q";
    let cases = [
        (
            "opacity",
            "/ExtGState << /G << /ca 99 0 R >> >>",
            "/G gs 0 g 100 100 200 200 re f",
        ),
        ("colours", "/ColorSpace << /DefaultRGB 99 0 R >>", square),
        (
            "palette",
            "/ColorSpace << /P [/Indexed /DeviceRGB 1 99 0 R] >>",
            palette,
        ),
        ("picture", "/XObject << /I 7 0 R >>", picture),
    ];
    for (name, resources, content) in cases {
        let mut lib = Library::new().unwrap();
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Annots [6 0 R 9 0 R] /Resources << {resources} >> >>"
        );
        let image = "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 \
                     /ColorSpace /DeviceGray /Filter 99 0 R";
        let bytes = raw_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [8 0 R 9 0 R] >> >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
            b"<< /Type /Page /Parent 2 0 R >>",
            page.as_bytes(),
            &stream("", content.as_bytes()),
            b"<< /Type /Annot /Subtype /Widget /Parent 8 0 R /FT 99 0 R /T 99 0 R /V 99 0 R /F 4 /P 4 0 R \
              /Rect [72 700 300 724] >>",
            &stream(image, b"0"),
            b"<< /FT /Tx /T (city) /V (Oslo) /Kids [6 0 R] >>",
            b"<< /Type /Annot /Subtype /Widget /FT 99 0 R /T (agree) /AS /On /F 4 /P 4 0 R \
              /Rect [72 50 90 68] /AP << /N << /On 10 0 R >> >> >>",
            &stream("/Type /XObject /Subtype /Form /BBox [0 0 18 18]", b"0 g 0 0 18 18 re f"),
        ]);
        let source = lib.open_bytes(bytes).unwrap().id;
        let square = Rect::from_min_max(pos2(100.0, 492.0), pos2(300.0, 692.0));
        assert!(has_ink(&lib, PageRef::new(source, 1), square), "{name}: is drawn");
        let check = Rect::from_min_max(pos2(72.0, 724.0), pos2(90.0, 742.0));
        assert!(has_ink(&lib, PageRef::new(source, 1), check), "{name}: the check box");
        let marked = add(&mut lib, source, 0, highlight(50.0, 50.0, 100.0, 60.0), "Remark");
        let page_two = |id| lib.render(PageRef::new(id, 1), 300).unwrap().rgba;
        assert!(page_two(marked) == page_two(source), "{name}: page 2 as before");
        let fields = summary(&lib, source, 1);
        assert_eq!(fields.len(), 1, "{name}: the field");
        assert_eq!(summary(&lib, marked, 1), fields, "{name}: the field as before");
    }
}
