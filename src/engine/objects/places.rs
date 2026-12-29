//! What leads to pages: bookmarks, named places, and links. After a save without some pages, the
//! ones that lead to a kept page stay and work, and the others go, because they can hold the
//! removed pages' words.

use super::{Copies, MAX_DEPTH, failed, resolve};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// The pages of a PDF, and where its named places lead.
pub(super) struct Places<'a> {
    pages: &'a HashSet<ObjectId>,
    named: HashMap<Vec<u8>, bool>,
    /// What `has_dead` and `any_dead` found for objects that many links can share, by object and
    /// `own`.
    known: RefCell<HashMap<(ObjectId, bool), bool>>,
    known_lists: RefCell<HashMap<(ObjectId, bool), bool>>,
}

impl<'a> Places<'a> {
    /// Reads the named places of `doc`, whose pages are `pages`.
    pub(super) fn read(doc: &Document, pages: &'a HashSet<ObjectId>) -> Result<Self, String> {
        let mut places = Self {
            pages,
            named: HashMap::new(),
            known: RefCell::default(),
            known_lists: RefCell::default(),
        };
        let old = old_names(doc).into_iter().flat_map(Dictionary::iter);
        let old = old.map(|(name, place)| (name.clone(), place.clone()));
        let tree = tree_root(doc).map_or(Ok(Vec::new()), |root| flatten(doc, root))?;
        for (name, place) in old.chain(tree) {
            let kept = places.leads(doc, &place, true) == Some(true);
            *places.named.entry(name).or_default() |= kept;
        }
        Ok(places)
    }

    /// Whether the destination `to` leads to one of the pages; `None` when it is a name that the
    /// PDF does not have. On a page that came from another PDF (`own` is false), a name means a
    /// place of that PDF, so it leads nowhere here.
    fn leads(&self, doc: &Document, to: &Object, own: bool) -> Option<bool> {
        let to = resolve(doc, to)?;
        let to = match to.as_dict() {
            Ok(dict) => resolve(doc, dict.get(b"D").ok()?)?,
            Err(_) => to,
        };
        match to {
            Object::Array(place) => {
                let page = place.first().and_then(|p| p.as_reference().ok());
                Some(page.is_some_and(|p| self.pages.contains(&p)))
            }
            Object::Name(name) | Object::String(name, _) if own => self.named.get(name).copied(),
            _ => Some(false),
        }
    }

    /// Whether an action leads to a removed page or into an article, whose list is taken out.
    fn is_dead(&self, doc: &Document, action: &Dictionary, own: bool) -> bool {
        match action.get(b"S").and_then(Object::as_name) {
            Ok(b"Thread") => true,
            Ok(b"GoTo") => action.get(b"D").is_ok_and(|to| self.leads(doc, to, own) == Some(false)),
            _ => false,
        }
    }

    /// Whether an action, or one that follows it, is dead.
    fn has_dead(&self, doc: &Document, action: &Object, own: bool) -> bool {
        once(&self.known, (action, own), || self.find_dead(doc, action, own))
    }

    /// Whether one of the actions in `list`, the actions of a link or a page by event, is dead.
    fn any_dead(&self, doc: &Document, list: &Object, own: bool) -> bool {
        once(&self.known_lists, (list, own), || {
            let events = resolve(doc, list).and_then(|l| l.as_dict().ok());
            events.is_some_and(|l| l.iter().any(|(_, action)| self.has_dead(doc, action, own)))
        })
    }

    /// The work of `has_dead`.
    fn find_dead(&self, doc: &Document, action: &Object, own: bool) -> bool {
        let mut seen = HashSet::new();
        let mut waiting = vec![action];
        while let Some(action) = waiting.pop() {
            if action.as_reference().is_ok_and(|id| !seen.insert(id)) {
                continue;
            }
            match resolve(doc, action) {
                Some(Object::Array(list)) => waiting.extend(list),
                Some(Object::Dictionary(dict)) => {
                    if self.is_dead(doc, dict, own) {
                        return true;
                    }
                    waiting.extend(dict.get(b"Next").ok());
                }
                _ => {}
            }
        }
        false
    }

    /// `dict`, an annotation, a page, a bookmark or the catalog, without the destinations and
    /// actions that are dead; `None` when it has none. Actions that others share are copied, which
    /// `copies` counts.
    pub(super) fn without_dead(
        &self,
        doc: &Document,
        dict: &Dictionary,
        own: bool,
        copies: &mut Copies,
    ) -> Result<Option<Dictionary>, String> {
        let mut out = None;
        for key in [b"Dest".as_slice(), b"OpenAction", b"A"] {
            let Ok(value) = dict.get(key) else { continue };
            let action = resolve(doc, value)
                .and_then(|v| v.as_dict().ok())
                .filter(|a| a.has(b"S"));
            let dead = match action {
                Some(action) => self.is_dead(doc, action, own),
                None => self.leads(doc, value, own) == Some(false),
            };
            if dead {
                out.get_or_insert_with(|| dict.clone()).remove(key);
            } else if let Some(action) = action.filter(|_| self.has_dead(doc, value, own)) {
                // Only an action that follows is dead: the first one stays, alone.
                copies.count(doc, value)?;
                let mut first = action.clone();
                first.remove(b"Next");
                out.get_or_insert_with(|| dict.clone()).set(key, first);
            }
        }
        if let Some(list) = dict.get(b"AA").ok().filter(|aa| self.any_dead(doc, aa, own)) {
            copies.count(doc, list)?;
            let events = resolve(doc, list).and_then(|l| l.as_dict().ok());
            let live = events.into_iter().flat_map(Dictionary::iter);
            let live = live.filter(|(_, action)| !self.has_dead(doc, action, own));
            let live: Dictionary = live.map(|(event, action)| (event.clone(), action.clone())).collect();
            out.get_or_insert_with(|| dict.clone()).set("AA", live);
        }
        Ok(out)
    }

