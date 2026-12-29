//! Engine tests for PDFs whose parts share one long part. When each of them gets a copy of its own,
//! a small crafted file could ask for more memory than there is; the save stops instead.

mod common;

use common::raw_pdf::{contains, raw_pdf, stream};
use folio::doc::PageRef;
use folio::engine::Library;

/// How many parts share the long one.
const PARTS: usize = 400;

/// A PDF of `pages` pages from object 9 on, each with `page` in its dictionary, and with `catalog` in
/// its catalog. Object 3 is `shared`, object 4 is `top`, and after the pages come `PARTS` times `part`.
fn sharing(pages: usize, catalog: &str, page: &str, [shared, top, part]: [&str; 3]) -> Vec<u8> {
    let kids = refs(9, pages);
    let form = match catalog.contains("/AcroForm") {
        true => "",
        false => "/AcroForm << /Fields [] >>",
    };
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {form} {catalog} >>"),
        format!("<< /Type /Pages /Kids [{kids}] /Count {pages} /MediaBox [0 0 612 792] >>"),
        shared.to_string(),
        top.to_string(),
        "[9 0 R /Fit]".to_string(),
        "<< /S /GoTo /D [10 0 R /Fit] >>".to_string(),
        "<< /Type /XObject /Subtype /Form /BBox [0 0 9 9] /Length 0 >>\nstream\n\nendstream".to_string(),
        "<< >>".to_string(),
    ];
    for i in 0..pages {
        let page = page.replace("PART", &format!("{} 0 R", 9 + pages + i));
        objects.push(format!("<< /Type /Page /Parent 2 0 R {page} >>"));
    }
    objects.extend(vec![part.to_string(); PARTS]);
    let objects: Vec<&[u8]> = objects.iter().map(String::as_bytes).collect();
    raw_pdf(&objects)
}

/// References to `n` objects from `first` on.
fn refs(first: usize, n: usize) -> String {
    (first..first + n).map(|id| format!("{id} 0 R ")).collect()
}

#[test]
fn a_save_does_not_copy_a_shared_part_without_end() {
    let parts = refs(11, PARTS);
    let long = "x".repeat(1 << 20);
    let dead = "<< /S /GoTo /D [10 0 R /Fit] >>";
    let links = format!("/Annots [{parts}]");
    let link = |action: &str| format!("<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] {action} >>");
    let tree = "/Names << /Dests 4 0 R >>";
    let kids = format!("<< /Kids [{parts}] >>");
    // What shares, pages, in the catalog, in each page, and objects 3 and 4 and the parts.
    let cases = [
        (
            "tags",
            2,
            "/StructTreeRoot 4 0 R",
            "",
            [
                format!("[{}]", "0 ".repeat(20_000)),
                format!("<< /K [{parts}] >>"),
                "<< /S /P /Pg 9 0 R /K 3 0 R >>".into(),
            ],
        ),
        (
            "named places",
            2,
            tree,
            "",
            [
                format!("[{}]", "(a) 5 0 R ".repeat(20_000)),
                kids.clone(),
                "<< /Names 3 0 R >>".into(),
            ],
        ),
        (
            "parts of a tree of names",
            2,
            tree,
            "",
            [
                format!("[{}]", "8 0 R ".repeat(20_000)),
                kids,
                "<< /Kids 3 0 R >>".into(),
            ],
        ),
        (
            "the name of places",
            2,
            tree,
            "",
            [
                format!("({long})"),
                format!("<< /Names [{}] >>", "3 0 R 5 0 R ".repeat(PARTS)),
                "null".into(),
            ],
        ),
        (
            "an action of links",
            2,
            "",
            &links,
            [
                format!("<< /S /URI /URI ({long}) /Next {dead} >>"),
                "null".into(),
                link("/A 3 0 R"),
            ],
        ),
        (
            "the actions of links",
            2,
            "",
            &links,
            [
                format!("<< /E {dead} /X << /S /URI /URI ({long}) >> >>"),
                "null".into(),
                link("/AA 3 0 R"),
            ],
        ),
        (
            "resources",
            PARTS,
            "",
            "/Resources PART",
            [
                format!("<< /XObject << /P 7 0 R >> /Note ({long}) >>"),
                "null".into(),
                "3 0 R".into(),
            ],
        ),
    ];
    for (what, pages, catalog, page, [shared, top, part]) in &cases {
        let mut lib = Library::new().unwrap();
        let pdf = sharing(*pages, catalog, page, [shared, top, part]);
        let id = lib.open_bytes(pdf).unwrap().id;
        let kept: Vec<PageRef> = (0..*pages as u32 - 1).map(|i| PageRef::new(id, i)).collect();
        let saved = lib.build(&kept).map(|bytes| bytes.len());
        assert!(
            saved.as_ref().is_err_and(|e| e.contains("share too much")),
            "{what}: {saved:?}"
        );
    }
}

