//! The tags of a tagged PDF, which screen readers use, after a save without some pages: the tags
//! of the kept pages stay, and the others go, with the text they hold.

use super::places::{flatten, name_tree};
use super::{Copies, MAX_DEPTH, failed, resolve};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{HashMap, HashSet};

/// What a tag can say in words of its own: another text for its content, the full form of a short
/// one, a title, and attributes such as the summary of a table.
const WORDS: [&[u8]; 5] = [b"Alt", b"ActualText", b"E", b"T", b"A"];

/// The pages and annotations that a save keeps, and the annotations it takes out.
pub(super) struct Kept<'a> {
    pub pages: &'a HashSet<ObjectId>,
    pub annots: &'a HashSet<ObjectId>,
    pub removed: &'a HashSet<ObjectId>,
}

/// Takes the tags of removed pages out of `doc`, and all tags when none is left.
pub(super) fn keep_tags(doc: &mut Document, kept: &Kept<'_>) -> Result<(), String> {
    let root = doc.catalog().map_err(failed)?.get(b"StructTreeRoot");
    let root = root.and_then(Object::as_reference).ok();
    let Some((root, dict)) = root.and_then(|id| Some((id, doc.get_dictionary(id).ok()?.clone()))) else {
        return drop_tags(doc);
    };
    let mut cut = Cut {
        doc,
        kept,
        seen: HashSet::from([root]),
        tags: HashMap::new(),
        copies: Copies::default(),
        too_many: None,
    };
    let (kids, _) = cut.kids(&dict, None, MAX_DEPTH);
    if let Some(error) = cut.too_many {
        return Err(error);
    }
    let tags = cut.tags;
    if kids.is_empty() {
        return drop_tags(doc);
    }
    let mut dict = dict;
    dict.set("K", kids);
    let ids = dict.get(b"IDTree").map_or(Ok(Vec::new()), |ids| flatten(doc, ids))?;
    dict.remove(b"IDTree");
    let stays = |tag: &Object| {
        tag.as_reference()
            .is_ok_and(|id| matches!(tags.get(&id), Some(Some(_))))
    };
    if let Some(ids) = name_tree(ids.into_iter().filter(|(_, tag)| stays(tag)).collect()) {
        dict.set("IDTree", ids);
    }
    if let Some(parents) = dict.get(b"ParentTree").ok().cloned() {
        let parents = match parents {
            Object::Reference(id) => id,
            written_in_place => doc.add_object(written_in_place),
        };
        dict.set("ParentTree", parents);
        keep_parents(doc, parents, &stays)?;
    }
    doc.objects.insert(root, dict.into());
    // A tag that goes is emptied, because a kept tag or a named place can still refer to it.
    for (id, tag) in tags {
        doc.objects.insert(id, tag.map_or(Object::Null, Object::from));
    }
    Ok(())
}

fn drop_tags(doc: &mut Document) -> Result<(), String> {
    let catalog = doc.catalog_mut().map_err(failed)?;
    catalog.remove(b"StructTreeRoot");
    catalog.remove(b"MarkInfo");
    Ok(())
}

/// The work of `keep_tags`: the new tags are gathered, then set.
struct Cut<'a> {
    doc: &'a Document,
    kept: &'a Kept<'a>,
    /// Tags already looked at; a damaged tree can list a tag twice or loop.
    seen: HashSet<ObjectId>,
    /// The tags as they will be; `None` for one that goes.
    tags: HashMap<ObjectId, Option<Dictionary>>,
    /// The lists of content copied so far, and why no more may be.
    copies: Copies,
    too_many: Option<String>,
}

