//! Searching the text of a document.
//!
//! The pages are read by the worker and matched here, each page once, in the order the
//! results are shown: from the page in view to the end, then from the start. At most
//! [`WINDOW`] pages are asked for at a time, so the pages in view still get their text first,
//! and closing the search or changing the phrase leaves nothing queued in the worker. A page
//! that is read is matched at once, and a frame matches at most [`PAGES_PER_FRAME`] pages.
//!
//! Matches belong to source pages, not to positions, so edits only change which pages count
//! and in what order. Typing waits for a short pause before the search starts again.

use super::{App, Tab};
use crate::doc::{PageRef, SourceId};
use crate::text::{Query, find_matches};
use eframe::egui;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::time::{Duration, Instant};

/// How long typing must pause before the phrase is searched for.
const DEBOUNCE: Duration = Duration::from_millis(250);
/// Pages asked of the worker at a time.
const WINDOW: usize = 4;
/// The most pages one frame matches, and the most time it spends on it.
pub const PAGES_PER_FRAME: usize = 32;
const FRAME_BUDGET: Duration = Duration::from_millis(4);

type PageKey = (SourceId, u32);

fn key(page: PageRef) -> PageKey {
    (page.source, page.index)
}

/// The open search box of a tab, and what the search found.
#[derive(Default)]
pub struct Search {
    /// What the user typed.
    pub text: String,
    /// True until the box has taken keyboard focus once.
    pub fresh: bool,
    /// Set when the view must scroll to the current match.
    pub reveal: bool,
    /// When the typed phrase is searched for, if it has not been yet.
    due: Option<Instant>,
    /// The phrase being searched for.
    query: Query,
    /// The matches of each page read, as character ranges.
    results: HashMap<PageKey, Vec<Range<usize>>>,
    /// Pages still to ask for.
    pending: VecDeque<PageRef>,
    /// Pages asked for, oldest first. Results come in this order.
    reading: VecDeque<PageRef>,
    /// The number of matches on each page of the document.
    counts: Vec<usize>,
    total: usize,
    /// The current match: its page, and which match on that page.
    current: Option<(PageKey, usize)>,
    /// The current match as the position of its page and its number among all matches.
    place: Option<(usize, usize)>,
    /// The first match found for a new phrase is shown.
    announce: bool,
    /// The document's revision that `counts` follow.
    revision: u64,
    /// Results arrived or pages changed, so `counts` are out of date.
    dirty: bool,
    /// How many pages were matched, in all.
    matched: usize,
}

impl Search {
    pub fn new() -> Self {
        Self {
            fresh: true,
            ..Self::default()
        }
    }

    /// Called when the typed phrase changes.
    pub fn typed(&mut self) {
        self.due = Some(Instant::now() + DEBOUNCE);
    }

    /// True while the search has work to do: waiting for a pause in typing, or for pages.
    pub fn busy(&self) -> bool {
        self.due.is_some() || self.reading_pages()
    }

    fn reading_pages(&self) -> bool {
        !self.pending.is_empty() || !self.reading.is_empty()
    }

    /// The count beside the search field: "3 of 41 matches", "41 matches so far…", or "No matches".
    pub fn summary(&self) -> Option<String> {
        if self.query.is_empty() {
            return None;
        }
        let matches = |n: usize| format!("{n} match{}", if n == 1 { "" } else { "es" });
        Some(match (self.total, self.reading_pages(), self.place) {
            (0, true, _) => "Searching…".into(),
            (0, false, _) => "No matches".into(),
            (n, true, _) => format!("{} so far…", matches(n)),
            (n, false, Some((_, ordinal))) => format!("{} of {}", ordinal + 1, matches(n)),
            (n, false, None) => matches(n),
        })
    }

    /// True when there is a match to go to.
    pub fn has_matches(&self) -> bool {
        self.total > 0
    }

    /// True when the phrase has no match and every page has been read.
    pub fn found_nothing(&self) -> bool {
        !self.query.is_empty() && self.total == 0 && !self.reading_pages()
    }

    /// The matches on `page`, as character ranges.
    pub fn matches_on(&self, page: PageRef) -> &[Range<usize>] {
        self.results.get(&key(page)).map_or(&[], Vec::as_slice)
    }

    /// The position of the current match's page, and which match on that page it is.
    pub fn current(&self) -> Option<(usize, usize)> {
        let (position, _) = self.place?;
        Some((position, self.current?.1))
    }

    fn flush(&mut self) {
        self.due = Some(Instant::now());
    }

    /// Starts again for the typed phrase, unless it is the one being searched for.
    fn restart(&mut self, pages: &[PageRef], view: usize) {
        self.due = None;
        let query = Query::new(&self.text);
        if query == self.query {
            return;
        }
        self.query = query;
        self.results.clear();
        self.reading.clear();
        self.current = None;
        self.announce = true;
        self.dirty = true;
        self.queue(pages, view);
    }

    /// Queues the pages that are not read yet: from the page in view to the end of the
    /// document, then from its start.
    fn queue(&mut self, pages: &[PageRef], view: usize) {
        self.pending.clear();
        if self.query.is_empty() {
            return;
        }
        let view = view.min(pages.len());
        let mut seen: HashSet<PageKey> = self.reading.iter().map(|&p| key(p)).collect();
        for &page in pages[view..].iter().chain(&pages[..view]) {
            if !self.results.contains_key(&key(page)) && seen.insert(key(page)) {
                self.pending.push_back(page);
            }
        }
    }

    /// Brings the counts up to date with the results and the document's pages.
    fn sync(&mut self, pages: &[PageRef], revision: u64, view: usize) {
        if self.revision != revision {
            self.revision = revision;
            self.queue(pages, view);
            self.dirty = true;
        }
        if self.dirty {
            self.rebuild(pages);
        }
    }

