//! Changes to PDF objects that PDFium's API cannot reach, made with lopdf on the bytes of a PDF.

mod fill;
mod tidy;

pub(super) use fill::fill;
use lopdf::{Dictionary, Document, Object, ObjectId};
pub(super) use tidy::without_removed_pages;

/// The page entries a page can take from the page list above it.
const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// How deep a page list may nest. A damaged PDF can make its page list a loop.
const MAX_DEPTH: usize = 64;

/// About how many bytes the pages' own copies may take in all. Pages that share one long entry
/// would each get a copy, so a small crafted PDF could otherwise ask for more memory than there is.
const MAX_COPIED: usize = 128 << 20;

fn failed(error: impl std::fmt::Display) -> String {
    format!("Could not read the PDF's objects: {error}")
}

/// Gives every page its own copy of each entry it takes from the page list, and its own list of
/// contents, so that changing one page in place changes no other page. A copied entry that is a
/// reference stays a reference: the page still shares the fonts, pictures and layers themselves.
pub(super) fn own_page_entries(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut doc = Document::load_mem(bytes).map_err(failed)?;
    give_own_entries(&mut doc)?;
    save(&mut doc)
}

/// The bytes of `own_page_entries`, or `bytes` as they are when that fails, and the annotations
/// of each page, in order. PDFium keeps the numbers of the objects when it saves, so these name
/// the same annotations in the PDF that PDFium makes from the bytes.
pub(super) fn arranged_base(bytes: Vec<u8>) -> (Vec<u8>, Vec<Vec<ObjectId>>) {
    let Ok(mut doc) = Document::load_mem(&bytes) else {
        return (bytes, Vec::new());
    };
    let page_annots = doc
        .page_iter()
        .map(|page| annots(&doc, doc.get_dictionary(page).ok().and_then(|p| p.get(b"Annots").ok())))
        .collect();
    let owned = give_own_entries(&mut doc).and_then(|()| save(&mut doc));
    (owned.unwrap_or(bytes), page_annots)
}

/// The references in a page's list of annotations, `list`.
fn annots(doc: &Document, list: Option<&Object>) -> Vec<ObjectId> {
    let list = list.and_then(|a| resolve(doc, a)).and_then(|a| a.as_array().ok());
    list.map(|list| list.iter().filter_map(|a| a.as_reference().ok()).collect())
        .unwrap_or_default()
}

/// The work of `own_page_entries`, on a PDF already read.
fn give_own_entries(doc: &mut Document) -> Result<(), String> {
    let pages: Vec<ObjectId> = doc.page_iter().collect();
    let mut copied = 0;
    for page in pages {
        let inherited: Vec<(&[u8], Object)> = INHERITED
            .iter()
            .filter_map(|&key| inherited(doc, page, key).map(|value| (key, value)))
            .collect();
        let contents = shared_contents(doc, page);
        copied += inherited.iter().map(|(_, value)| size(value)).sum::<usize>();
        copied += contents.as_ref().map_or(0, size);
        if copied > MAX_COPIED {
            return Err(failed("its pages share too much."));
        }
        let dict = doc.get_dictionary_mut(page).map_err(failed)?;
        for (key, value) in inherited {
            dict.set(key, value);
        }
        if let Some(contents) = contents {
            dict.set("Contents", contents);
        }
    }
    Ok(())
}

/// The bytes of `doc`, without the objects nothing refers to, such as a look that a new one
/// replaced: they would keep old content in the file.
fn save(doc: &mut Document) -> Result<Vec<u8>, String> {
    doc.prune_objects();
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(failed)?;
    Ok(out)
}

/// About how many bytes `object` takes in memory, counting what is inside it.
fn size(object: &Object) -> usize {
    size_of::<Object>()
        + match object {
            Object::Array(list) => list.iter().map(size).sum(),
            Object::Dictionary(dict) => dict.iter().map(|(key, value)| key.len() + size(value)).sum(),
            Object::Name(text) | Object::String(text, _) => text.len(),
            _ => 0,
        }
}

/// Follows a reference, or takes a direct object as it is.
fn resolve<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Object> {
    doc.dereference(object).ok().map(|(_, object)| object)
}

/// The PDF's form, to change.
fn form_mut(doc: &mut Document) -> Result<&mut Dictionary, String> {
    let form = doc.catalog().map_err(failed)?.get(b"AcroForm").map_err(failed)?.clone();
    match form {
        Object::Reference(id) => doc.get_dictionary_mut(id).map_err(failed),
        _ => doc
            .catalog_mut()
            .map_err(failed)?
            .get_mut(b"AcroForm")
            .and_then(Object::as_dict_mut)
            .map_err(failed),
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Stream, dictionary};

    /// A PDF of `pages` pages that all refer to one list of `parts` contents, and take resources
    /// with a text of `text` bytes from the page list.
    fn shared(pages: usize, parts: usize, text: usize) -> Vec<u8> {
        let mut doc = Document::with_version("1.7");
        let part = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
        let list = doc.add_object(vec![Object::Reference(part); parts]);
        let tree = doc.new_object_id();
        let kids: Vec<Object> = (0..pages)
            .map(|_| {
                let page = dictionary! { "Type" => "Page", "Parent" => tree, "Contents" => list };
                doc.add_object(page).into()
            })
            .collect();
        let tree_dict = dictionary! {
            "Type" => "Pages", "Kids" => kids, "Count" => pages as i64, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Text" => Object::string_literal(vec![b'x'; text]) },
        };
        doc.objects.insert(tree, tree_dict.into());
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
        doc.trailer.set("Root", catalog);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn pages_get_their_own_entries_unless_the_copies_would_be_too_many() {
        // (pages, parts in the shared list, bytes of shared text, copies made)
        let cases = [(3, 2, 10, true), (2, 1000, 10, true), (200, 1, 1 << 20, false)];
        for (pages, parts, text, made) in cases {
            let result = own_page_entries(&shared(pages, parts, text));
            assert_eq!(result.is_ok(), made, "{pages} pages, {parts} parts, {text} bytes");
            if let Ok(bytes) = result {
                let doc = Document::load_mem(&bytes).unwrap();
                for page in doc.page_iter() {
                    let page = doc.get_dictionary(page).unwrap();
                    assert!(
                        page.get(b"Contents").unwrap().as_array().is_ok(),
                        "the page has its own list"
                    );
                    assert!(page.has(b"MediaBox"), "the page has its own size");
                }
            }
        }
    }
}
