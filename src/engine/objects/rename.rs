//! New names for the fields of a form that is brought into another one that has the same names.

use super::{MAX_COPIED, resolve, size};
use lopdf::{Document, Object, ObjectId};
use std::collections::{HashMap, HashSet};

/// The names of the fields at the top of the form.
pub(super) struct Names {
    taken: HashSet<String>,
    /// The next number to try, by name. A form can have thousands of fields of one name.
    next: HashMap<String, usize>,
    /// The names of the fields of the form being brought in that are changed, and the new ones.
    changed: HashMap<String, String>,
}

impl Names {
    pub(super) fn new(taken: HashSet<String>) -> Self {
        Self {
            taken,
            next: HashMap::new(),
            changed: HashMap::new(),
        }
    }

    /// Starts with the fields of another form, whose buttons are for its own fields only.
    pub(super) fn next_form(&mut self) {
        self.changed.clear();
    }

    /// Takes the name `own`. When another field has it, returns the free name taken instead.
    pub(super) fn free(&mut self, own: String) -> Option<String> {
        if self.taken.insert(own.clone()) {
            return None;
        }
        let n = self.next.entry(own.clone()).or_insert(2);
        let free = loop {
            let free = format!("{own}_{n}");
            *n += 1;
            if self.taken.insert(free.clone()) {
                break free;
            }
        };
        self.changed.entry(own).or_insert_with(|| free.clone());
        Some(free)
    }

    /// Gives the buttons brought in the new names of their fields: without that, a button that
    /// clears its form would clear the fields of the other one. The objects brought in are the ones
    /// numbered after `last`.
    pub(super) fn follow(&self, doc: &mut Document, last: u32) {
        if self.changed.is_empty() {
            return;
        }
        let new: Vec<ObjectId> = doc.objects.range((last + 1, 0)..).map(|(&id, _)| id).collect();
        // The copies made of lists of names, which hold more than what they were made from.
        let mut copied = 0;
        for id in new {
            // Out of the PDF while it changes, because its fields can be listed in other objects.
            let Some(mut object) = doc.objects.remove(&id) else {
                continue;
            };
            self.follow_in(doc, &mut object, &mut copied);
            doc.objects.insert(id, object);
        }
    }

    fn follow_in(&self, doc: &Document, object: &mut Object, copied: &mut usize) {
        let dict = match object {
            Object::Array(list) => return list.iter_mut().for_each(|o| self.follow_in(doc, o, copied)),
            Object::Dictionary(dict) => dict,
            Object::Stream(stream) => &mut stream.dict,
            _ => return,
        };
        let fields: Option<&[u8]> = match dict.get(b"S").and_then(Object::as_name) {
            Ok(b"ResetForm" | b"SubmitForm") => Some(b"Fields"),
            Ok(b"Hide") => Some(b"T"),
            _ => None,
        };
        if *copied <= MAX_COPIED
            && let Some(fields) = fields.and_then(|key| dict.get_mut(key).ok())
            && let Some(new) = self.renamed(doc, fields)
        {
            // As for the pages' own entries: a small crafted PDF must not fill the memory.
            *copied += size(&new);
            *fields = new;
        }
        for (_, value) in dict.iter_mut() {
            self.follow_in(doc, value, copied);
        }
    }

    /// `fields`, a name or a list of them, with the new names; `None` when none changes. A name or
    /// list that is an object of its own is copied, because something else can use it too. A name
    /// starts with that of the field at the top, up to a dot.
    fn renamed(&self, doc: &Document, fields: &Object) -> Option<Object> {
        let fields = resolve(doc, fields)?;
        if let Object::Array(list) = fields {
            let new = |field: &Object| match resolve(doc, field) {
                Some(Object::String(..)) => self.renamed(doc, field),
                _ => None,
            };
            let news: Vec<Option<Object>> = list.iter().map(new).collect();
            let any = news.iter().any(Option::is_some);
            let all = news
                .into_iter()
                .zip(list)
                .map(|(new, old)| new.unwrap_or_else(|| old.clone()));
            return any.then(|| all.collect::<Vec<_>>().into());
        }
        let name = lopdf::decode_text_string(fields).ok()?;
        let (top, rest) = name.split_at(name.find('.').unwrap_or(name.len()));
        let new = self.changed.get(top)?;
        Some(lopdf::text_string(&format!("{new}{rest}")))
    }
}