    fn rebuild(&mut self, pages: &[PageRef]) {
        self.dirty = false;
        self.counts = pages
            .iter()
            .map(|&p| self.results.get(&key(p)).map_or(0, Vec::len))
            .collect();
        self.total = self.counts.iter().sum();
        self.place = self.current.and_then(|(page, k)| {
            let position = pages.iter().position(|&p| key(p) == page)?;
            Some((position, self.counts[..position].iter().sum::<usize>() + k))
        });
        if self.place.is_none() {
            self.current = None;
        }
    }

    /// Makes the first match from the page in view the current one, unless there is one.
    fn choose(&mut self, pages: &[PageRef], view: usize) {
        if self.place.is_some() || self.total == 0 {
            return;
        }
        let view = view.min(pages.len());
        let has_match = |&p: &usize| self.counts.get(p).is_some_and(|&n| n > 0);
        let Some(position) = (view..pages.len()).chain(0..view).find(has_match) else {
            return;
        };
        let before = self.counts[..position].iter().sum();
        self.current = Some((key(pages[position]), 0));
        self.place = Some((position, before));
        self.reveal = std::mem::take(&mut self.announce);
    }

    /// Makes the next or the previous match the current one.
    fn go(&mut self, pages: &[PageRef], forward: bool) {
        if self.total == 0 {
            return;
        }
        let number = match (self.place, forward) {
            (Some((_, n)), true) => (n + 1) % self.total,
            (Some((_, n)), false) => (n + self.total - 1) % self.total,
            (None, true) => 0,
            (None, false) => self.total - 1,
        };
        let (position, k) = self.locate(number);
        if let Some(&page) = pages.get(position) {
            self.current = Some((key(page), k));
            self.place = Some((position, number));
            self.reveal = true;
        }
    }

    /// The page position and the match on that page for match `number` of the document.
    fn locate(&self, mut number: usize) -> (usize, usize) {
        for (position, &count) in self.counts.iter().enumerate() {
            if number < count {
                return (position, number);
            }
            number -= count;
        }
        (0, 0)
    }

    /// Asks for pages until the window is full.
    fn fill_window(&mut self, app: &mut App) {
        while self.reading.len() < WINDOW
            && let Some(page) = self.pending.pop_front()
        {
            app.page_text(page);
            self.reading.push_back(page);
        }
    }
}

impl App {
    /// Opens the search box of the active tab, or moves the keyboard to it.
    pub(super) fn open_search(&mut self) {
        if let Some(tab) = self.tab_mut() {
            tab.search.get_or_insert_with(Search::new).fresh = true;
        }
    }

    pub(super) fn close_search(&mut self) {
        if let Some(tab) = self.tab_mut() {
            tab.search = None;
        }
    }

    /// Goes to the next or the previous match. While a typed phrase waits for its pause, the
    /// search starts at once and shows its first match instead.
    pub(super) fn search_go(&mut self, forward: bool) {
        let Some(Tab {
            doc, search, current, ..
        }) = self.tab_mut()
        else {
            return;
        };
        let Some(search) = search else { return };
        if search.due.is_some() {
            search.flush();
            return;
        }
        search.sync(doc.pages(), doc.revision(), *current);
        search.go(doc.pages(), forward);
    }

    /// Does one frame of the active tab's search: starts it when typing paused, matches the
    /// pages that were read, and asks for more.
    pub(super) fn search_step(&mut self, ctx: &egui::Context) {
        let active = self.active;
        let Some(tab) = self.tabs.get_mut(active) else {
            return;
        };
        let Some(mut search) = tab.search.take() else {
            return;
        };
        let (revision, view) = (tab.doc.revision(), tab.current);
        if search.due.is_some() || search.reading_pages() || search.dirty || search.revision != revision {
            let pages = tab.doc.pages().to_vec();
            self.search_work(ctx, &mut search, &pages, revision, view);
        }
        self.tabs[active].search = Some(search);
    }

    fn search_work(&mut self, ctx: &egui::Context, search: &mut Search, pages: &[PageRef], revision: u64, view: usize) {
        match search.due {
            Some(due) if due <= Instant::now() => search.restart(pages, view),
            Some(due) => ctx.request_repaint_after(due - Instant::now()),
            None => {}
        }
        search.sync(pages, revision, view);
        let more = self.match_read_pages(search);
        search.sync(pages, revision, view);
        search.choose(pages, view);
        if more {
            ctx.request_repaint();
        }
    }

    /// Matches the pages that were read, in order, within the frame's budget. Returns true
    /// when it stopped for the budget with work left.
    fn match_read_pages(&mut self, search: &mut Search) -> bool {
        let started = Instant::now();
        for _ in 0..PAGES_PER_FRAME {
            search.fill_window(self);
            let Some(&page) = search.reading.front() else {
                return false;
            };
            let Some(Some(text)) = self.texts.get(&key(page)) else {
                return false;
            };
            search.results.insert(key(page), find_matches(text, &search.query));
            search.reading.pop_front();
            search.matched += 1;
            search.dirty = true;
            if started.elapsed() > FRAME_BUDGET {
                return true;
            }
        }
        true
    }

    /// How many pages the active tab's search has matched so far, in all.
    pub fn search_pages_matched(&self) -> usize {
        self.tab().and_then(|t| t.search.as_ref()).map_or(0, |s| s.matched)
    }

    /// The count of matches shown in the search box for the active tab.
    pub fn search_summary(&self) -> Option<String> {
        self.tab()?.search.as_ref()?.summary()
    }
}

#[cfg(test)]
mod tests;
