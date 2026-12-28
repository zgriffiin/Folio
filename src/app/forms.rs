//! Form fields and changes that make a changed copy of a source PDF (a field filled in, a
//! signature added).
//!
//! The worker makes the copy; when it is ready, `Edit::Swap` shows the tab's pages from it, so
//! undo works like for any other change. A tab's changes run one at a time, in order: each one
//! starts from the copy the one before made.

use super::signed::PlaceKey;
use super::{App, Closing};
use crate::doc::{Document, Edit, PageRef, SourceId};
use crate::engine::{Change, Field, FieldKind, Fill, FillValue, MarkupChange, Opened};
use crate::worker::Command;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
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
    /// A page read since the bar last looked has fields.
    pub found: bool,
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

    /// Whether a page of `pages` read so far has a field.
    pub fn any_read(&self, pages: &[PageRef]) -> bool {
        !self.pages.is_empty()
            && pages.iter().any(|p| {
                let read = self.pages.get(&(p.source, p.index));
                read.is_some_and(|f| f.as_ref().is_some_and(|f| !f.is_empty()))
            })
    }

    fn retain_sources(&mut self, used: &HashSet<SourceId>) {
        self.forms.retain(|s| used.contains(s));
        self.pages.retain(|(s, _), _| used.contains(s));
        self.stand_ins.retain(|(s, _), _| used.contains(s));
    }

    /// Shows the fields of `from` for the pages of `to` until those are read, with `made`, the
    /// change that made `to`, if it filled a field. A page of `from` not read yet passes on its
    /// own stand-in, so quick changes one after another leave no page without fields.
    fn carry(&mut self, from: SourceId, to: SourceId, made: Option<&Change>) {
        let stood_in = self.stand_ins.iter().filter(|((s, _), _)| *s == from);
        let mut carried: HashMap<_, _> = stood_in.map(|((_, i), f)| ((to, *i), f.clone())).collect();
        let read = self.pages.iter().filter(|((s, _), _)| *s == from);
        carried.extend(read.filter_map(|((_, i), f)| Some(((to, *i), f.clone()?))));
        self.stand_ins.extend(carried);
        // Deleting a markup gives the fields after it new positions in the page's list, so that
        // page has no fields until they are read again.
        if let Some(Change::Markup(MarkupChange::Delete { index, .. })) = made {
            self.stand_ins.remove(&(to, *index));
        }
        if let Some(Change::Fill(fill)) = made
            && let Some(fields) = self.stand_ins.get_mut(&(to, fill.index))
        {
            filled(fields, fill);
        }
    }
}

/// Puts the value of `fill` into `fields`, the fields of its page: into every widget of its field.
/// A radio button turned on turns the others of its group off.
fn filled(fields: &mut Arc<Vec<Field>>, fill: &Fill) {
    let Some(name) = fields.iter().find(|f| f.annot == fill.annot).map(|f| f.name.clone()) else {
        return;
    };
    for field in Arc::make_mut(fields).iter_mut().filter(|f| f.name == name) {
        let target = field.annot == fill.annot;
        match &fill.value {
            FillValue::Text(value) | FillValue::Choice(value) => field.value.clone_from(value),
            FillValue::On(on) if target => field.on = *on,
            FillValue::On(true) if field.kind == FieldKind::Radio => field.on = false,
            FillValue::On(_) => {}
        }
    }
}

/// Changes waiting for the worker, by tab: the front one is being made.
#[derive(Default)]
pub struct Changes {
    queues: HashMap<u64, VecDeque<(SourceId, Change, Option<PlaceKey>)>>,
    /// Saves that wait for the tab's changes, by tab: the paths, in order.
    saves: HashMap<u64, Vec<PathBuf>>,
    /// How many times to undo once the tab's changes are made, by tab.
    undos: HashMap<u64, usize>,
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
        self.saves.remove(&tab).map_or(0, |saves| saves.len())
    }
}

impl App {
    /// The fields of a page, or `None` while the worker reads them or when the page has none.
    pub(crate) fn fields(&mut self, page: PageRef) -> Option<Arc<Vec<Field>>> {
        if !self.fields.has_form(page.source) {
            return None;
        }
        // As in `FieldCache::carry`: the positions change when the markup is deleted.
        let deletes =
            |c: &Change| matches!(c, Change::Markup(MarkupChange::Delete { index, .. }) if *index == page.index);
        if self.changes.waiting(page.source).any(deletes) {
            return None;
        }
        let key = (page.source, page.index);
        let fields = match self.fields.pages.get(&key) {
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
        };
        fields.map(|fields| self.with_waiting_fills(page, fields))
    }

    /// `fields`, of `page`, with the fills of the page that are not made yet, so the fields act
    /// on the new value at once: a quick second click on a check box takes the tick off again.
    /// The source's own fields stay as they are, for undo.
    fn with_waiting_fills(&self, page: PageRef, mut fields: Arc<Vec<Field>>) -> Arc<Vec<Field>> {
        for change in self.changes.waiting(page.source) {
            if let Change::Fill(fill) = change
                && fill.index == page.index
            {
                filled(&mut fields, fill);
            }
        }
        fields
    }