/// The name or the look of many fields can be one long text, and many buttons can clear one long list
/// of fields. When their page is combined with another form, the fields stay as they look, and the
/// saved file stays small.
#[test]
fn fields_that_share_a_part_do_not_make_a_large_file() {
    let fields = refs(11, PARTS);
    let long = "x".repeat(1 << 20);
    // The long text begins with the mark of UTF-8, which is the quickest to read.
    let text = format!("(\\357\\273\\277{long})");
    let names = format!("[{}]", "(a) ".repeat(20_000));
    for (what, form, field, shared) in [
        ("name", "", "/T 3 0 R", &text),
        ("look", "", "/T (a) /DA 3 0 R", &text),
        ("look of the form", "/DA (LONG)", "/T (a)", &text),
        (
            "fields to clear",
            "",
            "/T (a) /A << /S /ResetForm /Fields 3 0 R >>",
            &names,
        ),
    ] {
        let field = format!("<< /Type /Annot /Subtype /Widget /FT /Tx /Rect [0 0 9 9] {field} >>");
        let form = form.replace("LONG", &long);
        let form = format!("/AcroForm << /Fields [{fields}] {form} >>");
        let page = format!("/Annots [{fields}]");
        let other = sharing(2, &form, &page, [shared, "null", &field]);
        let mut lib = Library::new().unwrap();
        let first = lib.open_bytes(sharing(2, "", "", ["null", "null", "null"])).unwrap().id;
        let second = lib.open_bytes(other).unwrap().id;
        // The form with the most pages takes in the fields of the other.
        let pages = [(first, 0), (first, 1), (second, 0)].map(|(id, i)| PageRef::new(id, i));
        let bytes = lib.build(&pages).unwrap();
        assert!(bytes.len() < 20 << 20, "{what}: {} bytes", bytes.len());
        let doc = lopdf::Document::load_mem(&bytes).unwrap();
        let form = doc
            .catalog()
            .unwrap()
            .get_deref(b"AcroForm", &doc)
            .unwrap()
            .as_dict()
            .unwrap();
        let fields = form.get_deref(b"Fields", &doc).unwrap().as_array().unwrap();
        assert!(fields.is_empty(), "{what}: the fields stay as they look");
    }
}

/// Many links can share one long list of actions. Each is looked at once, so a save does not take
/// minutes.
#[test]
fn a_list_of_actions_that_many_links_share_is_read_once() {
    let links = format!("/Annots [{}]", refs(11, PARTS));
    let uri = "<< /S /URI /URI (x) >>";
    let list: String = (0..40_000).map(|i| format!("/E{i} {uri} ")).collect();
    let link = "<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /AA 3 0 R >>";
    let mut lib = Library::new().unwrap();
    let pdf = sharing(2, "", &links, [&format!("<< {list} >>"), "null", link]);
    let id = lib.open_bytes(pdf).unwrap().id;
    let start = std::time::Instant::now();
    let saved = lib.build(&[PageRef::new(id, 0)]).unwrap();
    assert!(contains(&saved, b"/E39999"), "the actions stay");
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// The pages of a long form often share one list of fonts, of which each uses a few. Such a form can
/// still be saved without a page.
#[test]
fn a_list_that_many_pages_share_does_not_stop_a_save() {
    let pages = 100;
    let kids: String = (0..pages).map(|i| format!("{} 0 R ", 5 + 2 * i)).collect();
    let kids = format!("<< /Type /Pages /Kids [{kids}] /Count {pages} /MediaBox [0 0 612 792] >>");
    let note = "x".repeat(15_000);
    let font = |i| format!("/F{i} << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Note ({note}) /Next 4 0 R >> ");
    let fonts = format!("<< {} >>", (0..pages).map(font).collect::<String>());
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] >> >>".to_vec(),
        kids.into_bytes(),
        fonts.into_bytes(),
        b"<< >>".to_vec(),
    ];
    for i in 0..pages {
        let content = 6 + 2 * i;
        let page = format!("<< /Type /Page /Parent 2 0 R /Contents {content} 0 R /Resources << /Font 3 0 R >> >>");
        objects.push(page.into_bytes());
        objects.push(stream("", format!("BT /F{i} 9 Tf (a) Tj ET").as_bytes()));
    }
    let objects: Vec<&[u8]> = objects.iter().map(Vec::as_slice).collect();
    let mut lib = Library::new().unwrap();
    let id = lib.open_bytes(raw_pdf(&objects)).unwrap().id;
    let kept: Vec<PageRef> = (1..pages).map(|i| PageRef::new(id, i)).collect();
    let bytes = lib.build(&kept).unwrap();
    assert!(
        contains(&bytes, b"/F1 9 Tf") && contains(&bytes, b"/F1<<"),
        "page 2 has its font"
    );
    assert!(!contains(&bytes, b"/F0<<"), "the font of the removed page is gone");
}
