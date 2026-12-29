//! Taking out what a save leaves of the pages it removed.
//!
//! PDFium removes a page from the page list, but the page's form fields with their values, and
//! the content only they refer to, stay in the file, so text the user deleted would still be there.

use super::places::Places;
use super::tags::{Kept, keep_tags};
use super::{Copies, MAX_DEPTH, annots, failed, form_mut, is_annotation, is_field, page_ids, resolve, resources};
use lopdf::{Document, Object, ObjectId};
use std::collections::{HashMap, HashSet};

/// What the pages that a save takes out had.
#[derive(Default)]
pub(in crate::engine) struct Removed {
    pub annots: HashSet<ObjectId>,
    /// What their resources refer to, such as pictures and fonts.
    pub resources: HashSet<ObjectId>,
}

/// Takes the widgets of pages that are not in the page list out of the form, and the form's XFA
/// copy, which holds the values of every field, and everything else that is only about those pages:
/// their comments, tags, bookmarks, named places, and pictures. `in_place` tells which pages were
/// in the PDF from the start; the others came from other PDFs.
pub(super) fn without_removed_pages(doc: &mut Document, in_place: &[bool], removed: &Removed) -> Result<(), String> {
    let pages = page_ids(doc);
    let kept: HashSet<ObjectId> = pages.iter().copied().collect();
    // A widget is on a removed page when that page listed it, or when the page it names is not in
    // the list; the page it names is optional, and can be wrong. A widget in the annotations of a
    // kept page stays.
    for &page in &pages {
        annotations_as_objects(doc, page);
    }
    let shown = shown(doc, &kept);
    drop_widgets(doc, &|widget, page| {
        let on_removed = removed.annots.contains(&widget) || page.is_some_and(|page| !kept.contains(&page));
        on_removed && !shown.contains(&widget)
    });
    if let Ok(form) = form_mut(doc) {
        form.remove(b"XFA");
    }
    // Emptied, because kept comments, links and tags can still refer to them.
    for id in removed.annots.iter().filter(|id| !shown.contains(id)) {
        if doc.get_dictionary(*id).is_ok_and(is_annotation) {
            doc.objects.insert(*id, Object::Null);
        }
    }
    drop_articles(doc, &pages)?;
    let places = Places::read(doc, &kept)?;
    clean_links(doc, &pages, in_place, &places, &shown)?;
    places.keep_guides(doc)?;
    let kept = Kept {
        pages: &kept,
        annots: &shown,
        removed: &removed.annots,
    };
    keep_tags(doc, &kept)?;
    resources::drop_unused(doc, &pages, &removed.resources)
}

/// Takes out the article threads, which the kept pages' beads also lead to.
fn drop_articles(doc: &mut Document, pages: &[ObjectId]) -> Result<(), String> {
    for &page in pages {
        if let Ok(page) = doc.get_dictionary_mut(page) {
            page.remove(b"B");
        }
    }
    doc.catalog_mut().map_err(failed)?.remove(b"Threads");
    Ok(())
}

/// Takes out of the pages and their annotations what leads to a page or a comment that is gone,
/// and out of pages from other PDFs what refers to the lists of their own PDF. `shown` holds the
/// annotations of the pages.
fn clean_links(
    doc: &mut Document,
    pages: &[ObjectId],
    in_place: &[bool],
    places: &Places<'_>,
    shown: &HashSet<ObjectId>,
) -> Result<(), String> {
    let mut copies = Copies::default();
    let mut cleaned = HashSet::new();
    for (i, &page) in pages.iter().enumerate() {
        let own = in_place.get(i) != Some(&false);
        let list = doc.get_dictionary(page).ok().and_then(|p| p.get(b"Annots").ok());
        for id in annots(doc, list).into_iter().chain([page]) {
            // Pages may share one list.
            if cleaned.insert(id) {
                clean(doc, id, own, (places, &mut copies), shown)?;
            }
        }
    }
    let catalog = doc.catalog().map_err(failed)?;
    if let Some(clean) = places.without_dead(doc, catalog, true, &mut copies)? {
        *doc.catalog_mut().map_err(failed)? = clean;
    }
    Ok(())
}

/// The work of `clean_links` on one page or annotation.
fn clean(
    doc: &mut Document,
    id: ObjectId,
    own: bool,
    (places, copies): (&Places<'_>, &mut Copies),
    shown: &HashSet<ObjectId>,
) -> Result<(), String> {
    let Ok(dict) = doc.get_dictionary(id) else {
        return Ok(());
    };
    let mut gone: Vec<&[u8]> = Vec::new();
    let is_gone = |key| {
        let to: Option<&Object> = dict.get(key).ok();
        to.is_some_and(|to| to.as_reference().map_or(true, |id| !shown.contains(&id)))
    };
    if is_gone(b"IRT") {
        gone.extend([b"IRT".as_slice(), b"RT"]);
    }
    if is_gone(b"Popup") {
        gone.push(b"Popup");
    }
    if dict
        .get(b"Subtype")
        .and_then(Object::as_name)
        .is_ok_and(|s| s == b"Popup")
        && is_gone(b"Parent")
    {
        gone.push(b"Parent");
    }
    if !own {
        gone.extend([b"StructParent".as_slice(), b"StructParents"]);
    }
    gone.retain(|key| dict.has(key));
    let new = places.without_dead(doc, dict, own, copies)?;
    if new.is_none() && gone.is_empty() {
        return Ok(());
    }
    let mut new = new.unwrap_or_else(|| dict.clone());
    for key in gone {
        new.remove(key);
    }
    if let Ok(dict) = doc.get_dictionary_mut(id) {
        *dict = new;
    }
    Ok(())
}

/// Makes the annotations that are written in a page's list objects of their own, so that every
/// annotation is found by its number. Returns the object that holds the list, when it changed.
pub(super) fn annotations_as_objects(doc: &mut Document, page: ObjectId) -> Option<ObjectId> {
    let list = doc.get_dictionary(page).ok()?.get(b"Annots").ok()?;
    let Ok((id, Object::Array(list))) = doc.dereference(list) else {
        return None;
    };
    if !list.iter().any(|a| a.as_dict().is_ok()) {
        return None;
    }
    let mut new = Vec::with_capacity(list.len());
    for annotation in list.clone() {
        new.push(match annotation {
            Object::Dictionary(dict) => doc.add_object(dict).into(),
            other => other,
        });
    }
    if let Some(id) = id {
        doc.objects.insert(id, new.into());
    } else {
        doc.get_dictionary_mut(page).ok()?.set("Annots", new);
    }
    Some(id.unwrap_or(page))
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
