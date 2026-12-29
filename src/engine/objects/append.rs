//! Changing markups by adding to the end of a PDF, as the PDF standard's "incremental update" does.
//!
//! Everything already in the PDF stays byte for byte, so PDFium reads it as before, and nothing has
//! to be written again. That needs a PDF that follows the standard closely. One that is encrypted,
//! or whose table of objects is written a little differently, is written again as a whole. A damaged
//! one is written from what PDFium made of it (`markup::change_markups`).

use super::markup::{MarkupEdit, edit};
use super::{failed, pages_of, save};
use lopdf::xref::XrefEntry;
use lopdf::{Document, IncrementalDocument, LoadOptions, Object, ObjectId};
use std::collections::{BTreeMap, HashSet};

/// Makes the change in a PDF of `count` pages. Returns the new PDF, or an error when the PDF is
/// damaged.
pub(in crate::engine) fn change_as_written(bytes: &[u8], change: MarkupEdit, count: usize) -> Result<Vec<u8>, String> {
    let options = |strict| LoadOptions {
        strict,
        ..LoadOptions::default()
    };
    // The places in the added part count from the start of the file, not from a later "%PDF".
    if bytes.starts_with(b"%PDF-")
        && let Ok(doc) = Document::load_mem_with_options(bytes, options(true))
        && doc.xref_recovery.is_none()
        && doc.encryption_state.is_none()
        && !doc.is_encrypted()
    {
        return append(bytes, doc, change, count);
    }
    let mut doc = Document::load_mem_with_options(bytes, options(false)).map_err(failed)?;
    if doc.xref_recovery.is_some() || !is_whole(&doc) {
        return Err(failed("it is damaged."));
    }
    let pages = pages_of(&doc, count)?;
    edit(&mut doc, &pages, change)?;
    save(&mut doc)
}

/// Whether every object that the PDF lists was read. lopdf leaves out one that it cannot read, which
/// would then be missing from the new PDF without anyone knowing.
fn is_whole(doc: &Document) -> bool {
    let read = |id: ObjectId| {
        // The key to an encrypted PDF is not kept among its objects.
        let key = doc
            .encryption_state
            .as_ref()
            .and_then(|state| state.encrypt_object_id());
        doc.objects.contains_key(&id) || key == Some(id)
    };
    doc.reference_table.entries.iter().all(|(&id, entry)| match *entry {
        XrefEntry::Normal { generation, .. } => read((id, generation)),
        XrefEntry::Compressed { .. } => read((id, 0)),
        XrefEntry::Free | XrefEntry::UnusableFree => true,
    })
}

/// Adds the change to the end of the PDF `bytes`, which was read as `doc`.
fn append(bytes: &[u8], mut doc: Document, change: MarkupEdit, count: usize) -> Result<Vec<u8>, String> {
    let last = doc.max_id;
    let pages = pages_of(&doc, count)?;
    let used_before = doc.traverse_objects(|_| {});
    let touched = edit(&mut doc, &pages, change)?;
    let used: HashSet<ObjectId> = doc.traverse_objects(|_| {}).into_iter().collect();

    let mut changed: BTreeMap<ObjectId, Object> = doc.objects.split_off(&(last + 1, 0));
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
