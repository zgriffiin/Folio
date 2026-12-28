//! Engine tests, against the real PDFium library, for what a form saved without some of its pages
//! keeps: nothing of the removed pages (#38), and the bookmarks, links and tags that lead to the
//! kept ones (#40).

mod common;

use common::form::has_ink;
use common::raw_pdf::{contains, raw_pdf, stream};
use egui::{Rect, pos2};
use folio::doc::PageRef;
use folio::engine::Library;
use lopdf::{Dictionary, Document, Object, ObjectId};

/// The PDF `pdf` saved with only the pages at `kept`.
fn saved(pdf: Vec<u8>, kept: &[u32]) -> Vec<u8> {
    let mut lib = Library::new().unwrap();
    let id = lib.open_bytes(pdf).unwrap().id;
    let pages: Vec<PageRef> = kept.iter().map(|&i| PageRef::new(id, i)).collect();
    lib.build(&pages).unwrap()
}

/// Issue #38: comments, thread actions, and pictures of a removed page that a kept page still
/// refers to are not in the saved file, and the kept page keeps its own.
#[test]
fn kept_pages_do_not_hold_on_to_pieces_of_a_removed_page() {
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << >>";
    let shared = stream(form, b"0 g 0 0 100 100 re f % PAGE-ONE-DRAWING");
    let secret = stream(form, b"0 g 0 0 100 100 re f % PAGE-TWO-DRAWING");
    let pdf = raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> /Threads [14 0 R] >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Resources 10 0 R /Contents 11 0 R \
          /Annots [5 0 R 6 0 R 7 0 R 15 0 R 17 0 R << /Type /Annot /Subtype /Text /Rect [9 9 20 20] /IRT 8 0 R /Contents (IN-PLACE) >>] >>",
        b"<< /Type /Page /Parent 2 0 R /Resources 10 0 R /Contents 12 0 R /Annots [8 0 R 9 0 R 16 0 R] >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /F 4 /P 3 0 R /Rect [72 700 300 724] >>",
        // A reply to a comment of page 2, and a link into an article that opens a site next.
        b"<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (MY-REPLY) /IRT 8 0 R /RT /R /Popup 9 0 R >>",
        b"<< /Type /Annot /Subtype /Link /Rect [40 10 60 30] /A << /S /Thread /D 14 0 R /Next << /S /URI /URI (x) >> >> >>",
        b"<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (PAGE-TWO-COMMENT) >>",
        b"<< /Type /Annot /Subtype /Popup /Rect [10 10 30 30] /Contents (PAGE-TWO-POPUP) >>",
        b"<< /XObject << /Mine 13 0 R /Theirs 18 0 R /DefaultPhoto 19 0 R >> >>",
        &stream("", b"q /Mine Do Q"),
        &stream("", b"q /Theirs Do Q"),
        &shared,
        b"<< /Type /Thread /I << /Title (PAGE-TWO-THREAD) >> >>",
        // The box of a comment that is on page 2, and a link that plays a page 2 sound.
        b"<< /Type /Annot /Subtype /Popup /Rect [70 10 90 30] /Parent 8 0 R >>",
        b"<< /Type /Annot /Subtype /Movie /Rect [70 10 90 30] /T (PAGE-TWO-MOVIE) >>",
        b"<< /Type /Annot /Subtype /Link /Rect [100 10 120 30] /A << /S /Movie /Annotation 16 0 R >> >>",
        &secret,
        &stream(form, b"0 g 0 0 100 100 re f % PAGE-TWO-DEFAULT"),
    ]);
    let file = saved(pdf, &[0]);
    for gone in ["COMMENT", "POPUP", "THREAD", "DRAWING", "MOVIE", "DEFAULT"].map(|w| format!("PAGE-TWO-{w}")) {
        assert!(!contains(&file, gone.as_bytes()), "{gone} is not in the file");
    }
    for kept in ["MY-REPLY", "IN-PLACE", "PAGE-ONE-DRAWING"] {
        assert!(contains(&file, kept.as_bytes()), "{kept} is still in the file");
    }
    let mut lib = Library::new().unwrap();
    let id = lib.open_bytes(file).unwrap().id;
    let drawing = Rect::from_min_max(pos2(80.0, 700.0), pos2(90.0, 710.0));
    assert!(
        has_ink(&lib, PageRef::new(id, 0), drawing),
        "page 1 still shows its drawing"
    );
}

