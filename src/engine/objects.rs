//! Changes to PDF objects that PDFium's API cannot reach, made with lopdf on the bytes of a PDF.

mod append;
mod combine;
mod copy;
mod fill;
mod fonts;
mod markup;
mod places;
mod rename;
mod resources;
mod tags;
mod tidy;

pub(super) use append::append_markups;
pub(super) use combine::Copied;
pub(super) use fill::fill;
use lopdf::{Dictionary, Document, Object, ObjectId};
pub(super) use markup::{MarkupEdit, NewAnnotation, change_markups};
use std::collections::HashSet;
pub(super) use tidy::Removed;

/// The page entries a page can take from the page list above it.
const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// How deep a page list may nest. A damaged PDF can make its page list a loop.
const MAX_DEPTH: usize = 64;

/// The most entries a page list may have in all, which is the most pages in PDFium. A small crafted
/// PDF could name one long part of its list many times.
const MAX_PAGES: usize = 1 << 20;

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

/// The bytes of `own_page_entries`, or `bytes` as they are when that fails, and what the pages that
/// are not in `kept` have. PDFium keeps the numbers of the objects when it saves, so these name the
/// same objects in the PDF that PDFium makes from the bytes.
pub(super) fn arranged_base(bytes: Vec<u8>, kept: &HashSet<u32>) -> (Vec<u8>, Removed) {
    let Ok(mut doc) = Document::load_mem(&bytes) else {
        return (bytes, Removed::default());
    };
    let pages = (0..).zip(page_ids(&doc));
    let gone: Vec<ObjectId> = pages.filter(|(i, _)| !kept.contains(i)).map(|(_, page)| page).collect();
    let owned = give_own_entries(&mut doc).and_then(|()| save(&mut doc));
    let list = |page: &ObjectId| annots(&doc, doc.get_dictionary(*page).ok().and_then(|p| p.get(b"Annots").ok()));
    let removed = Removed {
        annots: gone.iter().flat_map(list).collect(),
        resources: resources::listed(&doc, &gone),
    };
    (owned.unwrap_or(bytes), removed)
}

/// Finishes a built PDF, whose pages were put in order in a copy of a whole form: brings in the
/// form fields of the pages `copied` in from other forms and, when pages were `removed`, takes out
/// what is left of them. `in_place` tells for each page whether it was in the form from the start.
/// A PDF that cannot be read again is an error only when pages were removed: what is left of them
/// must not be saved without the user knowing.
pub(super) fn finish(
    bytes: Vec<u8>,
    in_place: &[bool],
    removed: Option<&Removed>,
    copied: &[Copied],
) -> Result<Vec<u8>, String> {
    if removed.is_none() && copied.is_empty() {
        return Ok(bytes);
    }
    let finished = finished(&bytes, in_place, removed, copied);
    if removed.is_none() {
        return Ok(finished.unwrap_or(bytes));
    }
    finished
}

fn finished(bytes: &[u8], in_place: &[bool], removed: Option<&Removed>, copied: &[Copied]) -> Result<Vec<u8>, String> {
    let mut doc = Document::load_mem(bytes).map_err(failed)?;
    // When PDFium and lopdf read different numbers of pages, they disagree on which pages are kept.
    if page_ids(&doc).into_iter().collect::<HashSet<_>>().len() != in_place.len() {
        return Err(failed("its list of pages is damaged."));
    }
    if !copied.is_empty() {
        // Fields that cannot be brought in stay as they look.
        let _ = combine::add_fields(&mut doc, copied);
    }
    if let Some(removed) = removed {
        tidy::without_removed_pages(&mut doc, in_place, removed)?;
    }
    save(&mut doc)
}

/// The pages of a PDF, in order. Like PDFium, it takes everything in the page list that has no
/// `Kids` for a page, whatever type it says it has, so both give a page the same number. None when
/// they are too many to be true.
fn page_ids(doc: &Document) -> Vec<ObjectId> {
    let top = doc
        .catalog()
        .and_then(|c| c.get(b"Pages"))
        .and_then(Object::as_reference);
    let mut waiting: Vec<ObjectId> = top.into_iter().collect();
    let mut seen = HashSet::new();
    let mut pages = Vec::new();
    let mut named = 0;
    while let Some(id) = waiting.pop() {
        // A page that is missing counts, so a damaged page list does not pass for a shorter one.
        match doc.get_dictionary(id).and_then(|dict| dict.get(b"Kids")) {
            Err(_) => pages.push(id),
            // A damaged page list can loop.
            Ok(kids) if seen.insert(id) => {
                let kids = resolve(doc, kids).and_then(|k| k.as_array().ok());
                named += kids.map_or(0, Vec::len);
                if named > MAX_PAGES {
                    return Vec::new();
                }
                let kids = kids.into_iter().flatten().rev();
                waiting.extend(kids.filter_map(|kid| kid.as_reference().ok()));
            }
            Ok(_) => {}
        }
    }
    pages
}