    pub(super) fn fields_read(&mut self, source: SourceId, index: u32, result: Result<Vec<Field>, String>) {
        let key = (source, index);
        self.fields.stand_ins.remove(&key);
        match result {
            Ok(fields) => {
                self.fields.found |= !fields.is_empty();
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
        if let Some(tab) = self.tab().map(|t| t.id) {
            self.change_tab_page(tab, page, change, signs);
        }
    }

    /// `change_page` for the tab `tab`, which need not be the active one.
    pub(crate) fn change_tab_page(&mut self, tab: u64, page: PageRef, change: Change, signs: Option<PlaceKey>) {
        let queue = self.changes.queues.entry(tab).or_default();
        queue.push_back((page.source, change, signs));
        if queue.len() == 1 {
            self.send_change(tab);
        }
    }

    fn send_change(&mut self, tab: u64) {
        if let Some((source, change, _)) = self.changes.queues.get(&tab).and_then(|q| q.front()).cloned() {
            self.worker.send(Command::Change { tab, source, change });
        }
    }

    /// The worker made a changed copy of `from` for tab `tab`: show the tab's pages from it.
    pub(super) fn changed(&mut self, tab: u64, from: SourceId, result: Result<Opened, String>) {
        let queue = self.changes.queues.entry(tab).or_default();
        let (made, signs) = queue.pop_front().map(|(_, change, signs)| (change, signs)).unzip();
        match result {
            Ok(opened) => self.swap_in((tab, from, signs.flatten()), made.as_ref(), opened),
            Err(error) => self.change_failed(tab, &error),
        }
        if self.changes.queues.get(&tab).is_some_and(VecDeque::is_empty) {
            self.changes.queues.remove(&tab);
            for _ in 0..self.changes.undos.remove(&tab).unwrap_or(0) {
                self.history_of(tab, Document::undo);
            }
            self.send_waiting_saves(tab);
            self.print_waiting(tab);
        } else {
            self.send_change(tab);
        }
        self.release_unused_sources();
    }

    /// Starts the print that waited for the changes of tab `tab`, if that tab is still shown.
    fn print_waiting(&mut self, tab: u64) {
        if self.print_after_changes.take_if(|t| *t == tab).is_some() && self.tab().is_some_and(|t| t.id == tab) {
            self.print();
        }
    }

    /// A change to tab `tab` could not be made. The saves and the print that waited for it do not
    /// run, so the file keeps what it had and the message stays on screen. The tab, or the
    /// window, that was to close stays open, an update waits, and the question whether to save
    /// goes: the user sees what is not in the file, and can save or close again.
    fn change_failed(&mut self, tab: u64, error: &str) {
        // The tab was closed without saving while the change was made.
        if !self.tabs.iter().any(|t| t.id == tab) {
            return;
        }
        self.changes.undos.remove(&tab);
        let waiting = self.changes.saves.remove(&tab).map_or(0, |paths| paths.len());
        self.forget_waiting_saves(tab, waiting);
        self.print_after_changes.take_if(|t| *t == tab);
        self.close_after_save.remove(&tab);
        self.quit_after_saves = None;
        self.cancel_update();
        if matches!(self.closing, Some(Closing::App)) || matches!(self.closing, Some(Closing::Tab(t)) if t == tab) {
            self.closing = None;
        }
        let what = match waiting {
            0 => "Could not change the page.",
            _ => "Could not change the page, so the file was not saved.",
        };
        self.tell(format!("{what} {error}"), true);
    }

    /// Takes the last `waiting` saves out of tab `tab`'s queue of saves: the ones that waited for
    /// its changes, which will not run now.
    pub(super) fn forget_waiting_saves(&mut self, tab: u64, waiting: usize) {
        if let Some(queue) = self.saving.get_mut(&tab) {
            queue.truncate(queue.len().saturating_sub(waiting));
            if queue.is_empty() {
                self.saving.remove(&tab);
            }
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
        tab.doc.is_modified() || self.changes.has(tab.id)
    }

    /// `made` is the change that made the copy.
    fn swap_in(
        &mut self,
        (tab, from, signs): (u64, SourceId, Option<PlaceKey>),
        made: Option<&Change>,
        opened: Opened,
    ) {
        let to = opened.id;
        self.fields.add_source(&opened);
        self.sizes.insert(to, opened.sizes);
        let Some(index) = self.tabs.iter().position(|t| t.id == tab) else {
            return;
        };
        let doc = &mut self.tabs[index].doc;
        if doc.apply(&Edit::Swap { from, to }).is_err() {
            self.change_failed(tab, "The page changed meanwhile.");
            return;
        }
        self.textures.carry(from, to);
        self.texts.carry(from, to);
        self.fields.carry(from, to, made);
        self.signing.spots.carry(from, to);
        self.signing.signed.swapped(tab, from, to, signs);
        self.markups_swapped(tab, (from, to), made);
        for (source, _, _) in self.changes.queues.get_mut(&tab).into_iter().flatten() {
            if *source == from {
                *source = to;
            }
        }
    }

    pub(super) fn retain_field_sources(&mut self, used: &HashSet<SourceId>) {
        self.fields.retain_sources(used);
    }
}
