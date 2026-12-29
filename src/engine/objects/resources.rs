//! Pictures and fonts that only removed pages drew. Pages often share one list of resources, so a
//! kept page can still refer to everything a removed page drew, and a save would keep it. Each kept
//! page that shares with a removed one gets a list of its own, with what the kept pages use.

use super::{Copies, failed, resolve, size};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{HashMap, HashSet};

/// The parts of a list of resources, each a list of things by name.
const PARTS: [&[u8]; 7] = [
    b"XObject",
    b"Font",
    b"ExtGState",
    b"Pattern",
    b"Shading",
    b"ColorSpace",
    b"Properties",
];

/// The color spaces that a page uses without naming them.
const DEFAULTS: [&[u8]; 3] = [b"DefaultGray", b"DefaultRGB", b"DefaultCMYK"];

/// The most bytes of page content that are read in one save. A small crafted PDF could otherwise
/// unpack to more than there is memory for. Past it, the pages keep their lists as they are.
const MAX_READ: usize = 1 << 30;
/// The most bytes one piece of content may unpack to.
const MAX_CONTENT: usize = 256 << 20;

/// The objects that the resources of `pages` refer to.
pub(super) fn listed(doc: &Document, pages: &[ObjectId]) -> HashSet<ObjectId> {
    let mut seen = HashSet::new();
    let mut found = HashSet::new();
    for resources in pages.iter().filter_map(|&page| resources_of(doc, page)) {
        // Pages may share a list or a part of it, so each is read once.
        if resources.as_reference().is_ok_and(|id| !seen.insert(id)) {
            continue;
        }
        for part in parts(doc, resources) {
            if part.as_reference().is_ok_and(|id| !seen.insert(id)) {
                continue;
            }
            let part = resolve(doc, part).and_then(|p| p.as_dict().ok());
            for (_, thing) in part.into_iter().flat_map(Dictionary::iter) {
                references(thing, &mut |id| {
                    found.insert(id);
                });
            }
        }
    }
    found
}

fn resources_of(doc: &Document, page: ObjectId) -> Option<&Object> {
    doc.get_dictionary(page).ok()?.get(b"Resources").ok()
}

fn parts<'a>(doc: &'a Document, resources: &'a Object) -> impl Iterator<Item = &'a Object> {
    let dict = resolve(doc, resources).and_then(|r| r.as_dict().ok());
    PARTS.iter().filter_map(move |&part| dict?.get(part).ok())
}

/// Calls `found` with each object that `object` refers to straight away.
fn references(object: &Object, found: &mut dyn FnMut(ObjectId)) {
    match object {
        Object::Reference(id) => found(*id),
        Object::Array(list) => list.iter().for_each(|o| references(o, found)),
        Object::Dictionary(dict) => dict.iter().for_each(|(_, o)| references(o, found)),
        _ => {}
    }
}

/// The pages that share a list of resources: they refer to the same object, or it is the page's own.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Holder {
    Shared(ObjectId),
    Page(ObjectId),
}

/// Takes out of the kept pages' resources what `removed`, the resources of removed pages, also list
/// and no kept page of the same list uses. A page whose content cannot be read keeps its list.
pub(super) fn drop_unused(doc: &mut Document, pages: &[ObjectId], removed: &HashSet<ObjectId>) -> Result<(), String> {
    if removed.is_empty() {
        return Ok(());
    }
    let mut holders: HashMap<Holder, Vec<ObjectId>> = HashMap::new();
    for &page in pages {
        match resources_of(doc, page) {
            Some(Object::Reference(id)) => holders.entry(Holder::Shared(*id)).or_default().push(page),
            Some(_) => holders.entry(Holder::Page(page)).or_default().push(page),
            None => {}
        }
    }
    holders.retain(|_, pages| shares(doc, pages[0], removed));
    if holders.is_empty() {
        return Ok(());
    }
    let mut left = MAX_READ;
    let Some(anywhere) = names_without_resources(doc, &mut left) else {
        return Ok(());
    };
    let mut lists = Vec::new();
    let mut copies = Copies::default();
    for pages in holders.into_values() {
        let mut used = anywhere.clone();
        let mut read = pages.iter().map(|&page| read_names(doc, page, &mut left, &mut used));
        if read.all(|page| page.is_some()) {
            let list = shortened(doc, pages[0], (removed, &used), &mut copies)?;
            lists.push((pages, list));
        }
    }
    for (pages, list) in lists {
        // A new object: something else, such as a drawing with resources of its own, may refer to
        // the old list.
        let list = doc.add_object(list);
        for page in pages {
            if let Ok(page) = doc.get_dictionary_mut(page) {
                page.set("Resources", list);
            }
        }
    }
    Ok(())
}

/// Whether the resources of `page` list something that `removed` does.
fn shares(doc: &Document, page: ObjectId, removed: &HashSet<ObjectId>) -> bool {
    !listed(doc, &[page]).is_disjoint(removed)
}

/// The resources of `page` without the things of `removed` whose names are not in `used`.
fn shortened(
    doc: &Document,
    page: ObjectId,
    (removed, used): (&HashSet<ObjectId>, &HashSet<Vec<u8>>),
    copies: &mut Copies,
) -> Result<Dictionary, String> {
    let damaged = || failed("a page is damaged.");
    let list = resources_of(doc, page).ok_or_else(damaged)?;
    copies.count(doc, list)?;
    let list = resolve(doc, list).and_then(|r| r.as_dict().ok());
    let mut list = list.ok_or_else(damaged)?.clone();
    for part in PARTS {
        let Ok(things) = list.get(part) else { continue };
        let Some(things) = resolve(doc, things).and_then(|p| p.as_dict().ok()) else {
            continue;
        };
        let stays = |(name, thing): &(&Vec<u8>, &Object)| {
            let mut shared = false;
            references(thing, &mut |id| shared |= removed.contains(&id));
            let default = part == b"ColorSpace" && DEFAULTS.contains(&name.as_slice());
            !shared || used.contains(*name) || default
        };
        let things: Dictionary = things
            .iter()
            .filter(stays)
            .map(|(name, thing)| (name.clone(), thing.clone()))
            .collect();
        let things = Object::from(things);
        // Pages often share one long list, of which each keeps only what it uses.
        copies.add(size(&things))?;
        list.set(part, things);
    }
    Ok(list)
}