impl Cut<'_> {
    /// What stays of the content of the tag `tag`, which is on page `page`, and whether anything
    /// under it goes.
    fn kids(&mut self, tag: &Dictionary, page: Option<ObjectId>, depth: usize) -> (Vec<Object>, bool) {
        let doc = self.doc;
        if let Ok(kids) = tag.get(b"K")
            && let Err(error) = self.copies.count(doc, kids)
        {
            self.too_many = Some(error);
        }
        if self.too_many.is_some() {
            return (Vec::new(), true);
        }
        let kids = tag.get(b"K").ok().and_then(|k| Some((k, resolve(doc, k)?)));
        let kids: Vec<&Object> = match kids {
            Some((_, Object::Array(list))) => list.iter().collect(),
            Some((kid, _)) => vec![kid],
            None => Vec::new(),
        };
        let mut lost = false;
        let kept = kids.into_iter().filter(|kid| {
            let (stays, loses) = self.kid(kid, page, depth);
            lost |= loses;
            stays
        });
        (kept.cloned().collect(), lost)
    }

    /// Whether a piece of a tag's content stays, and whether it or anything under it goes.
    fn kid(&mut self, kid: &Object, page: Option<ObjectId>, depth: usize) -> (bool, bool) {
        let stays = match resolve(self.doc, kid) {
            // A piece of the page's own content.
            Some(Object::Integer(_)) => self.is_kept(page),
            Some(Object::Dictionary(dict)) if dict.has(b"MCID") => self.is_kept(page_of(dict).or(page)),
            // An annotation, or a picture.
            Some(Object::Dictionary(dict)) if dict.has(b"Obj") => {
                self.is_kept(page_of(dict).or(page)) && !self.is_removed(dict)
            }
            Some(Object::Dictionary(dict)) => {
                let id = kid.as_reference().ok();
                return id.map_or((false, true), |id| self.tag(id, dict, page, depth));
            }
            _ => false,
        };
        (stays, !stays)
    }

    fn is_kept(&self, page: Option<ObjectId>) -> bool {
        page.is_some_and(|page| self.kept.pages.contains(&page))
    }

    /// Whether a reference to an annotation is to one of a removed page.
    fn is_removed(&self, reference: &Dictionary) -> bool {
        let annot = reference.get(b"Obj").and_then(Object::as_reference);
        annot.is_ok_and(|a| self.kept.removed.contains(&a) && !self.kept.annots.contains(&a))
    }

    fn tag(&mut self, id: ObjectId, tag: &Dictionary, page: Option<ObjectId>, depth: usize) -> (bool, bool) {
        if !self.seen.insert(id) {
            return (false, true);
        }
        let own = page_of(tag);
        let page = own.or(page);
        let (kids, mut lost) = match depth {
            0 => (Vec::new(), true),
            _ => self.kids(tag, page, depth - 1),
        };
        // A tag without content, such as a picture's that has only a text, goes with its page.
        let stays = !kids.is_empty() || (!tag.has(b"K") && self.is_kept(page));
        lost |= !stays || (own.is_some() && !self.is_kept(own));
        let new = stays.then(|| self.shortened(tag, kids, lost));
        self.tags.insert(id, new);
        (stays, lost)
    }

    /// The tag with the content `kids`. When it lost some, its own words may be about that.
    fn shortened(&self, tag: &Dictionary, kids: Vec<Object>, lost: bool) -> Dictionary {
        let mut tag = tag.clone();
        if !kids.is_empty() {
            tag.set("K", kids);
        }
        if !self.is_kept(page_of(&tag)) {
            tag.remove(b"Pg");
        }
        if lost {
            for key in WORDS {
                tag.remove(key);
            }
        }
        tag
    }
}

/// The page a tag, or a piece of its content, says it is on.
fn page_of(dict: &Dictionary) -> Option<ObjectId> {
    dict.get(b"Pg").and_then(Object::as_reference).ok()
}

/// Takes the tags that go out of the tree `parents`, which leads from a page's content back to its
/// tags. The place of each tag in a list is its number on the page, so a tag that goes leaves a gap.
fn keep_parents(doc: &mut Document, parents: ObjectId, stays: &dyn Fn(&Object) -> bool) -> Result<(), String> {
    let mut copies = Copies::default();
    let mut seen = HashSet::new();
    let mut waiting = vec![Object::Reference(parents)];
    while let Some(node) = waiting.pop() {
        let Ok(id) = node.as_reference() else { continue };
        if !seen.insert(id) {
            continue;
        }
        let Ok(node) = doc.get_dictionary(id) else { continue };
        for key in [b"Kids".as_slice(), b"Nums"] {
            node.get(key).map_or(Ok(()), |list| copies.count(doc, list))?;
        }
        let list = |key: &[u8]| {
            node.get(key)
                .ok()
                .and_then(|l| resolve(doc, l)?.as_array().ok().cloned())
        };
        waiting.extend(list(b"Kids").into_iter().flatten());
        let Some(mut numbers) = list(b"Nums") else { continue };
        for value in numbers.iter_mut().skip(1).step_by(2) {
            let place = value.as_reference().ok().filter(|_| !stays(value));
            match (place, &mut *value) {
                (Some(list), _) if doc.get_object(list).is_ok_and(|l| l.as_array().is_ok()) => {
                    if seen.insert(list)
                        && let Ok(list) = doc.get_object_mut(list).and_then(Object::as_array_mut)
                    {
                        leave_gaps(list, stays);
                    }
                }
                (_, Object::Array(list)) => leave_gaps(list, stays),
                (Some(_), value) => *value = Object::Null,
                (None, _) => {}
            }
        }
        if let Ok(node) = doc.get_dictionary_mut(id) {
            node.set("Nums", numbers);
        }
    }
    Ok(())
}

fn leave_gaps(list: &mut [Object], stays: &dyn Fn(&Object) -> bool) {
    for tag in list.iter_mut().filter(|tag| !stays(tag)) {
        *tag = Object::Null;
    }
}
