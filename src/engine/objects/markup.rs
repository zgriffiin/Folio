//! Adding, changing and deleting the annotations that hold highlights, notes and ink.

use super::tidy::annotations_as_objects;
use super::{annots, failed, page_at, pages_of, resolve, save};
use eframe::egui::Rect;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use std::collections::{HashMap, HashSet};
use windows_sys::Win32::System::SystemInformation::GetSystemTime;

/// An annotation to add, in the space of its page.
pub(in crate::engine) struct NewAnnotation {
    /// The zero-based page.
    pub page: u32,
    pub rect: Rect,
    /// What is special to its kind.
    pub entries: Dictionary,
    /// Its look: the drawing, and what the drawing uses.
    pub resources: Dictionary,
    pub content: String,
    /// The comment.
    pub text: String,
}

/// A change to the annotations of a PDF. `annot` is a position in the page's list of them.
pub(in crate::engine) enum MarkupEdit {
    Add(Vec<NewAnnotation>),
    SetText { page: u32, annot: u32, text: String },
    Delete { page: u32, annot: u32 },
}

const GONE: &str = "It is no longer on the page.";

/// The highest number of an object that PDFium reads.
const HIGHEST: u32 = 4_194_303;

/// Makes the change in a PDF of `count` pages, and writes the whole PDF again.
pub(in crate::engine) fn change_markups(bytes: &[u8], change: MarkupEdit, count: usize) -> Result<Vec<u8>, String> {
    let mut doc = Document::load_mem(bytes).map_err(failed)?;
    let pages = pages_of(&doc, count)?;
    drop_missing(&mut doc);
    edit(&mut doc, &pages, change)?;
    if doc.max_id > HIGHEST {
        return Err(failed("its objects have numbers that are too high."));
    }
    save(&mut doc)
}

/// Takes out the references to objects that are not there, so that none comes to mean a new object
/// that gets the number. An entry goes as a whole: PDFium skips one whose object is missing, but takes
/// a null for a value, such as an opacity of 0. In a list, a null keeps the places of the others.
fn drop_missing(doc: &mut Document) {
    let there: HashSet<ObjectId> = doc.objects.keys().copied().collect();
    let is_missing = |object: &Object| object.as_reference().is_ok_and(|id| !there.contains(&id));
    doc.traverse_objects(|object| {
        let entries = match object {
            Object::Dictionary(entries) => entries,
            Object::Stream(stream) => &mut stream.dict,
            other if is_missing(other) => {
                *other = Object::Null;
                return;
            }
            _ => return,
        };
        let missing = entries.iter().filter(|(_, value)| is_missing(value));
        let missing: Vec<Vec<u8>> = missing.map(|(key, _)| key.clone()).collect();
        for key in missing {
            entries.remove(&key);
        }
    });
}

/// Makes the change in a PDF that has `pages`. Returns the objects changed, new ones left out.
pub(super) fn edit(doc: &mut Document, pages: &[ObjectId], change: MarkupEdit) -> Result<Vec<ObjectId>, String> {
    match change {
        MarkupEdit::Add(list) => {
            let mut changed = Vec::new();
            for new in list {
                let page = page_at(pages, new.page)?;
                add(doc, page, new)?;
                changed.push(page);
            }
            Ok(changed)
        }
        MarkupEdit::SetText { page, annot, text } => {
            set_text(doc, (pages, page_at(pages, page)?), annot as usize, &text)
        }
        MarkupEdit::Delete { page, annot } => delete(doc, (pages, page_at(pages, page)?), annot as usize),
    }
}

/// The page's own copy of its list of annotations. Pages may share one list.
fn list(doc: &Document, page: ObjectId) -> Vec<Object> {
    let list = doc.get_dictionary(page).ok().and_then(|p| p.get(b"Annots").ok());
    let list = list.and_then(|l| resolve(doc, l)).and_then(|l| l.as_array().ok());
    list.cloned().unwrap_or_default()
}

fn set_list(doc: &mut Document, page: ObjectId, list: Vec<Object>) -> Result<(), String> {
    let page = doc.get_dictionary_mut(page).map_err(failed)?;
    if list.is_empty() {
        page.remove(b"Annots");
    } else {
        page.set("Annots", list);
    }
    Ok(())
}

/// Adds an annotation at the end of its page's list, so the others keep their positions.
fn add(doc: &mut Document, page: ObjectId, new: NewAnnotation) -> Result<(), String> {
    let r = new.rect;
    let rect: Vec<Object> = [r.min.x, r.min.y, r.max.x, r.max.y]
        .map(|v| Object::Real(f64::from(v)))
        .to_vec();
    // The look is drawn in the space of the page, so its box is the annotation's rectangle.
    let look = dictionary! {
        "Type" => "XObject", "Subtype" => "Form", "BBox" => rect.clone(), "Resources" => new.resources,
    };
    let look = doc.add_object(Stream::new(look, new.content.into_bytes()));
    let mut annotation = new.entries;
    annotation.set("Type", "Annot");
    annotation.set("Rect", rect);
    // Print it too.
    annotation.set("F", 4);
    annotation.set("AP", dictionary! { "N" => look });
    annotation.set("CreationDate", now());
    comment(&mut annotation, &new.text);
    let id = doc.add_object(annotation);
    let mut list = list(doc, page);
    list.push(id.into());
    set_list(doc, page, list)
}

/// Puts the comment `text` in an annotation, and the time of the change.
fn comment(annotation: &mut Dictionary, text: &str) {
    // The same comment with formatting, which programs would show instead.
    annotation.remove(b"RC");
    if text.is_empty() {
        annotation.remove(b"Contents");
    } else {
        annotation.set("Contents", lopdf::text_string(text));
    }
    annotation.set("M", now());
}

