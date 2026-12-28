//! New names for the fields of a form that is brought into another one that has the same names.

use lopdf::{Document, Object};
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
        for (_, object) in doc.objects.range_mut((last + 1, 0)..) {
            self.follow_in(object);
        }
    }

    fn follow_in(&self, object: &mut Object) {
        let dict = match object {
            Object::Array(list) => return list.iter_mut().for_each(|o| self.follow_in(o)),
            Object::Dictionary(dict) => dict,
            Object::Stream(stream) => &mut stream.dict,
            _ => return,
        };
        let fields: Option<&[u8]> = match dict.get(b"S").and_then(Object::as_name) {
            Ok(b"ResetForm" | b"SubmitForm") => Some(b"Fields"),
            Ok(b"Hide") => Some(b"T"),
            _ => None,
        };
        if let Some(fields) = fields.and_then(|key| dict.get_mut(key).ok()) {
            self.rename(fields);
        }
        for (_, value) in dict.iter_mut() {
            self.follow_in(value);
        }
    }

    /// Changes the names in `fields`: one, or a list of them. A name starts with that of the field
    /// at the top, up to a dot.
    fn rename(&self, fields: &mut Object) {
        if let Object::Array(list) = fields {
            return list.iter_mut().for_each(|field| self.rename(field));
        }
        let Ok(name) = lopdf::decode_text_string(fields) else {
            return;
        };
        let (top, rest) = name.split_at(name.find('.').unwrap_or(name.len()));
        if let Some(new) = self.changed.get(top) {
            *fields = lopdf::text_string(&format!("{new}{rest}"));
        }
    }
}
