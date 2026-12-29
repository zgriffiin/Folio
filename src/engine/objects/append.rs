//! Changing markups by adding to the end of a PDF, as the PDF standard's "incremental update" does.
//!
//! Everything already in the PDF stays byte for byte, encrypted or not, so PDFium reads it as before,
//! and what lopdf cannot read is not lost. That needs a PDF whose table of objects can be found. A
//! PDF that is too damaged for that is written again as a whole (`markup::change_markups`), from what
//! PDFium made of it.

use super::markup::{MarkupEdit, edit};
use super::{failed, pages_of};
use lopdf::{Document, IncrementalDocument, Object, ObjectId};
use std::collections::{BTreeMap, HashSet};

/// Makes the change in a PDF of `count` pages. Returns the new PDF, or an error when the PDF is not
/// one to add to.
pub(in crate::engine) fn append_markups(bytes: &[u8], change: MarkupEdit, count: usize) -> Result<Vec<u8>, String> {
    // Places in a PDF count from its "%PDF", which can have other bytes before it.
    let start = bytes.windows(5).take(1024).position(|w| w == b"%PDF-");
    let bytes = &bytes[start.unwrap_or(0)..];
    let mut doc = Document::load_mem(bytes).map_err(failed)?;
    if doc.xref_recovery.is_some() {
        return Err(failed("its table of objects is damaged."));
    }
    let last = doc.max_id;
    let pages = pages_of(&doc, count)?;
    let used_before = doc.traverse_objects(|_| {});
    let touched = edit(&mut doc, &pages, change)?;
    let used: HashSet<ObjectId> = doc.traverse_objects(|_| {}).into_iter().collect();

    let mut changed: BTreeMap<ObjectId, Object> = doc.objects.split_off(&(last + 1, 0));
    // New ones are there already.
    for id in touched.into_iter().filter(|id| id.0 <= last) {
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