/// The annotations on the pages other than `page`. Pages of an unusual PDF can share annotations,
/// and a change is for one page.
fn elsewhere(doc: &Document, pages: &[ObjectId], page: ObjectId) -> HashSet<ObjectId> {
    let others = pages.iter().filter(|&&other| other != page);
    let lists = others.filter_map(|&other| doc.get_dictionary(other).ok()?.get(b"Annots").ok());
    // Pages may share one list, so each is read once.
    let mut seen = HashSet::new();
    let lists = lists.filter(|list| list.as_reference().map_or(true, |id| seen.insert(id)));
    lists.flat_map(|list| annots(doc, Some(list))).collect()
}

fn set_text(
    doc: &mut Document,
    (pages, page): (&[ObjectId], ObjectId),
    annot: usize,
    text: &str,
) -> Result<Vec<ObjectId>, String> {
    // An annotation or a reply can be written in the list itself.
    let mut changed = Vec::from_iter(annotations_as_objects(doc, page));
    let mut list = list(doc, page);
    let id = list.get(annot).and_then(|a| a.as_reference().ok()).ok_or(GONE)?;
    let shared = elsewhere(doc, pages, page).contains(&id);
    let id = if shared { own_thread(doc, id, &mut list) } else { id };
    comment(doc.get_dictionary_mut(id).map_err(failed)?, text);
    changed.push(id);
    if shared {
        set_list(doc, page, list)?;
        changed.push(page);
    }
    Ok(changed)
}

/// Gives a page, whose annotations are `list`, its own copy of annotation `id` and of what belongs
/// to it. Returns the copy.
fn own_thread(doc: &mut Document, id: ObjectId, list: &mut [Object]) -> ObjectId {
    let thread = thread(doc, id, list);
    let own: HashMap<ObjectId, ObjectId> = thread.into_iter().map(|old| (old, doc.new_object_id())).collect();
    let follow = |object: &mut Object| {
        if let Some(&new) = object.as_reference().ok().and_then(|old| own.get(&old)) {
            *object = new.into();
        }
    };
    for (&old, &new) in &own {
        let Ok(mut copy) = doc.get_dictionary(old).cloned() else {
            continue;
        };
        for key in [b"IRT".as_slice(), b"Popup", b"Parent"] {
            if let Ok(target) = copy.get_mut(key) {
                follow(target);
            }
        }
        doc.objects.insert(new, copy.into());
    }
    list.iter_mut().for_each(follow);
    own[&id]
}

/// Annotation `id`, and what belongs to it among the annotations `list` of its page: its window
/// (`Popup`) and the replies to it.
fn thread(doc: &Document, id: ObjectId, list: &[Object]) -> HashSet<ObjectId> {
    let mut thread = HashSet::from([id]);
    // A reply can have replies of its own.
    loop {
        let windows = windows(doc, &thread);
        let on_page = list.iter().filter_map(|a| a.as_reference().ok());
        let more: Vec<ObjectId> = on_page
            .filter(|id| !thread.contains(id) && (windows.contains(id) || belongs(doc, *id, &thread)))
            .collect();
        if more.is_empty() {
            return thread;
        }
        thread.extend(more);
    }
}

/// Deletes an annotation, its window and the replies to it.
fn delete(doc: &mut Document, (pages, page): (&[ObjectId], ObjectId), annot: usize) -> Result<Vec<ObjectId>, String> {
    let own = annotations_as_objects(doc, page);
    let mut list = list(doc, page);
    if annot >= list.len() {
        return Err(GONE.into());
    }
    let id = list.remove(annot).as_reference();
    let gone = id.map(|id| thread(doc, id, &list)).unwrap_or_default();
    list.retain(|a| a.as_reference().map_or(true, |id| !gone.contains(&id)));
    // The tags of the PDF can still name a deleted annotation, which would keep it in the file.
    let elsewhere = elsewhere(doc, pages, page);
    let mut changed: Vec<ObjectId> = gone.difference(&elsewhere).copied().collect();
    for &id in &changed {
        doc.objects.insert(id, Object::Null);
    }
    set_list(doc, page, list)?;
    changed.push(page);
    changed.extend(own);
    Ok(changed)
}

/// The windows that the annotations `gone` name. A window names its annotation too, but not
/// always the right one after a save by another program.
fn windows(doc: &Document, gone: &HashSet<ObjectId>) -> HashSet<ObjectId> {
    let dicts = gone.iter().filter_map(|id| doc.get_dictionary(*id).ok());
    let windows = dicts.filter_map(|dict| dict.get(b"Popup").and_then(Object::as_reference).ok());
    windows.filter(|id| kind_is(doc, *id, b"Popup")).collect()
}

fn kind_is(doc: &Document, id: ObjectId, kind: &[u8]) -> bool {
    let dict = doc.get_dictionary(id);
    dict.is_ok_and(|d| {
        d.get(b"Subtype")
            .and_then(Object::as_name)
            .is_ok_and(|name| name == kind)
    })
}

/// Whether annotation `id` is a reply to, or the window of, one of `gone`.
fn belongs(doc: &Document, id: ObjectId, gone: &HashSet<ObjectId>) -> bool {
    let Ok(dict) = doc.get_dictionary(id) else { return false };
    let names = |key: &[u8]| {
        let target = dict.get(key).and_then(Object::as_reference);
        target.is_ok_and(|t| gone.contains(&t))
    };
    names(b"IRT") || kind_is(doc, id, b"Popup") && names(b"Parent")
}

/// The time now, as a PDF writes it.
fn now() -> Object {
    // SAFETY: the call only fills in the structure it is given.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetSystemTime(&raw mut t);
        t
    };
    let text = format!(
        "D:{:04}{:02}{:02}{:02}{:02}{:02}Z",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    Object::string_literal(text)
}
