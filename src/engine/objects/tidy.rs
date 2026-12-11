//! Taking out what a save leaves of the pages it removed.
//!
//! PDFium removes a page from the page list, but the page's form fields with their values, and
//! the content only they refer to, stay in the file, so text the user deleted would still be there.

use super::{MAX_DEPTH, failed, form_mut, resolve, save};
use lopdf::{Document, Object, ObjectId};
use std::collections::{HashMap, HashSet};

/// Takes the widgets of pages that are not in the page list out of the form, and the form's XFA
/// copy, which holds the values of every field, and leaves out every object nothing refers to now.
/// `count` is the number of pages PDFium reads in the PDF; when lopdf reads another number, the
/// two disagree on which pages are kept, so nothing is taken out. `removed` holds the annotations
/// the removed pages had.
pub(in crate::engine) fn without_removed_pages(
    bytes: &[u8],
    count: usize,
    removed: &HashSet<ObjectId>,
) -> Result<Vec<u8>, String> {
    let mut doc = Document::load_mem(bytes).map_err(failed)?;
    let kept: HashSet<ObjectId> = doc.page_iter().collect();
    if kept.len() != count {
        return Err(failed("its list of pages is damaged."));
    }
    // A widget is on a removed page when that page listed it, or when the page it names is not in
    // the list; the page it names is optional, and can be wrong. A widget in the annotations of a
    // kept page stays.
    let shown = shown(&doc, &kept);
    drop_widgets(&mut doc, &|widget, page| {
        let on_removed = removed.contains(&widget) || page.is_some_and(|page| !kept.contains(&page));
        on_removed && !shown.contains(&widget)
    });
    if let Ok(form) = form_mut(&mut doc) {
        form.remove(b"XFA");
    }
    drop_page_guides(&mut doc)?;
    save(&mut doc)
}

/// Takes out what describes or leads to pages, and can hold their words: the tags of a tagged
/// PDF, with their alternative text, the bookmarks, the named places and the article threads,
/// which the kept pages' beads also lead to. A save that copies pages into a new PDF keeps none
/// of them either.
fn drop_page_guides(doc: &mut Document) -> Result<(), String> {
    let pages: Vec<ObjectId> = doc.page_iter().collect();
    for page in pages {
        if let Ok(page) = doc.get_dictionary_mut(page) {
            page.remove(b"B");
        }
    }
    let catalog = doc.catalog_mut().map_err(failed)?;
    for key in [
        b"StructTreeRoot".as_slice(),
        b"MarkInfo",
        b"Outlines",
        b"Dests",
        b"Threads",
    ] {
        catalog.remove(key);
    }
    let names = catalog.get(b"Names").ok().cloned();
    let names = match names {
        Some(Object::Reference(id)) => doc.get_dictionary_mut(id).ok(),
        Some(_) => doc
            .catalog_mut()
            .map_err(failed)?
            .get_mut(b"Names")
            .and_then(Object::as_dict_mut)
            .ok(),
        None => None,
    };
    if let Some(names) = names {
        names.remove(b"Dests");
    }
    Ok(())
}

/// The annotations of the pages. Pages may share one list, so each list is read once.
fn shown(doc: &Document, pages: &HashSet<ObjectId>) -> HashSet<ObjectId> {
    let mut lists = HashSet::new();
    let mut shown = HashSet::new();
    for &page in pages {
        let list = doc.get_dictionary(page).ok().and_then(|p| p.get(b"Annots").ok());
        let Some(Ok((id, list))) = list.map(|l| doc.dereference(l)) else {
            continue;
        };
        // Known by the object at the end of a chain of references, as in `has_widget`.
        if id.is_some_and(|id| !lists.insert(id)) {
            continue;
        }
        let list = list.as_array().ok();
        shown.extend(list.into_iter().flatten().filter_map(|a| a.as_reference().ok()));
    }
    shown
}

/// Whether a widget, with the page it names if any, goes.
type Goes<'a> = &'a dyn Fn(ObjectId, Option<ObjectId>) -> bool;

/// Where a field's list of kids is: in the field, or in an object of its own that fields may share.
#[derive(Clone, Copy)]
enum Kids {
    In(ObjectId),
    Shared(ObjectId),
}

