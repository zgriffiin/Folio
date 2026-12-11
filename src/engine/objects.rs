//! Changes to PDF objects that PDFium's API cannot reach, made with lopdf on the bytes of a PDF.

mod fill;

pub(super) use fill::fill;
use lopdf::{Document, Object, ObjectId};

/// The page entries a page can take from the page list above it.
const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// How deep a page list may nest. A damaged PDF can make its page list a loop.
const MAX_DEPTH: usize = 64;

fn failed(error: impl std::fmt::Display) -> String {
    format!("Could not read the PDF's objects: {error}")
}

/// Gives every page its own copy of each entry it takes from the page list, and its own list of
/// contents, so that changing one page in place changes no other page. A copied entry that is a
/// reference stays a reference: the page still shares the fonts, pictures and layers themselves.
pub(super) fn own_page_entries(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut doc = Document::load_mem(bytes).map_err(failed)?;
    let pages: Vec<ObjectId> = doc.page_iter().collect();
    for page in pages {
        let inherited: Vec<(&[u8], Object)> = INHERITED
            .iter()
            .filter_map(|&key| inherited(&doc, page, key).map(|value| (key, value)))
            .collect();
        let contents = shared_contents(&doc, page);
        let dict = doc.get_dictionary_mut(page).map_err(failed)?;
        for (key, value) in inherited {
            dict.set(key, value);
        }
        if let Some(contents) = contents {
            dict.set("Contents", contents);
        }
    }
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(failed)?;
    Ok(out)
}

/// The value of `key` that `page` takes from the page list, when the page has none of its own.
fn inherited(doc: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut dict = doc.get_dictionary(page).ok()?;
    if dict.has(key) {
        return None;
    }
    for _ in 0..MAX_DEPTH {
        let parent = dict.get(b"Parent").and_then(Object::as_reference).ok()?;
        dict = doc.get_dictionary(parent).ok()?;
        if let Ok(value) = dict.get(key) {
            return Some(value.clone());
        }
    }
    None
}

/// A page's own copy of its contents list, when the page refers to a list that other pages may
/// share. PDFium adds to that list in place.
fn shared_contents(doc: &Document, page: ObjectId) -> Option<Object> {
    let id = doc
        .get_dictionary(page)
        .ok()?
        .get(b"Contents")
        .ok()?
        .as_reference()
        .ok()?;
    let list = doc.get_object(id).ok()?.as_array().ok()?;
    Some(Object::Array(list.clone()))
}