/// A kept page that shares resources with a removed page keeps what drawings without resources of
/// their own use, and what it names in an unusual way.
#[test]
fn a_kept_page_keeps_every_picture_it_draws() {
    let black = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources << >>",
        b"0 g 0 0 100 100 re f",
    );
    // Draws `/Inner`, which only the page's resources name.
    let outer = stream("/Type /XObject /Subtype /Form /BBox [0 0 100 100]", b"/Inner Do");
    // (how the page's content is packed, the content, whether it shows the drawing)
    let packed = b"2f4f7574657220446f>"; // "/Outer Do"
    let cases: [(&str, &[u8], bool); 6] = [
        ("", b"/Outer Do", true),
        ("", b"/In#6eer Do", true),
        ("", b"q Q", false),
        ("/Filter /ASCIIHexDecode", packed, true),
        ("/Filter 9 0 R", packed, true),
        ("/Filter [9 0 R]", packed, true),
    ];
    for (packing, content, drawn) in cases {
        let content = stream(packing, content);
        let pdf = raw_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] >> >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] /Resources 5 0 R >>",
            b"<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
            b"<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
            b"<< /XObject << /Outer 7 0 R /Inner 8 0 R >> >>",
            &content,
            &outer,
            &black,
            b"/ASCIIHexDecode",
        ]);
        let mut lib = Library::new().unwrap();
        let id = lib.open_bytes(saved(pdf, &[0])).unwrap().id;
        let place = Rect::from_min_max(pos2(40.0, 740.0), pos2(50.0, 750.0));
        assert_eq!(has_ink(&lib, PageRef::new(id, 0), place), drawn, "{packing}");
    }
}

/// A form of three pages with, for pages 2 and 3 each, a bookmark under a chapter, a named place
/// of each kind, a link on page 1, and tags. A paragraph runs from page 2 to page 3.
fn guided_form() -> Vec<u8> {
    raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] >> /Outlines 7 0 R /Dests 14 0 R \
          /Names << /Dests << /Kids [15 0 R] >> >> /StructTreeRoot 20 0 R /MarkInfo << /Marked true >> \
          /OpenAction [5 0 R /Fit] >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Annots [6 0 R 16 0 R 17 0 R 18 0 R 19 0 R] /StructParents 0 >>",
        b"<< /Type /Page /Parent 2 0 R /StructParents 1 >>",
        b"<< /Type /Page /Parent 2 0 R /StructParents 2 >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /F 4 /P 3 0 R /Rect [72 700 300 724] >>",
        // Bookmarks: a chapter that leads to page 3, with one under it for each page, and one alone.
        b"<< /Type /Outlines /First 8 0 R /Last 11 0 R /Count 4 >>",
        b"<< /Title (Chapter) /Parent 7 0 R /Next 11 0 R /First 9 0 R /Last 10 0 R /Count 2 /Dest [5 0 R /Fit] /SE 23 0 R >>",
        b"<< /Title (THREE-BOOKMARK) /Parent 8 0 R /Next 10 0 R /Dest (three) >>",
        b"<< /Title (Two) /Parent 8 0 R /Prev 9 0 R /A << /S /GoTo /D (two) >> >>",
        b"<< /Title (THREE-LAST) /Parent 7 0 R /Prev 8 0 R /A 12 0 R >>",
        b"<< /S /GoTo /D [5 0 R /Fit] >>",
        b"<< /D [5 0 R /Fit] >>",
        b"<< /OldTwo [4 0 R /Fit] /THREE-OLD 13 0 R >>",
        b"<< /Limits [(three) (two)] /Names [(three) 13 0 R (two) << /D [4 0 R /XYZ 0 700 0] >>] >>",
        b"<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest (two) >>",
        b"<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest (three) >>",
        b"<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /A << /S /GoTo /D /OldTwo >> >>",
        b"<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /A << /S /GoTo /D [5 0 R /Fit] >> >>",
        b"<< /Type /StructTreeRoot /K 21 0 R /ParentTree << /Nums [0 [21 0 R] 1 [22 0 R 24 0 R] 2 25 0 R] >> \
          /IDTree << /Names [(THREE-ID) 23 0 R (two-id) 22 0 R] >> >>",
        b"<< /Type /StructElem /S /Document /P 20 0 R /T (THREE-TITLE) /K [22 0 R 23 0 R 24 0 R] >>",
        b"<< /Type /StructElem /S /Figure /P 21 0 R /Pg 4 0 R /Alt (Picture two) /K 0 >>",
        b"<< /Type /StructElem /S /Figure /P 21 0 R /Pg 5 0 R /Alt (THREE-ALT) /K 0 >>",
        b"<< /Type /StructElem /S /P /P 21 0 R /Pg 4 0 R /ActualText (THREE-ACTUAL) \
          /K [1 << /Type /MCR /Pg 5 0 R /MCID 1 >>] >>",
        b"[23 0 R 24 0 R]",
    ])
}

struct Saved(Document);

impl Saved {
    fn dict<'a>(&'a self, object: &'a Object) -> &'a Dictionary {
        self.0.dereference(object).unwrap().1.as_dict().unwrap()
    }

