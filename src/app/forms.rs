//! Form fields and changes that make a changed copy of a source PDF (a field filled in, a
//! signature added).
//!
//! The worker makes the copy; when it is ready, `Edit::Swap` shows the tab's pages from it, so
//! undo works like for any other change. A tab's changes run one at a time, in order: each one
//! starts from the copy the one before made.

use super::App;
use super::signed::PlaceKey;
use crate::doc::{Edit, PageRef, SourceId};
use crate::engine::{Change, Field, Opened};
use crate::worker::Command;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// The fields of a page of a source PDF.
#[derive(Default)]
pub struct FieldCache {
    /// Sources that have a form. Pages of other sources have no fields and are never read.
    forms: HashSet<SourceId>,
    /// `None` while the worker reads the page for the first time.
    pages: HashMap<(SourceId, u32), Option<Arc<Vec<Field>>>>,
    /// Fields shown for a page of a changed copy until its own are read.
    stand_ins: HashMap<(SourceId, u32), Arc<Vec<Field>>>,
}

impl FieldCache {
    pub fn add_source(&mut self, opened: &Opened) {
        if opened.form {
            self.forms.insert(opened.id);
        }
    }

    pub fn has_form(&self, source: SourceId) -> bool {
        self.forms.contains(&source)
    }

    fn retain_sources(&mut self, used: &HashSet<SourceId>) {
        self.forms.retain(|s| used.contains(s));
        self.pages.retain(|(s, _), _| used.contains(s));
        self.stand_ins.retain(|(s, _), _| used.contains(s));
    }

    /// Shows the fields of `from` for the pages of `to` until those are read.
    fn carry(&mut self, from: SourceId, to: SourceId) {
        let carried: Vec<_> = self
            .pages
            .iter()
            .filter(|((s, _), _)| *s == from)
            .filter_map(|((_, i), f)| Some(((to, *i), f.clone()?)))
            .collect();
        self.stand_ins.extend(carried);
    }
}

/// Changes waiting for the worker, by tab: the front one is being made.
#[derive(Default)]
pub struct Changes(HashMap<u64, VecDeque<(SourceId, Change, Option<PlaceKey>)>>);

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl App {
    /// The fields of a page, or `None` while the worker reads them or when the page has none.
    pub(crate) fn fields(&mut self, page: PageRef) -> Option<Arc<Vec<Field>>> {
        if !self.fields.has_form(page.source) {
            return None;
        }
        let key = (page.source, page.index);
        match self.fields.pages.get(&key) {
            Some(Some(fields)) => Some(fields.clone()),
            Some(None) => self.fields.stand_ins.get(&key).cloned(),
            None => {
                self.fields.pages.insert(key, None);
                self.worker.send(Command::Fields {
                    source: page.source,
                    index: page.index,
                });
                self.fields.stand_ins.get(&key).cloned()
            }
        }
    }

    pub(super) fn fields_read(&mut self, source: SourceId, index: u32, result: Result<Vec<Field>, String>) {
        let key = (source, index);
        self.fields.stand_ins.remove(&key);
        match result {
            Ok(fields) => {
                self.fields.pages.insert(key, Some(Arc::new(fields)));
            }
            // A page whose fields cannot be read is shown without them.
            Err(_) => {
                self.fields.pages.insert(key, Some(Arc::default()));
            }
        }
    }

    /// Asks for a changed copy of `page`'s source for the active tab. `signs` is the place to sign
    /// that a mark in the change is put in.
    pub(crate) fn change_page(&mut self, page: PageRef, change: Change, signs: Option<PlaceKey>) {
        let Some(tab) = self.tab().map(|t| t.id) else { return };
        let queue = self.changes.0.entry(tab).or_default();
        queue.push_back((page.source, change, signs));
        if queue.len() == 1 {
            self.send_change(tab);
        }
    }

    fn send_change(&mut self, tab: u64) {
        if let Some((source, change, _)) = self.changes.0.get(&tab).and_then(|q| q.front()).cloned() {
            self.worker.send(Command::Change { tab, source, change });
        }
    }

    /// The worker made a changed copy of `from` for tab `tab`: show the tab's pages from it.
    pub(super) fn changed(&mut self, tab: u64, from: SourceId, result: Result<Opened, String>) {
        let queue = self.changes.0.entry(tab).or_default();
        let signs = queue.pop_front().and_then(|(_, _, signs)| signs);
        match result {
            Ok(opened) => self.swap_in((tab, from, signs), opened),
            Err(error) => self.tell(format!("Could not change the page. {error}"), true),
        }
        if self.changes.0.get(&tab).is_some_and(VecDeque::is_empty) {
            self.changes.0.remove(&tab);
        } else {
            self.send_change(tab);
        }
        self.release_unused_sources();
    }

    fn swap_in(&mut self, (tab, from, signs): (u64, SourceId, Option<PlaceKey>), opened: Opened) {
        let to = opened.id;
        self.fields.add_source(&opened);
        self.sizes.insert(to, opened.sizes);
        let Some(index) = self.tabs.iter().position(|t| t.id == tab) else {
            return;
        };
        let doc = &mut self.tabs[index].doc;
        if doc.apply(&Edit::Swap { from, to }).is_err() {
            self.tell("The page changed meanwhile, so the change was not made.", true);
            return;
        }
        self.textures.carry(from, to);
        self.texts.carry(from, to);
        self.fields.carry(from, to);
        self.signing.spots.carry(from, to);
        self.signing.signed.swapped(tab, from, to, signs);
        for (source, _, _) in self.changes.0.get_mut(&tab).into_iter().flatten() {
            if *source == from {
                *source = to;
            }
        }
    }

    pub(super) fn retain_field_sources(&mut self, used: &HashSet<SourceId>) {
        self.fields.retain_sources(used);
    }
}
