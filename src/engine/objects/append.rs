//! Changing markups by adding to the end of a PDF, as the PDF standard's "incremental update" does.
//!
//! Everything already in the PDF stays byte for byte, encrypted or not, so PDFium reads it as before,
//! and what lopdf cannot read is not lost. That needs a PDF whose table of objects can be found. A
//! PDF that is too damaged for that is written again as a whole (`markup::change_markups`), from what
//! PDFium made of it.
//!
//! Some programs write the lines of that table a byte too short. PDFium then looks through the whole
//! PDF for its objects each time it loads a copy, and no pages are drawn meanwhile. When lopdf read
//! all of such a PDF, it is written again here, with a table as it should be.

use super::markup::{MarkupEdit, edit};
use super::{failed, page_at, pages_of, resolve, save};
use lopdf::xref::XrefEntry;
use lopdf::{Document, IncrementalDocument, LoadOptions, Object, ObjectId};
use std::collections::{BTreeMap, HashSet};

/// Makes the change in a PDF of `count` pages. Returns the new PDF, or an error when the PDF is not
/// one to add to.
pub(in crate::engine) fn append_markups(bytes: &[u8], change: MarkupEdit, count: usize) -> Result<Vec<u8>, String> {
    // Places in a PDF count from its "%PDF", which can have other bytes before it.
    let start = bytes.windows(5).take(1024).position(|w| w == b"%PDF-");
    let bytes = &bytes[start.unwrap_or(0)..];
    let options = |strict| LoadOptions {
        strict,
        ..LoadOptions::default()
    };
    let strict = Document::load_mem_with_options(bytes, options(true));
    let is_strict = strict.is_ok();
    let mut doc = strict
        .or_else(|_| Document::load_mem_with_options(bytes, options(false)))
        .map_err(failed)?;
    if doc.xref_recovery.is_some() {
        return Err(failed("its table of objects is damaged."));
    }
    let last = doc.max_id;
    let pages = pages_of(&doc, count)?;
    if !can_make(&doc, &pages, &change) {
        return Err(failed("a part of it that the change needs is damaged."));
    }
    if !is_strict && doc.encryption_state.is_none() && is_whole(&doc) && has_whole_streams(&doc) {
        edit(&mut doc, &pages, change)?;
        return save(&mut doc);
    }
    let used_before = doc.traverse_objects(|_| {});
    let touched = edit(&mut doc, &pages, change)?;
    let used: HashSet<ObjectId> = doc.traverse_objects(|_| {}).into_iter().collect();

    let mut changed: BTreeMap<ObjectId, Object> = doc.objects.split_off(&(last + 1, 0));
    // New ones are there already. One that is named twice must not be taken out twice.
    let touched: HashSet<ObjectId> = touched.into_iter().filter(|id| id.0 <= last).collect();
    for id in touched {
        changed.insert(id, doc.objects.remove(&id).unwrap_or(Object::Null));
    }
    // What only a deleted markup or an old comment used must not stay readable in the PDF.
    let unused = used_before.into_iter().filter(|id| !used.contains(id));
    changed.extend(unused.map(|id| (id, Object::Null)));

    // Lets go of the PDF's own objects before its bytes are copied.
    doc.objects.clear();
    let mut update = IncrementalDocument::create_from(bytes.to_vec(), doc);
    update.new_document.objects = changed;
    let mut out = Vec::with_capacity(bytes.len() + 4096);
    update.save_to(&mut out).map_err(failed)?;
    Ok(out)
}

/// Whether all that the change needs was read. lopdf leaves out an object that it cannot read.
fn can_make(doc: &Document, pages: &[ObjectId], change: &MarkupEdit) -> bool {
    let MarkupEdit::Add(new) = change else {
        // Any part of the PDF can use what the change takes out.
        return is_whole(doc);
    };
    // Without its list, the page would lose the annotations that it has.
    new.iter().all(|new| {
        let page = page_at(pages, new.page).and_then(|page| doc.get_dictionary(page).map_err(failed));
        let list = page.map(|page| page.get(b"Annots").ok());
        list.is_ok_and(|l| l.is_none_or(|l| resolve(doc, l).is_some_and(|l| l.as_array().is_ok())))
    })
}

/// Whether every object that the PDF lists was read.
fn is_whole(doc: &Document) -> bool {
    let key = doc.encryption_state.as_ref().and_then(|s| s.encrypt_object_id());
    doc.reference_table.entries.iter().all(|(&id, entry)| {
        let id = match *entry {
            XrefEntry::Normal { generation, .. } => (id, generation),
            XrefEntry::Compressed { .. } => (id, 0),
            XrefEntry::Free | XrefEntry::UnusableFree => return true,
        };
        // The key to an encrypted PDF is not kept among its objects.
        doc.objects.contains_key(&id) || key == Some(id)
    })
}

/// Whether every stream was read to its end. lopdf leaves one empty when it does not find its length.
fn has_whole_streams(doc: &Document) -> bool {
    doc.objects.values().all(|object| {
        let Object::Stream(stream) = object else { return true };
        let length = stream.dict.get(b"Length").ok().and_then(|l| resolve(doc, l));
        length.is_some_and(|l| l.as_i64().is_ok_and(|l| usize::try_from(l) == Ok(stream.content.len())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::xref::XrefType;
    use lopdf::{Stream, dictionary};

    /// A PDF of a page, with a table of objects whose lines are a byte too short. `length` is that of
    /// the page's drawing.
    fn with_short_lines(length: Object) -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        doc.reference_table.cross_reference_type = XrefType::CrossReferenceTable;
        let pages = doc.new_object_id();
        let mut drawing = Stream::new(dictionary! {}, b"0 0 9 9 re f".to_vec());
        drawing.dict.set("Length", length);
        let drawing = doc.add_object(drawing);
        let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages, "Contents" => drawing });
        let list = dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 };
        doc.objects.insert(pages, list.into());
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let table = bytes.windows(6).rposition(|w| w == b"\nxref\n").unwrap();
        let lines = String::from_utf8(bytes.split_off(table)).unwrap();
        [bytes, lines.replace(" \n", "\n").into_bytes()].concat()
    }

    #[test]
    fn a_pdf_is_written_again_for_its_table_only_when_all_of_it_was_read() {
        for (length, again) in [(Object::from(12), true), (Object::Reference((99, 0)), false)] {
            let pdf = with_short_lines(length);
            let made = append_markups(&pdf, MarkupEdit::Add(Vec::new()), 1).unwrap();
            assert_eq!(!made.starts_with(&pdf), again);
            let strict = LoadOptions {
                strict: true,
                ..LoadOptions::default()
            };
            assert_eq!(Document::load_mem_with_options(&made, strict).is_ok(), again);
        }
    }
}
