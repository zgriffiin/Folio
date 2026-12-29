//! Changing markups by adding to the end of a PDF, as the PDF standard's "incremental update" does.
//!
//! Everything already in the PDF stays byte for byte, encrypted or not, so PDFium reads it as before,
//! and what lopdf cannot read is not lost. That needs a PDF whose table of objects can be found. A
//! PDF that is too damaged for that is written again as a whole (`markup::change_markups`), from what
//! PDFium made of it.

use super::markup::{MarkupEdit, edit};
use super::{failed, page_at, pages_of, resolve};
use lopdf::xref::XrefEntry;
use lopdf::{Document, IncrementalDocument, Object, ObjectId};
use std::collections::{BTreeMap, HashSet};

/// Numbers of objects from here on are not looked at, so that new objects stay below 4,194,304, the
/// most that PDFium reads.
const MAX_NAMED: u32 = 4_000_000;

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
    let pages = pages_of(&doc, count)?;
    let used_before = doc.traverse_objects(|_| {});
    if !can_make(&doc, &pages, &used_before, &change) {
        return Err(failed("a part of it that the change needs is damaged."));
    }
    // The table can leave out an object that a page uses, which PDFium finds all the same. A new one
    // must not get its number.
    let named = used_before.iter().map(|id| id.0).filter(|&n| n < MAX_NAMED);
    let last = named.fold(doc.max_id, u32::max);
    doc.max_id = last;
    let only_adds = matches!(change, MarkupEdit::Add(_));
    let touched = edit(&mut doc, &pages, change)?;
    // What only a deleted markup or an old comment used must not stay readable in the PDF.
    let unused: Vec<ObjectId> = if only_adds {
        Vec::new()
    } else {
        let used: HashSet<ObjectId> = doc.traverse_objects(|_| {}).into_iter().collect();
        used_before.into_iter().filter(|id| !used.contains(id)).collect()
    };

    let mut changed: BTreeMap<ObjectId, Object> = doc.objects.split_off(&(last + 1, 0));
    // New ones are there already. One that is named twice must not be taken out twice.
    let touched: HashSet<ObjectId> = touched.into_iter().filter(|id| id.0 <= last).collect();
    for id in touched {
        changed.insert(id, doc.objects.remove(&id).unwrap_or(Object::Null));
    }
    changed.extend(unused.into_iter().map(|id| (id, Object::Null)));

    // Lets go of the PDF's own objects before its bytes are copied.
    doc.objects.clear();
    let mut update = IncrementalDocument::create_from(bytes.to_vec(), doc);
    update.new_document.objects = changed;
    let mut out = Vec::with_capacity(bytes.len() + 4096);
    update.save_to(&mut out).map_err(failed)?;
    Ok(out)
}

/// Whether all that the change needs was read. lopdf leaves out an object that it cannot read. `used`
/// are the objects that the PDF refers to.
fn can_make(doc: &Document, pages: &[ObjectId], used: &[ObjectId], change: &MarkupEdit) -> bool {
    let MarkupEdit::Add(new) = change else {
        // Any part of the PDF can use what the change takes out.
        return is_whole(doc, used);
    };
    // Without its list, the page would lose the annotations that it has.
    new.iter().all(|new| {
        let page = page_at(pages, new.page).and_then(|page| doc.get_dictionary(page).map_err(failed));
        let list = page.map(|page| page.get(b"Annots").ok());
        list.is_ok_and(|l| l.is_none_or(|l| resolve(doc, l).is_some_and(|l| l.as_array().is_ok())))
    })
}

/// Whether every object that the PDF lists or refers to was read. PDFium can find one that is not
/// where the PDF says.
fn is_whole(doc: &Document, used: &[ObjectId]) -> bool {
    // The key to an encrypted PDF is not kept among its objects.
    let key = doc.encryption_state.as_ref().and_then(|s| s.encrypt_object_id());
    let is_read = |id: ObjectId| doc.objects.contains_key(&id) || key == Some(id);
    let listed = doc.reference_table.entries.iter().all(|(&id, entry)| {
        let id = match *entry {
            XrefEntry::Normal { generation, .. } => (id, generation),
            XrefEntry::Compressed { .. } => (id, 0),
            XrefEntry::Free | XrefEntry::UnusableFree => return true,
        };
        is_read(id)
    });
    listed && used.iter().all(|&id| is_read(id))
}
