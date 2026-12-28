//! Changing markups by adding to the end of a PDF, as the PDF standard's "incremental update" does.
//!
//! Everything already in the PDF stays byte for byte, so PDFium reads it as before, and nothing has
//! to be written again. That needs a PDF that lopdf reads without repairing anything. For any other
//! the whole PDF is written again (`markup::change_markups`), from what PDFium made of it.

use super::markup::{MarkupEdit, edit};
use super::{failed, pages_of};
use lopdf::{Document, IncrementalDocument, LoadOptions, Object, ObjectId};
use std::collections::{BTreeMap, HashSet};

/// Makes the change in a PDF of `count` pages. Returns the new PDF, or an error when the PDF is
/// not one to add to.
pub(in crate::engine) fn append_markups(bytes: &[u8], change: MarkupEdit, count: usize) -> Result<Vec<u8>, String> {
    let strict = LoadOptions {
        strict: true,
        ..LoadOptions::default()
    };
    let mut doc = Document::load_mem_with_options(bytes, strict).map_err(failed)?;
    // The places in the added part count from the start of the file, not from a later "%PDF".
    let plain = bytes.starts_with(b"%PDF-") && doc.encryption_state.is_none() && !doc.is_encrypted();
    if !plain || doc.xref_recovery.is_some() {
        return Err(failed("it is encrypted or damaged."));
    }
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
