//! The markups of the pages in view, read by the worker, and those just added, which show until
//! the page is drawn with them.

use super::App;
use crate::doc::{PageRef, SourceId};
use crate::engine::{Change, Markup, MarkupChange, NewMarkup, Shape};
use crate::worker::Command;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Default)]
pub struct MarkupCache {
    /// `None` while the worker reads the page.
    pages: HashMap<(SourceId, u32), Option<Arc<Vec<Markup>>>>,
    /// Markups that are in the PDF, on pages whose new picture may not be ready yet.
    added: Vec<(SourceId, NewMarkup)>,
}

impl MarkupCache {
    fn retain_sources(&mut self, used: &HashSet<SourceId>) {
        self.pages.retain(|(s, _), _| used.contains(s));
        self.added.retain(|(s, _)| used.contains(s));
    }

    /// `to` is a changed copy of `from`, with `added` put in.
    pub fn swapped(&mut self, from: SourceId, to: SourceId, added: &[NewMarkup]) {
        for (source, _) in self.added.iter_mut().filter(|(s, _)| *s == from) {
            *source = to;
        }
        self.added.extend(added.iter().map(|new| (to, new.clone())));
    }
}

/// Whether `change` changes the markups of page `index`.
fn touches(change: &Change, index: u32) -> bool {
    match change {
        Change::Markup(MarkupChange::Add(list)) => list.iter().any(|new| new.index == index),
        Change::Markup(MarkupChange::SetText { index: i, .. } | MarkupChange::Delete { index: i, .. }) => *i == index,
        Change::Fill(_) | Change::Stamp(_) => false,
    }
}

impl App {
    /// The markups of a page, or `None` while the worker reads them, or while a change to them
    /// is made or an undo waits: deleting one, or taking that back, gives the others new positions
    /// in the list.
    pub(crate) fn markups(&mut self, page: PageRef) -> Option<Arc<Vec<Markup>>> {
        if self.undo_waits() || self.changes.waiting(page.source).any(|c| touches(c, page.index)) {
            return None;
        }
        match self.marking.cache.pages.entry((page.source, page.index)) {
            Entry::Occupied(entry) => entry.get().clone(),
            Entry::Vacant(entry) => {
                entry.insert(None);
                self.worker.send(Command::Markups {
                    source: page.source,
                    index: page.index,
                });
                None
            }
        }
    }

    pub(super) fn markups_read(&mut self, source: SourceId, index: u32, result: Result<Vec<Markup>, String>) {
        // The page's source may be let go while the worker reads it.
        if self.sizes.contains_key(&source) {
            // A page whose markups cannot be read is shown without them.
            let markups = Arc::new(result.unwrap_or_default());
            self.marking.cache.pages.insert((source, index), Some(markups));
        }
    }

    /// The markups added to `page` that its picture does not show yet.
    pub(crate) fn unseen_markups(&mut self, page: PageRef) -> Vec<Shape> {
        let here = |source: SourceId, new: &NewMarkup| (source, new.index) == (page.source, page.index);
        let added = &mut self.marking.cache.added;
        if added.iter().any(|(s, new)| here(*s, new)) && self.textures.is_fresh(page) {
            added.retain(|(s, new)| !here(*s, new));
        }
        let waiting = self.changes.waiting(page.source).flat_map(|change| match change {
            Change::Markup(MarkupChange::Add(list)) => list.as_slice(),
            _ => &[],
        });
        let shapes = waiting.filter(|new| new.index == page.index);
        let added = added.iter().filter(|(s, new)| here(*s, new)).map(|(_, new)| new);
        added.chain(shapes).map(|new| new.shape.clone()).collect()
    }

    pub(super) fn retain_markup_sources(&mut self, used: &HashSet<SourceId>) {
        self.marking.cache.retain_sources(used);
    }
}
