//! Copying objects of one PDF into another, with everything they refer to, except pages and form
//! fields that are not copied: those would bring in what the user left out.

use super::{is_annotation, is_field, page_ids};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{HashMap, HashSet};

pub(super) struct Copier<'a> {
    from: &'a Document,
    /// Objects of `from` that have their place in the new PDF already: the fields that are copied,
    /// and the pages.
    known: HashMap<ObjectId, ObjectId>,
    pages: HashSet<ObjectId>,
    /// Objects that something copied refers to, and their new numbers, still to be copied.
    waiting: Vec<(ObjectId, ObjectId)>,
}

impl<'a> Copier<'a> {
    pub(super) fn new(from: &'a Document, known: HashMap<ObjectId, ObjectId>) -> Self {
        Self {
            from,
            known,
            pages: page_ids(from).into_iter().collect(),
            waiting: Vec::new(),
        }
    }

    /// `object` for `doc`. What it refers to is copied by `finish`.
    pub(super) fn object(&mut self, doc: &mut Document, object: &Object) -> Object {
        match object {
            Object::Reference(id) => self.reference(doc, *id),
            Object::Array(list) => Object::Array(list.iter().map(|o| self.object(doc, o)).collect()),
            Object::Dictionary(dict) => self.dictionary(doc, dict).into(),
            Object::Stream(stream) => Stream {
                dict: self.dictionary(doc, &stream.dict),
                ..stream.clone()
            }
            .into(),
            other => other.clone(),
        }
    }

    pub(super) fn dictionary(&mut self, doc: &mut Document, dict: &Dictionary) -> Dictionary {
        dict.iter()
            .map(|(key, value)| (key.clone(), self.object(doc, value)))
            .collect()
    }

    fn reference(&mut self, doc: &mut Document, id: ObjectId) -> Object {
        // The object at the end of a chain of references says whether it is a page.
        let chain = Object::Reference(id);
        let Ok((Some(id), object)) = self.from.dereference(&chain) else {
            return Object::Null;
        };
        if let Some(&new) = self.known.get(&id) {
            return new.into();
        }
        if self.pages.contains(&id) || object.as_dict().is_ok_and(is_left_out) {
            return Object::Null;
        }
        let new = doc.new_object_id();
        self.known.insert(id, new);
        self.waiting.push((id, new));
        new.into()
    }

    /// Copies everything that the objects copied so far refer to.
    pub(super) fn finish(mut self, doc: &mut Document) {
        while let Some((id, new)) = self.waiting.pop() {
            if let Ok(object) = self.from.get_object(id) {
                let object = self.object(doc, object);
                doc.objects.insert(new, object);
            }
        }
    }
}

/// Whether an object is a page list, a tag, an annotation, or a form field.
fn is_left_out(dict: &Dictionary) -> bool {
    let tag = dict
        .get_type()
        .is_ok_and(|t| t.starts_with(b"Struct") || t == b"Catalog");
    // An action can have a `T` too, for its target.
    tag || is_annotation(dict) || (is_field(dict) && !dict.has(b"S"))
}