    fn at<'a>(&'a self, dict: &'a Dictionary, key: &str) -> &'a Object {
        let value = dict
            .get(key.as_bytes())
            .unwrap_or_else(|_| panic!("no {key} in {dict:?}"));
        self.0.dereference(value).unwrap().1
    }

    fn catalog(&self, key: &str) -> &Object {
        self.at(self.0.catalog().unwrap(), key)
    }

    fn pages(&self) -> Vec<ObjectId> {
        self.0.page_iter().collect()
    }

    /// The page that a destination, or the place `name` of the tree of names, leads to.
    fn page_of(&self, to: &Object) -> ObjectId {
        let to = self.0.dereference(to).unwrap().1;
        match to {
            Object::Array(place) => place[0].as_reference().unwrap(),
            Object::Dictionary(place) => self.page_of(self.at(place, "D")),
            Object::Name(name) => {
                let old = self.catalog("Dests").as_dict().unwrap();
                self.page_of(old.get(name).unwrap())
            }
            Object::String(name, _) => {
                let tree = self.at(self.catalog("Names").as_dict().unwrap(), "Dests");
                let names = self.at(tree.as_dict().unwrap(), "Names").as_array().unwrap();
                let at = names.iter().position(|n| n.as_str().is_ok_and(|n| n == name)).unwrap();
                self.page_of(&names[at + 1])
            }
            other => panic!("{other:?}"),
        }
    }
}

/// The guided form saved as page 2, then page 1.
fn without_page_three() -> Saved {
    let bytes = saved(guided_form(), &[1, 0]);
    let words = ["BOOKMARK", "LAST", "OLD", "ALT", "ACTUAL", "TITLE", "ID"].map(|w| format!("THREE-{w}"));
    for gone in &words {
        assert!(!contains(&bytes, gone.as_bytes()), "{gone} is not in the file");
    }
    Saved(Document::load_mem(&bytes).unwrap())
}

/// Issue #40: a bookmark that leads to a kept page stays, with the chapter above it, which no
/// longer leads to its removed page.
#[test]
fn bookmarks_to_kept_pages_stay() {
    let file = without_page_three();
    let outlines = file.catalog("Outlines").as_dict().unwrap();
    let chapter = file.at(outlines, "First").as_dict().unwrap();
    assert_eq!(outlines.get(b"First").unwrap(), outlines.get(b"Last").unwrap());
    assert_eq!(file.at(outlines, "Count").as_i64().unwrap(), 2);
    let bookmark = file.at(chapter, "First").as_dict().unwrap();
    assert_eq!(file.at(bookmark, "Title").as_str().unwrap(), b"Two");
    let keys = [
        (chapter, "Dest"),
        (chapter, "Next"),
        (bookmark, "Prev"),
        (bookmark, "Next"),
    ];
    assert!(keys.iter().all(|(dict, key)| !dict.has(key.as_bytes())));
    let action = file.at(bookmark, "A").as_dict().unwrap();
    assert_eq!(file.page_of(file.at(action, "D")), file.pages()[0]);
}

/// Issue #40: links to kept pages work, by a name of either kind too; the others lead nowhere.
#[test]
fn links_to_kept_pages_work() {
    let file = without_page_three();
    let first = file.0.get_dictionary(file.pages()[1]).unwrap();
    let links = file.at(first, "Annots").as_array().unwrap();
    let links: Vec<&Dictionary> = links[1..].iter().map(|l| file.dict(l)).collect();
    assert_eq!(file.page_of(links[0].get(b"Dest").unwrap()), file.pages()[0]);
    let old = file.at(links[2], "A").as_dict().unwrap();
    assert_eq!(file.page_of(old.get(b"D").unwrap()), file.pages()[0]);
    for dead in [links[1], links[3]] {
        assert!(!dead.has(b"Dest") && !dead.has(b"A"), "{dead:?}");
    }
    assert!(!file.0.catalog().unwrap().has(b"OpenAction"));
}

/// Issue #40: the tags of kept pages stay, and lose only the parts that are about a removed page.
#[test]
fn tags_of_kept_pages_stay() {
    let file = without_page_three();
    let tags = file.catalog("StructTreeRoot").as_dict().unwrap();
    let document = file.dict(&file.at(tags, "K").as_array().unwrap()[0]);
    let kids = file.at(document, "K").as_array().unwrap();
    let kids: Vec<&Dictionary> = kids.iter().map(|k| file.dict(k)).collect();
    let kinds: Vec<&[u8]> = kids.iter().map(|k| file.at(k, "S").as_name().unwrap()).collect();
    assert_eq!(kinds, [b"Figure".as_slice(), b"P"]);
    assert_eq!(file.at(kids[0], "Alt").as_str().unwrap(), b"Picture two");
    assert_eq!(file.at(kids[1], "K").as_array().unwrap(), &[Object::Integer(1)]);
}

