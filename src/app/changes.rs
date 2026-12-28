//! The changes that tabs wait for, and what waits for them: an undo, a save, a print, and a copy of
//! the pages. Each of these has to see the pages with the changes made.

use super::App;
use super::signed::PlaceKey;
use crate::doc::{Document, PageRef, SourceId};
use crate::engine::Change;
use crate::worker::Command;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;

/// Pages of the tab `from` to put in another tab, at a position, or in a new tab.
pub struct PageCopy {
    pub from: u64,
    pub pages: Vec<PageRef>,
    pub to: Option<(u64, usize)>,
}

/// Changes waiting for the worker, by tab: the front one is being made.
#[derive(Default)]
pub struct Changes {
    pub(super) queues: HashMap<u64, VecDeque<(SourceId, Change, Option<PlaceKey>)>>,
    /// Saves that wait for the tab's changes, by tab: the paths, in order.
    pub(super) saves: HashMap<u64, Vec<PathBuf>>,
    /// How many times to undo once the tab's changes are made, by tab.
    pub(super) undos: HashMap<u64, usize>,
    /// Copies of pages that wait for the changes of the tab they come from.
    copies: Vec<PageCopy>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.queues.is_empty()
    }

    pub fn has(&self, tab: u64) -> bool {
        self.queues.contains_key(&tab)
    }

    /// The changes to source `source` that are not made yet, in order.
    pub fn waiting(&self, source: SourceId) -> impl Iterator<Item = &Change> {
        let all = self.queues.values().flatten();
        all.filter(move |(s, _, _)| *s == source).map(|(_, change, _)| change)
    }

    /// Keeps an undo until the tab's changes are made, when a markup is among them. False, and the
    /// undo is to be done now, when none is.
    pub fn undo_later(&mut self, tab: u64) -> bool {
        let is_markup = |change: &Change| matches!(change, Change::Markup(_));
        let waits = self
            .queues
            .get(&tab)
            .is_some_and(|q| q.iter().any(|(_, c, _)| is_markup(c)));
        if waits {
            *self.undos.entry(tab).or_default() += 1;
        }
        waits
    }

    /// Takes back an undo that is kept for later. False when there is none.
    fn redo_waiting_undo(&mut self, tab: u64) -> bool {
        let Some(undos) = self.undos.get_mut(&tab) else {
            return false;
        };
        *undos -= 1;
        if *undos == 0 {
            self.undos.remove(&tab);
        }
        true
    }

    /// The pages of `from` in tab `tab` are now those of `to`, its changed copy.
    pub(super) fn copies_swapped(&mut self, tab: u64, from: SourceId, to: SourceId) {
        let copies = self.copies.iter_mut().filter(|c| c.from == tab);
        for page in copies.flat_map(|c| &mut c.pages).filter(|p| p.source == from) {
            page.source = to;
        }
    }

    /// Keeps a save of `tab` to `path` until the tab's changes are made.
    pub fn save_later(&mut self, tab: u64, path: PathBuf) {
        self.saves.entry(tab).or_default().push(path);
    }

    /// Whether a save of `tab` waits for its changes.
    pub fn save_waits(&self, tab: u64) -> bool {
        self.saves.contains_key(&tab)
    }

    /// Forgets the changes of a closed tab. Returns how many saves waited for them.
    pub fn close_tab(&mut self, tab: u64) -> usize {
        self.queues.remove(&tab);
        self.undos.remove(&tab);
        self.copies.retain(|c| c.from != tab);
        self.saves.remove(&tab).map_or(0, |saves| saves.len())
    }
}

impl App {
    /// Whether a change of `tab` is still being made, or a highlight in it waits for text.
    pub(super) fn changing(&self, tab: u64) -> bool {
        self.changes.has(tab) || self.marking.waits_on(tab)
    }

    /// Does what waited for the changes of `tab`, when none is left.
    pub(super) fn changes_made(&mut self, tab: u64) {
        if self.changes.has(tab) {
            return;
        }
        for _ in 0..self.changes.undos.remove(&tab).unwrap_or(0) {
            self.history_of(tab, Document::undo);
        }
        if self.changing(tab) {
            return;
        }
        let copies = std::mem::take(&mut self.changes.copies);
        let (ready, waiting) = copies.into_iter().partition(|c| c.from == tab);
        self.changes.copies = waiting;
        for copy in ready {
            self.put_copy(copy);
        }
        self.send_waiting_saves(tab);
        self.print_waiting(tab);
    }

    /// Copies pages once they are as the user sees them.
    pub(super) fn copy_pages(&mut self, copy: PageCopy) {
        if self.changing(copy.from) {
            self.changes.copies.push(copy);
        } else {
            self.put_copy(copy);
        }
    }

    /// Redo. A change that is being made ends it, as any new change does.
    pub(super) fn redo(&mut self) {
        self.finish_markup();
        let Some(tab) = self.tab().map(|t| t.id) else { return };
        if !self.changes.redo_waiting_undo(tab) && !self.changing(tab) {
            self.history(Document::redo);
        }
    }

    /// Starts the print that waited for the changes of tab `tab`, if that tab is still shown.
    fn print_waiting(&mut self, tab: u64) {
        if self.print_after_changes.take_if(|t| *t == tab).is_some() && self.tab().is_some_and(|t| t.id == tab) {
            self.print();
        }
    }

    /// Starts the saves that waited for the tab's changes, with the pages as they are now.
    fn send_waiting_saves(&mut self, tab: u64) {
        let Some(paths) = self.changes.saves.remove(&tab) else {
            return;
        };
        let Some(pages) = self.tabs.iter().find(|t| t.id == tab).map(|t| t.doc.pages().to_vec()) else {
            return;
        };
        // The waiting saves are the last in the tab's queue of saves.
        let queue = self.saving.entry(tab).or_default();
        let first = queue.len().saturating_sub(paths.len());
        for entry in queue.iter_mut().skip(first) {
            entry.clone_from(&pages);
        }
        for path in paths {
            let pages = pages.clone();
            self.worker.send(Command::Save { tab, pages, path });
        }
    }

    /// True when the tab has changes that are not saved, or that are still being made.
    pub(crate) fn unsaved(&self, tab: &super::tabs::Tab) -> bool {
        tab.doc.is_modified() || self.changing(tab.id)
    }
}