/// The names in the drawings of `doc` that have no resources of their own: they use the page's, so
/// every page may need what they name. `None` when one cannot be read.
fn names_without_resources(doc: &Document, left: &mut usize) -> Option<HashSet<Vec<u8>>> {
    let mut names = HashSet::new();
    let is = |dict: &Dictionary, key: &[u8], value: &[u8]| {
        dict.get(key).and_then(Object::as_name).is_ok_and(|name| name == value)
    };
    for object in doc.objects.values() {
        match object {
            Object::Stream(Stream { dict, .. })
                if !dict.has(b"Resources") && (is(dict, b"Subtype", b"Form") || dict.has(b"PatternType")) =>
            {
                read_stream(doc, object, left, &mut names)?;
            }
            // A font whose letters are drawings.
            Object::Dictionary(font) if is(font, b"Subtype", b"Type3") && !font.has(b"Resources") => {
                let letters = font
                    .get(b"CharProcs")
                    .ok()
                    .and_then(|c| resolve(doc, c)?.as_dict().ok());
                for (_, letter) in letters.into_iter().flat_map(Dictionary::iter) {
                    read_stream(doc, resolve(doc, letter)?, left, &mut names)?;
                }
            }
            _ => {}
        }
    }
    Some(names)
}

/// Adds the names in the content of `page` to `names`. `None` when it cannot be read.
fn read_names(doc: &Document, page: ObjectId, left: &mut usize, names: &mut HashSet<Vec<u8>>) -> Option<()> {
    let Ok(contents) = doc.get_dictionary(page).ok()?.get(b"Contents") else {
        return Some(());
    };
    match resolve(doc, contents)? {
        Object::Array(list) => list
            .iter()
            .try_for_each(|part| read_stream(doc, resolve(doc, part)?, left, names)),
        content => read_stream(doc, content, left, names),
    }
}

fn read_stream(doc: &Document, object: &Object, left: &mut usize, names: &mut HashSet<Vec<u8>>) -> Option<()> {
    let stream = object.as_stream().ok()?;
    // lopdf takes a stream whose way of packing is not written in place for one that is not packed.
    let packing = [b"Filter".as_slice(), b"DecodeParms"];
    let resolved = packing.into_iter().filter_map(|key| {
        let value = stream.dict.get(key).ok()?;
        let refers = |value: &Object| {
            let mut refers = false;
            references(value, &mut |_| refers = true);
            refers
        };
        refers(value).then(|| (key, in_place(doc, value).filter(|value| !refers(value))))
    });
    let resolved: Vec<(&[u8], Option<Object>)> = resolved.collect();
    let mut own = None;
    for (key, value) in resolved {
        own.get_or_insert_with(|| stream.clone()).dict.set(key, value?);
    }
    let stream = own.as_ref().unwrap_or(stream);
    if stream.dict.has(b"Filter") && stream.filters().is_err() {
        return None;
    }
    let content = stream.get_plain_content_with_limit(MAX_CONTENT.min(*left)).ok()?;
    *left -= content.len();
    names.extend(names_in(&content));
    Some(())
}

/// `value` with the objects it refers to written in it, two levels deep, as a list of filters or
/// of their settings is.
fn in_place(doc: &Document, value: &Object) -> Option<Object> {
    let value = resolve(doc, value)?;
    Some(match value {
        Object::Array(list) => {
            let list = list.iter().map(|item| resolve(doc, item).cloned());
            Object::Array(list.collect::<Option<_>>()?)
        }
        Object::Dictionary(dict) => {
            let entries = dict.iter().map(|(k, v)| Some((k.clone(), resolve(doc, v)?.clone())));
            Object::Dictionary(entries.collect::<Option<_>>()?)
        }
        other => other.clone(),
    })
}

/// Every name written in `content`, whatever it is for. Bytes of a picture in the content can look
/// like a name; that only keeps more.
fn names_in(content: &[u8]) -> impl Iterator<Item = Vec<u8>> {
    let starts = (0..content.len()).filter(|&i| content[i] == b'/');
    starts.map(|i| {
        let end = |b: &u8| b.is_ascii_whitespace() || *b == 0 || b"()<>[]{}/%".contains(b);
        let name = content[i + 1..].split(end).next().unwrap_or_default();
        unescaped(name)
    })
}

/// A name with `#20` and the like turned into the bytes they stand for.
pub(super) fn unescaped(name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(name.len());
    let mut rest = name;
    while let [first, after @ ..] = rest {
        let code = after.get(..2).filter(|_| *first == b'#');
        let code = code.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        out.push(code.unwrap_or(*first));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_names_in_a_page_content() {
        let cases: &[(&[u8], &[&[u8]])] = &[
            (b"q /Im1 Do Q", &[b"Im1"]),
            (b"BT /F#31 12 Tf (/no)Tj ET", &[b"F1", b"no"]),
            (b"/A/B[/C]<</D 1>>", &[b"A", b"B", b"C", b"D"]),
            (b"/A#2", &[b"A#2"]),
            (b"no names", &[]),
        ];
        for (content, expected) in cases {
            assert_eq!(names_in(content).collect::<Vec<_>>(), *expected);
        }
    }
}