    /// Takes out the named places and the bookmarks that do not lead to one of the pages.
    pub(super) fn keep_guides(&self, doc: &mut Document) -> Result<(), String> {
        self.keep_named(doc)?;
        self.keep_bookmarks(doc)
    }

    fn keep_named(&self, doc: &mut Document) -> Result<(), String> {
        let stays = |place: &Object| self.leads(doc, place, true) == Some(true);
        let old: Option<Dictionary> = old_names(doc).map(|names| {
            let kept = names.iter().filter(|(_, place)| stays(place));
            kept.map(|(name, place)| (name.clone(), place.clone())).collect()
        });
        let mut tree = tree_root(doc).map_or(Ok(Vec::new()), |root| flatten(doc, root))?;
        tree.retain(|(_, place)| stays(place));
        let catalog = doc.catalog_mut().map_err(failed)?;
        set_or_remove(catalog, b"Dests", old.filter(|names| !names.is_empty()));
        let names = match catalog.get(b"Names").cloned() {
            Ok(Object::Reference(id)) => doc.get_dictionary_mut(id).ok(),
            Ok(_) => catalog.get_mut(b"Names").and_then(Object::as_dict_mut).ok(),
            Err(_) => None,
        };
        if let Some(names) = names {
            set_or_remove(names, b"Dests", name_tree(tree));
        }
        Ok(())
    }

    /// Keeps the bookmarks that lead to one of the pages or out of the PDF, and the ones above them.
    fn keep_bookmarks(&self, doc: &mut Document) -> Result<(), String> {
        let root = doc.catalog().map_err(failed)?.get(b"Outlines");
        let root = root.and_then(Object::as_reference).ok();
        let kept = root.and_then(|id| doc.get_dictionary(id).ok()).map(|root| {
            let mut seen = HashSet::new();
            self.bookmarks(doc, root, &mut seen, MAX_DEPTH)
        });
        match (root, kept) {
            (Some(root), Some(kept)) if !kept.is_empty() => {
                let shown = self.link_bookmarks(doc, root, &kept, &mut Copies::default())?;
                if let Ok(root) = doc.get_dictionary_mut(root) {
                    root.set("Count", shown);
                }
            }
            _ => {
                doc.catalog_mut().map_err(failed)?.remove(b"Outlines");
            }
        }
        Ok(())
    }

    /// The bookmarks to keep of the ones straight under `above`.
    fn bookmarks(
        &self,
        doc: &Document,
        above: &Dictionary,
        seen: &mut HashSet<ObjectId>,
        depth: usize,
    ) -> Vec<Bookmark> {
        let mut kept = Vec::new();
        let mut next = above.get(b"First").and_then(Object::as_reference).ok();
        while let Some(id) = next.filter(|&id| seen.insert(id)) {
            let Ok(item) = doc.get_dictionary(id) else { break };
            let under = match depth {
                0 => Vec::new(),
                _ => self.bookmarks(doc, item, seen, depth - 1),
            };
            let leads = destination(doc, item).is_some_and(|to| self.leads(doc, to, true) == Some(true));
            let leads = leads || leads_out(doc, item);
            if leads || !under.is_empty() {
                let open = item.get(b"Count").and_then(Object::as_i64).is_ok_and(|n| n > 0);
                kept.push(Bookmark { id, leads, open, under });
            }
            next = item.get(b"Next").and_then(Object::as_reference).ok();
        }
        kept
    }

    /// Links the bookmarks `list` to each other and to `above`, the one above them. Returns how
    /// many show under `above` when it is open.
    fn link_bookmarks(
        &self,
        doc: &mut Document,
        above: ObjectId,
        list: &[Bookmark],
        copies: &mut Copies,
    ) -> Result<i64, String> {
        let mut shown = 0;
        for (i, bookmark) in list.iter().enumerate() {
            let under = self.link_bookmarks(doc, bookmark.id, &bookmark.under, copies)?;
            shown += 1 + if bookmark.open { under } else { 0 };
            let Ok(item) = doc.get_dictionary(bookmark.id) else {
                continue;
            };
            let clean = self.without_dead(doc, item, true, copies)?;
            let mut item = clean.unwrap_or_else(|| item.clone());
            // The tag it belongs to may be a removed page's.
            item.remove(b"SE");
            if !bookmark.leads {
                item.remove(b"Dest");
                item.remove(b"A");
            }
            item.set("Parent", above);
            let beside = |i: Option<usize>| i.and_then(|i| list.get(i)).map(|b| b.id);
            set_or_remove(&mut item, b"Prev", beside(i.checked_sub(1)));
            set_or_remove(&mut item, b"Next", beside(Some(i + 1)));
            let count = if bookmark.open { under } else { -under };
            set_or_remove(&mut item, b"Count", (under > 0).then_some(count));
            if under == 0 {
                item.remove(b"First");
                item.remove(b"Last");
            }
            doc.objects.insert(bookmark.id, item.into());
        }
        if let (Ok(above), Some(first), Some(last)) = (doc.get_dictionary_mut(above), list.first(), list.last()) {
            above.set("First", first.id);
            above.set("Last", last.id);
        }
        Ok(shown)
    }
}