/// A bookmark to a site or another file has nothing to do with the page that goes, and stays. Of
/// the actions of a page, only the one that leads to the removed page goes.
#[test]
fn what_leads_out_of_the_pdf_stays() {
    let bytes = saved(
        raw_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] >> /Outlines 5 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
            b"<< /Type /Page /Parent 2 0 R /AA << /O << /S /URI /URI (OPENS) >> /C << /S /GoTo /D [4 0 R /Fit] >> >> >>",
            b"<< /Type /Page /Parent 2 0 R >>",
            b"<< /First 6 0 R /Last 8 0 R /Count 3 >>",
            b"<< /Title (Site) /Parent 5 0 R /Next 7 0 R /A << /S /URI /URI (x) >> >>",
            b"<< /Title (PAGE-TWO) /Parent 5 0 R /Prev 6 0 R /Next 8 0 R /Dest [4 0 R /Fit] >>",
            b"<< /Title (File) /Parent 5 0 R /Prev 7 0 R /A << /S /GoToR /F (b.pdf) /D [0 /Fit] >> >>",
        ]),
        &[0],
    );
    for (text, stays) in [
        ("Site", true),
        ("File", true),
        ("PAGE-TWO", false),
        ("OPENS", true),
        ("/GoTo\n", false),
    ] {
        assert_eq!(contains(&bytes, text.as_bytes()), stays, "{text}");
    }
}

/// Many tags, or many parts of a tree of names, that share one long list would each get a copy of
/// it. A small file could so take all memory; the save stops instead.
#[test]
fn a_save_does_not_copy_a_shared_list_without_end() {
    let refs = |n: usize| (0..n).map(|i| format!("{} 0 R ", i + 9)).collect::<String>();
    let tags = "0 ".repeat(20_000);
    let names = "(a) 8 0 R ".repeat(20_000);
    let cases = [
        (
            "/StructTreeRoot 5 0 R",
            format!("<< /K [{}] >>", refs(400)),
            tags,
            "<< /S /P /Pg 3 0 R /K 7 0 R >>",
        ),
        (
            "/Names << /Dests 6 0 R >>",
            format!("<< /Kids [{}] >>", refs(400)),
            names,
            "<< /Names 7 0 R >>",
        ),
    ];
    for (guide, top, shared, part) in cases {
        let catalog = format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] >> {guide} >>");
        let shared = format!("[{shared}]");
        let mut objects: Vec<&[u8]> = vec![
            catalog.as_bytes(),
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
            b"<< /Type /Page /Parent 2 0 R >>",
            b"<< /Type /Page /Parent 2 0 R >>",
            top.as_bytes(),
            top.as_bytes(),
            shared.as_bytes(),
            b"[3 0 R /Fit]",
        ];
        objects.extend(vec![part.as_bytes(); 400]);
        let mut lib = Library::new().unwrap();
        let id = lib.open_bytes(raw_pdf(&objects)).unwrap().id;
        let error = lib.build(&[PageRef::new(id, 0)]).unwrap_err();
        assert!(error.contains("share too much"), "{guide}: {error}");
    }
}

/// Without any bookmark, named place or tag of a kept page, none is left.
#[test]
fn a_page_that_nothing_leads_to_is_saved_without_guides() {
    let bytes = saved(guided_form(), &[0]);
    let file = Document::load_mem(&bytes).unwrap();
    for key in ["Outlines", "Dests", "StructTreeRoot", "MarkInfo"] {
        assert!(!file.catalog().unwrap().has(key.as_bytes()), "{key}");
    }
    assert!(!contains(&bytes, b"Picture two"));
}

/// Bookmarks and names that loop, as in a damaged PDF, do not hang a save.
#[test]
fn looping_guides_do_not_hang_a_save() {
    let bytes = saved(
        raw_pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] >> /Outlines 5 0 R /Names << /Dests 7 0 R >> \
              /StructTreeRoot 8 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
            b"<< /Type /Page /Parent 2 0 R /Annots [10 0 R] >>",
            b"<< /Type /Page /Parent 2 0 R >>",
            b"<< /First 6 0 R /Last 6 0 R >>",
            b"<< /Title (Loop) /Parent 5 0 R /First 6 0 R /Next 6 0 R /Dest [3 0 R /Fit] >>",
            b"<< /Kids [7 0 R] /Names [(a) [3 0 R /Fit]] >>",
            b"<< /Type /StructTreeRoot /K 9 0 R /ParentTree 8 0 R >>",
            b"<< /Type /StructElem /S /P /P 8 0 R /Pg 3 0 R /K [9 0 R 0] >>",
            b"<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /A 11 0 R >>",
            b"<< /S /URI /URI (x) /Next [11 0 R 11 0 R] >>",
        ]),
        &[0],
    );
    assert!(contains(&bytes, b"Loop"));
}
