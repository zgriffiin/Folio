//! Taking out what a save leaves of the pages it removed.
//!
//! PDFium removes a page from the page list, but the page's content and its form fields with their
//! values can stay in the file, so text the user deleted would still be there.

use super::{MAX_DEPTH, failed, form_mut, resolve, save};
use lopdf::{Document, Object, ObjectId};
use std::collections::HashSet;

/// Empties the pages that are not in the page list, takes their widgets out of the form, and
/// leaves out every object nothing refers to now.
pub(in crate::engine) fn without_removed_pages(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut doc = Document::load_mem(bytes).map_err(failed)?;
    let kept: HashSet<ObjectId> = doc.page_iter().collect();
    let removed: HashSet<ObjectId> = doc
        .objects
        .iter()
        .filter(|(id, object)| !kept.contains(id) && is_page(object))
        .map(|(&id, _)| id)
        .collect();
    for &id in &removed {
        // A bookmark or link may still refer to the page itself.
        if let Ok(page) = doc.get_dictionary_mut(id) {
            for key in [b"Contents".as_slice(), b"Resources", b"Annots", b"Thumb"] {
                page.remove(key);
            }
        }
    }
    // PDFium may have taken out the page object itself, so a widget is known to be on a removed
    // page by its page not being in the list. Some PDFs name the wrong page; such a widget is
    // still in the annotations of a page that is.
    let shown: HashSet<ObjectId> = kept.iter().flat_map(|&page| annots(&doc, page)).collect();
    drop_widgets(&mut doc, &|widget, page| {
        !shown.contains(&widget) && !kept.contains(&page)
    });
    save(&mut doc)
}

fn is_page(object: &Object) -> bool {
    let kind = object.as_dict().ok().and_then(|d| d.get(b"Type").ok());
    kind.and_then(|k| k.as_name().ok()) == Some(b"Page".as_slice())
}

/// The annotations of a page.
fn annots(doc: &Document, page: ObjectId) -> Vec<ObjectId> {
    let list = doc.get_dictionary(page).ok().and_then(|p| p.get(b"Annots").ok());
    let list = list.and_then(|l| resolve(doc, l)).and_then(|l| l.as_array().ok());
    list.into_iter()
        .flatten()
        .filter_map(|a| a.as_reference().ok())
        .collect()
}

/// Whether a widget, on the page it names, goes.
type Goes<'a> = &'a dyn Fn(ObjectId, ObjectId) -> bool;

/// Takes the widgets that go out of the form, and the fields left with none.
fn drop_widgets(doc: &mut Document, goes: Goes<'_>) {
    let Some(form) = doc.catalog().ok().and_then(|c| c.get(b"AcroForm").ok()) else {
        return;
    };
    let fields = resolve(doc, form)
        .and_then(|f| f.as_dict().ok())
        .and_then(|f| f.get(b"Fields").ok())
        .and_then(|f| resolve(doc, f))
        .and_then(|f| f.as_array().ok());
    let Some(fields) = fields else { return };
    let mut cut = Cut {
        doc,
        goes,
        seen: HashSet::new(),
        kids: Vec::new(),
    };
    let fields = cut.keep(fields, MAX_DEPTH);
    let kids = cut.kids;
    for (id, left) in kids {
        if let Ok(field) = doc.get_dictionary_mut(id) {
            field.set("Kids", left);
        }
    }
    if let Ok(form) = form_mut(doc) {
        form.set("Fields", fields);
    }
}

/// The work of `drop_widgets`: the new lists of kids are gathered, then set.
struct Cut<'a> {
    doc: &'a Document,
    goes: Goes<'a>,
    /// Fields already looked at; a damaged form can list a field twice or loop.
    seen: HashSet<ObjectId>,
    kids: Vec<(ObjectId, Vec<Object>)>,
}

impl Cut<'_> {
    /// The fields of `list` that still have a widget on a page in the page list.
    fn keep(&mut self, list: &[Object], depth: usize) -> Vec<Object> {
        list.iter().filter(|item| self.stays(item, depth)).cloned().collect()
    }

    fn stays(&mut self, item: &Object, depth: usize) -> bool {
        let Ok(id) = item.as_reference() else { return true };
        if !self.seen.insert(id) || depth == 0 {
            return true;
        }
        let doc = self.doc;
        let Ok(field) = doc.get_dictionary(id) else {
            return false;
        };
        let kids = field.get(b"Kids").ok().and_then(|k| resolve(doc, k));
        if let Some(kids) = kids.and_then(|k| k.as_array().ok()) {
            let left = self.keep(kids, depth - 1);
            let stays = !left.is_empty() || kids.is_empty();
            if left.len() != kids.len() {
                self.kids.push((id, left));
            }
            return stays;
        }
        let page = field.get(b"P").and_then(Object::as_reference);
        !page.is_ok_and(|page| (self.goes)(id, page))
    }
}