/// Takes the widgets that go out of the form, and the fields left with none.
fn drop_widgets(doc: &mut Document, goes: Goes<'_>) {
    let Ok(form) = form_mut(doc).map(|f| f.clone()) else {
        return;
    };
    let fields = form.get(b"Fields").ok().and_then(|f| resolve(doc, f));
    let Some(fields) = fields.and_then(|f| f.as_array().ok()) else {
        return;
    };
    let mut cut = Cut {
        doc,
        goes,
        seen: HashSet::new(),
        lists: HashMap::new(),
        kids: Vec::new(),
        dropped: HashSet::new(),
    };
    let fields = cut.keep(fields, MAX_DEPTH);
    // The fields that are worked out from others, in order.
    let worked_out = form.get(b"CO").ok().and_then(|c| resolve(doc, c));
    let worked_out = worked_out.and_then(|c| c.as_array().ok()).map(|list| {
        let stays = |f: &&Object| f.as_reference().is_ok_and(|id| !cut.dropped.contains(&id));
        list.iter().filter(stays).cloned().collect::<Vec<_>>()
    });
    let (kids, dropped) = (std::mem::take(&mut cut.kids), std::mem::take(&mut cut.dropped));
    for (place, left) in kids {
        match place {
            Kids::In(id) => {
                if let Ok(field) = doc.get_dictionary_mut(id) {
                    field.set("Kids", left);
                }
            }
            Kids::Shared(id) => {
                doc.objects.insert(id, Object::Array(left));
            }
        }
    }
    if let Ok(form) = form_mut(doc) {
        form.set("Fields", fields);
        if let Some(worked_out) = worked_out {
            form.set("CO", worked_out);
        }
    }
    // Emptied, as PDFium empties a removed page: the tags of a tagged PDF still refer to them. A
    // damaged list of fields can name other things, which stay.
    for id in dropped {
        if doc.get_dictionary(id).is_ok_and(is_field) {
            doc.objects.insert(id, Object::Null);
        }
    }
}

/// Whether a dictionary is a form field or a widget.
fn is_field(dict: &lopdf::Dictionary) -> bool {
    dict.has(b"FT")
        || dict.has(b"T")
        || dict.has(b"Kids")
        || dict
            .get(b"Subtype")
            .is_ok_and(|s| s == &Object::Name(b"Widget".to_vec()))
}

/// The work of `drop_widgets`: the new lists of kids are gathered, then set.
struct Cut<'a> {
    doc: &'a Document,
    goes: Goes<'a>,
    /// Fields already looked at; a damaged form can list a field twice or loop.
    seen: HashSet<ObjectId>,
    /// Lists of kids in objects of their own already looked at, and whether a widget is left.
    lists: HashMap<ObjectId, bool>,
    kids: Vec<(Kids, Vec<Object>)>,
    dropped: HashSet<ObjectId>,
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
        let stays = self.has_widget(id, depth);
        if !stays {
            self.dropped.insert(id);
        }
        stays
    }

    fn has_widget(&mut self, id: ObjectId, depth: usize) -> bool {
        let doc = self.doc;
        let Ok(field) = doc.get_dictionary(id) else {
            return false;
        };
        let Ok(kids) = field.get(b"Kids") else {
            let page = field.get(b"P").and_then(Object::as_reference).ok();
            return !(self.goes)(id, page);
        };
        // The list is known by the object at the end of a chain of references, so a chain cannot
        // make it read again.
        let Ok((list, kids)) = doc.dereference(kids) else {
            return true;
        };
        let place = match list {
            Some(list) if self.lists.contains_key(&list) => return self.lists[&list],
            Some(list) => Kids::Shared(list),
            None => Kids::In(id),
        };
        let Ok(kids) = kids.as_array() else { return true };
        let left = self.keep(kids, depth - 1);
        let stays = !left.is_empty() || kids.is_empty();
        if let Kids::Shared(list) = place {
            self.lists.insert(list, stays);
        }
        if left.len() != kids.len() {
            self.kids.push((place, left));
        }
        stays
    }
}