/// The answer of `find` about `object`, kept in `known` when it is an object of its own.
fn once(
    known: &RefCell<HashMap<(ObjectId, bool), bool>>,
    (object, own): (&Object, bool),
    find: impl FnOnce() -> bool,
) -> bool {
    let Ok(id) = object.as_reference() else { return find() };
    let before = known.borrow().get(&(id, own)).copied();
    before.unwrap_or_else(|| {
        let found = find();
        known.borrow_mut().insert((id, own), found);
        found
    })
}

/// A bookmark to keep.
struct Bookmark {
    id: ObjectId,
    /// It leads somewhere itself; or else it stays only for the ones under it.
    leads: bool,
    /// The ones under it show.
    open: bool,
    under: Vec<Bookmark>,
}

/// Whether a bookmark leads to a site or to another file.
fn leads_out(doc: &Document, item: &Dictionary) -> bool {
    let action = item.get(b"A").ok().and_then(|a| resolve(doc, a)?.as_dict().ok());
    let kind = action.and_then(|a| a.get(b"S").and_then(Object::as_name).ok());
    !item.has(b"Dest") && matches!(kind, Some(b"URI" | b"GoToR" | b"Launch"))
}

/// Where a bookmark leads in the PDF.
fn destination<'a>(doc: &'a Document, item: &'a Dictionary) -> Option<&'a Object> {
    if let Ok(to) = item.get(b"Dest") {
        return Some(to);
    }
    let action = resolve(doc, item.get(b"A").ok()?)?.as_dict().ok()?;
    let goes = action.get(b"S").and_then(Object::as_name).is_ok_and(|s| s == b"GoTo");
    action.get(b"D").ok().filter(|_| goes)
}

fn set_or_remove(dict: &mut Dictionary, key: &[u8], value: Option<impl Into<Object>>) {
    match value {
        Some(value) => dict.set(key, value.into()),
        None => {
            dict.remove(key);
        }
    }
}

/// The named places of an old PDF, a dictionary in the catalog.
fn old_names(doc: &Document) -> Option<&Dictionary> {
    resolve(doc, doc.catalog().ok()?.get(b"Dests").ok()?)?.as_dict().ok()
}

/// The top of the tree of named places.
fn tree_root(doc: &Document) -> Option<&Object> {
    let names = resolve(doc, doc.catalog().ok()?.get(b"Names").ok()?)?;
    names.as_dict().ok()?.get(b"Dests").ok()
}

/// The names in a tree of names, with their values.
pub(super) fn flatten(doc: &Document, root: &Object) -> Result<Vec<(Vec<u8>, Object)>, String> {
    let mut copies = Copies::default();
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut waiting = vec![root];
    while let Some(node) = waiting.pop() {
        // A damaged tree can loop.
        if node.as_reference().is_ok_and(|id| !seen.insert(id)) {
            continue;
        }
        let Some(node) = resolve(doc, node).and_then(|n| n.as_dict().ok()) else {
            continue;
        };
        let list = |key| node.get(key).ok().and_then(|l| resolve(doc, l)?.as_array().ok());
        for key in [b"Kids".as_slice(), b"Names"] {
            node.get(key).map_or(Ok(()), |list| copies.count(doc, list))?;
        }
        waiting.extend(list(b"Kids").into_iter().flatten());
        for pair in list(b"Names").into_iter().flat_map(|names| names.chunks_exact(2)) {
            copies.count(doc, &pair[0])?;
            if let Some(Ok(name)) = resolve(doc, &pair[0]).map(Object::as_str) {
                found.push((name.to_vec(), pair[1].clone()));
            }
        }
    }
    Ok(found)
}

/// A tree of the names in `list`, in one level; `None` when there are none.
pub(super) fn name_tree(mut list: Vec<(Vec<u8>, Object)>) -> Option<Dictionary> {
    // Viewers look a name up by halves, so the names are in order.
    list.sort_by(|a, b| a.0.cmp(&b.0));
    list.dedup_by(|a, b| a.0 == b.0);
    let names: Vec<Object> = list
        .into_iter()
        .flat_map(|(name, value)| [Object::string_literal(name), value])
        .collect();
    (!names.is_empty()).then(|| lopdf::dictionary! { "Names" => names })
}