/// Counts the copies made of lists that several objects share. Each of them gets a copy of its own
/// when it changes, so a small crafted PDF could otherwise ask for more memory than there is.
#[derive(Default)]
struct Copies {
    seen: HashSet<ObjectId>,
    copied: usize,
}

impl Copies {
    /// Counts a copy of `list`, when it is an object that was copied before. An error when the
    /// copies are too many.
    fn count(&mut self, doc: &Document, list: &Object) -> Result<(), String> {
        let Ok((Some(id), list)) = doc.dereference(list) else {
            return Ok(());
        };
        let copied = if self.seen.insert(id) { 0 } else { size(list) };
        self.add(copied)
    }

    /// Counts `bytes` that a copy takes.
    fn add(&mut self, bytes: usize) -> Result<(), String> {
        self.copied += bytes;
        match self.copied {
            ..=MAX_COPIED => Ok(()),
            _ => Err(failed("its parts share too much.")),
        }
    }
}

/// The pages of a PDF in which PDFium found `count` pages.
fn pages_of(doc: &Document, count: usize) -> Result<Vec<ObjectId>, String> {
    let pages = page_ids(doc);
    // A damaged page list can be read in two ways; then a page number could name another page.
    if pages.len() != count {
        return Err("The PDF's list of pages is damaged, so the page cannot be changed.".into());
    }
    Ok(pages)
}

/// The zero-based page `index` of `pages`.
fn page_at(pages: &[ObjectId], index: u32) -> Result<ObjectId, String> {
    let page = pages.get(index as usize).copied();
    page.ok_or_else(|| "The page is no longer in the PDF.".to_string())
}

/// The references in a page's list of annotations, `list`.
fn annots(doc: &Document, list: Option<&Object>) -> Vec<ObjectId> {
    let list = list.and_then(|a| resolve(doc, a)).and_then(|a| a.as_array().ok());
    list.map(|list| list.iter().filter_map(|a| a.as_reference().ok()).collect())
        .unwrap_or_default()
}

/// The work of `own_page_entries`, on a PDF already read.
fn give_own_entries(doc: &mut Document) -> Result<(), String> {
    let pages = page_ids(doc);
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

/// Whether a dictionary is a form field or a widget.
fn is_field(dict: &Dictionary) -> bool {
    dict.has(b"FT")
        || dict.has(b"T")
        || dict.has(b"Kids")
        || dict
            .get(b"Subtype")
            .is_ok_and(|s| s == &Object::Name(b"Widget".to_vec()))
}

/// Whether a dictionary is an annotation: a comment, a link, or a widget.
fn is_annotation(dict: &Dictionary) -> bool {
    dict.has(b"Subtype") && dict.has(b"Rect")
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

    /// Parts of a page list can share one long list of parts. Reading it stops, instead of gathering
    /// millions of pages from a small file.
    #[test]
    fn a_page_list_that_names_itself_over_and_over_has_no_pages() {
        let parts = 2000;
        let mut doc = Document::with_version("1.7");
        let list = doc.new_object_id();
        let mut kids: Vec<Object> = (0..parts)
            .map(|_| doc.add_object(dictionary! { "Type" => "Pages", "Kids" => list }).into())
            .collect();
        let top = kids[0].clone();
        kids.push(doc.add_object(dictionary! { "Type" => "Page" }).into());
        doc.objects.insert(list, kids.into());
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => top.clone() });
        doc.trailer.set("Root", catalog);
        assert!(page_ids(&doc).is_empty());
        // The list can also name the same part, already read, each time.
        let Ok(kids) = doc.get_object_mut(list).and_then(Object::as_array_mut) else {
            panic!("the list");
        };
        let named = std::mem::replace(kids, vec![top.clone(); parts]);
        doc.get_dictionary_mut(top.as_reference().unwrap())
            .unwrap()
            .set("Kids", named);
        assert!(page_ids(&doc).is_empty());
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
