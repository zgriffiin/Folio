//! The changes that tabs wait for, and what waits for them: an undo, a save, a print, and a copy of
//! the pages. Undos, redos and copies run in the order the user asked for them, between the changes;
//! a save and a print wait for all of them.

use super::App;
use super::signed::PlaceKey;
use crate::doc::{Document, PageRef, SourceId};
use crate::engine::Change;
use crate::worker::Command;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;

/// Pages of the tab `from` to put in another tab, at a position, or in a new tab.
#[derive(Clone)]
pub struct PageCopy {
    pub from: u64,
    pub pages: Vec<PageRef>,
    pub to: Option<(u64, usize)>,
}

impl PageCopy {
    fn goes_to(&self, tab: u64) -> bool {
        self.to.is_some_and(|(to, _)| to == tab)
    }

    /// The pages of `from` are now those of `to`, another copy of the same PDF.
    fn swapped(&mut self, from: SourceId, to: SourceId) {
        for page in self.pages.iter_mut().filter(|p| p.source == from) {
            page.source = to;
        }
    }
}

/// Something to do in a tab once what is before it is done.
#[derive(Clone)]
pub(super) enum Step {
    /// Make a changed copy of a source. `signs` is the place to sign that it puts a mark in.
    Change {
        source: SourceId,
        change: Change,
        signs: Option<PlaceKey>,
    },
    /// Undo or redo.
    History(fn(&mut Document) -> bool),
    /// Put pages of this tab in another one, or those of another tab in this one.
    Copy(PageCopy),
}

impl Step {
    /// The pages of `from` in tab `tab`, whose step this is, are now those of `to`.
    fn swapped(&mut self, tab: u64, from: SourceId, to: SourceId) {
        match self {
            Self::Change { source, .. } if *source == from => *source = to,
            Self::Copy(copy) if copy.from == tab => copy.swapped(from, to),
            Self::Change { .. } | Self::Copy(_) | Self::History(_) => {}
        }
    }
}

/// What the tabs wait for.
#[derive(Default)]
pub struct Changes {
    /// By tab. The front step is being done: a change, by the worker.
    queues: HashMap<u64, VecDeque<Step>>,
    /// Saves that wait for the tab's changes, by tab: the paths, in order.
    saves: HashMap<u64, Vec<PathBuf>>,
    /// Copies of pages of a tab in which a highlight waits for text.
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
        self.queues.values().flatten().filter_map(move |step| match step {
            Step::Change { source: s, change, .. } if *s == source => Some(change),
            _ => None,
        })
    }

    /// Keeps an undo until the tab's changes so far are made, when a markup is among them. False,
    /// and the undo is to be done now, when none is.
    pub fn undo_later(&mut self, tab: u64) -> bool {
        let is_markup = |step: &Step| {
            matches!(
                step,
                Step::Change {
                    change: Change::Markup(_),
                    ..
                }
            )
        };
        let queue = self.queues.get_mut(&tab).filter(|q| q.iter().any(is_markup));
        queue.map(|q| q.push_back(Step::History(Document::undo))).is_some()
    }

    /// Whether an undo or a redo of `tab` is kept for later.
    pub(super) fn undo_waits(&self, tab: u64) -> bool {
        let queue = self.queues.get(&tab).into_iter().flatten();
        queue.into_iter().any(|step| matches!(step, Step::History(_)))
    }

    /// Keeps a redo for after an undo that is kept for later. False when there is none, or a change
    /// came after it.
    fn redo_later(&mut self, tab: u64) -> bool {
        let last = |q: &VecDeque<Step>| {
            let mut steps = q.iter().rev();
            let last = steps.find(|step| !matches!(step, Step::Copy(_)));
            matches!(last, Some(Step::History(_)))
        };
        let queue = self.queues.get_mut(&tab).filter(|q| last(q));
        queue.map(|q| q.push_back(Step::History(Document::redo))).is_some()
    }

    /// Keeps pages to put in tab `tab` until its undos so far are done. Gives them back when it has
    /// none.
    pub(super) fn put_later(&mut self, tab: u64, copy: PageCopy) -> Option<PageCopy> {
        if !self.undo_waits(tab) {
            return Some(copy);
        }
        self.queues.entry(tab).or_default().push_back(Step::Copy(copy));
        None
    }

    /// The copies that are still to be put in a tab.
    fn copies(&self) -> impl Iterator<Item = &PageCopy> {
        let queued = self.queues.values().flatten();
        let queued = queued.filter_map(|step| match step {
            Step::Copy(copy) => Some(copy),
            _ => None,
        });
        queued.chain(&self.copies)
    }

    /// Whether pages are still to be copied into `tab`.
    fn copies_to(&self, tab: u64) -> bool {
        self.copies().any(|copy| copy.goes_to(tab))
    }

    /// The sources of the pages that are still to be copied. Their tab may be closed meanwhile.
    pub(super) fn copied_sources(&self) -> impl Iterator<Item = SourceId> {
        self.copies().flat_map(|copy| copy.pages.iter().map(|page| page.source))
    }

    /// The pages of `from` in tab `tab` are now those of `to`, its changed copy.
    pub(super) fn swapped(&mut self, tab: u64, from: SourceId, to: SourceId) {
        let steps = self.queues.get_mut(&tab).into_iter().flatten();
        steps.for_each(|step| step.swapped(tab, from, to));
        let copies = self.copies.iter_mut().filter(|c| c.from == tab);
        copies.for_each(|copy| copy.swapped(from, to));
    }

    /// An undo or redo in tab `tab` put the pages of `to` in place of those of `from`. What comes
    /// after the front step, which is being done, goes on with them, and so do the copies that wait
    /// for a highlight: an undo asked for after them would have dropped it.
    pub(super) fn undone(&mut self, tab: u64, from: SourceId, to: SourceId) {
        let steps = self.queues.get_mut(&tab).into_iter().flatten().skip(1);
        steps.for_each(|step| step.swapped(tab, from, to));
        let copies = self.copies.iter_mut().filter(|c| c.from == tab);
        copies.for_each(|copy| copy.swapped(from, to));
    }

    /// Keeps a save of `tab` to `path` until the tab's changes are made.
    pub fn save_later(&mut self, tab: u64, path: PathBuf) {
        self.saves.entry(tab).or_default().push(path);
    }

    /// Whether a save of `tab` waits for its changes.
    pub fn save_waits(&self, tab: u64) -> bool {
        self.saves.contains_key(&tab)
    }

    /// A change of `tab` could not be made: the undos and saves that waited for it do not run.
    /// Returns how many saves waited.
    pub(super) fn failed(&mut self, tab: u64) -> usize {
        if let Some(queue) = self.queues.get_mut(&tab) {
            queue.retain(|step| !matches!(step, Step::History(_)));
        }
        self.saves.remove(&tab).map_or(0, |saves| saves.len())
    }

    /// Forgets the changes of a closed tab. Returns how many saves waited for them, and the copies
    /// of its pages that did.
    pub(super) fn close_tab(&mut self, tab: u64) -> (usize, Vec<PageCopy>) {
        let steps = self.queues.remove(&tab).into_iter().flatten();
        let mut copies: Vec<PageCopy> = steps
            .filter_map(|step| match step {
                Step::Copy(copy) => Some(copy),
                _ => None,
            })
            .collect();
        copies.extend(self.copies.extract_if(.., |c| c.from == tab));
        (self.saves.remove(&tab).map_or(0, |saves| saves.len()), copies)
    }
}

