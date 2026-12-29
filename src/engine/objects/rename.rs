//! New names for the fields of a form that is brought into another one that has the same names.

use super::{Copies, resolve, size};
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
    /// numbered after `last`. An error when the lists of names that the buttons share get too long.
    pub(super) fn follow(&self, doc: &mut Document, last: u32) -> Result<(), String> {
        if self.changed.is_empty() {
            return Ok(());
        }
        let new: Vec<ObjectId> = doc.objects.range((last + 1, 0)..).map(|(&id, _)| id).collect();
        let mut copies = Copies::default();
        for id in new {
            // Out of the PDF while it changes, because its fields can be listed in other objects.
            let Some(mut object) = doc.objects.remove(&id) else {
                continue;
            };
            self.follow_in(doc, &mut object, &mut copies)?;
            doc.objects.insert(id, object);
        }
        Ok(())
    }

    fn follow_in(&self, doc: &Document, object: &mut Object, copies: &mut Copies) -> Result<(), String> {
        let dict = match object {
            Object::Array(list) => return list.iter_mut().try_for_each(|o| self.follow_in(doc, o, copies)),
            Object::Dictionary(dict) => dict,
            Object::Stream(stream) => &mut stream.dict,
            _ => return Ok(()),
        };
        let fields: Option<&[u8]> = match dict.get(b"S").and_then(Object::as_name) {
            Ok(b"ResetForm" | b"SubmitForm") => Some(b"Fields"),
            Ok(b"Hide") => Some(b"T"),
            _ => None,
        };
        if let Some(fields) = fields.and_then(|key| dict.get_mut(key).ok())
            && let Some(new) = self.renamed(doc, fields, copies)?
        {
            *fields = new;
        }
        dict.iter_mut()
            .try_for_each(|(_, value)| self.follow_in(doc, value, copies))
    }

    /// `fields`, a name or a list of them, with the new names; `None` when none changes. A name or
    /// list that is an object of its own is copied, because something else can use it too. A name
    /// starts with that of the field at the top, up to a dot. `copies` counts what is copied.
    fn renamed(&self, doc: &Document, fields: &Object, copies: &mut Copies) -> Result<Option<Object>, String> {
        copies.count(doc, fields)?;
        let Some(fields) = resolve(doc, fields) else {
            return Ok(None);
        };
        if let Object::Array(list) = fields {
            let new = |field: &Object| match resolve(doc, field) {
                Some(Object::String(..)) => self.renamed(doc, field, copies),
                _ => Ok(None),
            };
            let news: Vec<Option<Object>> = list.iter().map(new).collect::<Result<_, _>>()?;
            let any = news.iter().any(Option::is_some);
            let all = news
                .into_iter()
                .zip(list)
                .map(|(new, old)| new.unwrap_or_else(|| old.clone()));
            return Ok(any.then(|| all.collect::<Vec<_>>().into()));
        }
        let Ok(name) = lopdf::decode_text_string(fields) else {
            return Ok(None);
        };
        let (top, rest) = name.split_at(name.find('.').unwrap_or(name.len()));
        let Some(new) = self.changed.get(top) else {
            return Ok(None);
        };
        let new = lopdf::text_string(&format!("{new}{rest}"));
        copies.add(size(&new))?;
        Ok(Some(new))
    }
}