impl App {
    /// Whether a change of `tab` is still being made, a highlight in it waits for text, or pages are
    /// still to be copied into it.
    pub(super) fn changing(&self, tab: u64) -> bool {
        self.changes.has(tab) || self.marking.waits_on(tab) || self.changes.copies_to(tab)
    }

    /// Adds a change to what is to be done in `tab`.
    pub(super) fn queue_change(&mut self, tab: u64, source: SourceId, change: Change, signs: Option<PlaceKey>) {
        let queue = self.changes.queues.entry(tab).or_default();
        queue.push_back(Step::Change { source, change, signs });
        if queue.len() == 1 {
            self.next_step(tab);
        }
    }

    /// Takes the change that the worker is done with off the queue of `tab`.
    pub(super) fn change_done(&mut self, tab: u64) -> Option<(Change, Option<PlaceKey>)> {
        match self.changes.queues.get_mut(&tab)?.pop_front()? {
            Step::Change { change, signs, .. } => Some((change, signs)),
            Step::History(_) | Step::Copy(_) => None,
        }
    }

    /// Does what is next in `tab`, up to a change, which the worker makes.
    pub(super) fn next_step(&mut self, tab: u64) {
        // A step stays at the front while it is done, so a change it leads to waits its turn.
        while let Some(step) = self.changes.queues.get(&tab).and_then(|q| q.front()).cloned() {
            let to = match step {
                Step::Change { source, change, .. } => {
                    return self.worker.send(Command::Change { tab, source, change });
                }
                Step::History(step) => {
                    self.history_of(tab, step);
                    None
                }
                Step::Copy(copy) if copy.goes_to(tab) => {
                    self.insert_copy(copy);
                    None
                }
                Step::Copy(copy) => {
                    let to = copy.to;
                    self.put_copy(copy);
                    to
                }
            };
            if let Some(queue) = self.changes.queues.get_mut(&tab) {
                queue.pop_front();
            }
            if let Some((to, _)) = to {
                self.changes_made(to);
            }
        }
        self.changes.queues.remove(&tab);
        self.changes_made(tab);
    }

    /// Goes on with what waited in `tab`, when nothing it waited for is left.
    pub(super) fn changes_made(&mut self, tab: u64) {
        if self.marking.waits_on(tab) {
            return;
        }
        let ready: Vec<PageCopy> = self.changes.copies.extract_if(.., |c| c.from == tab).collect();
        self.copy_all(ready);
        if !self.changing(tab) {
            self.send_waiting_saves(tab);
            self.print_waiting(tab);
        }
    }

    /// Copies pages once they are as the user sees them.
    pub(super) fn copy_pages(&mut self, copy: PageCopy) {
        if self.marking.waits_on(copy.from) {
            self.changes.copies.push(copy);
        } else if let Some(queue) = self.changes.queues.get_mut(&copy.from) {
            queue.push_back(Step::Copy(copy));
        } else {
            self.put_copy(copy);
        }
    }

    /// `copy_pages` for copies that nothing keeps track of any more. What waits for them goes on once
    /// all are on their way.
    pub(super) fn copy_all(&mut self, copies: Vec<PageCopy>) {
        let tabs: BTreeSet<u64> = copies.iter().filter_map(|c| Some(c.to?.0)).collect();
        for copy in copies {
            self.copy_pages(copy);
        }
        for tab in tabs {
            self.changes_made(tab);
        }
    }

    /// Redo. A change that is being made ends it, as any new change does.
    pub(super) fn redo(&mut self) {
        self.finish_markup();
        let Some(tab) = self.tab().map(|t| t.id) else { return };
        if !self.changes.redo_later(tab) && !self.changing(tab) {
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
