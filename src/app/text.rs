//! Page text: loading it on the worker, selecting it, and copying it.

use super::App;
use super::text_cache::Key;
use crate::doc::{PageRef, SourceId};
use crate::text::{PageSlice, PageText, TextPos, TextSelection, Unit, Waiting, copy_text};
use eframe::egui;
use std::collections::HashSet;
use std::sync::Arc;

/// How many pages before and after a copy across pages are read to compare with it.
const AROUND: usize = 2;

/// The first and the last page a copy of `selection` reads. A copy across pages also reads the
/// pages around the selection. They are never copied; their running headers and footers show
/// which lines to leave out.
fn copy_span(selection: &TextSelection, page_count: usize) -> (usize, usize) {
    let last_page = page_count.saturating_sub(1);
    let last = selection.end.page.min(last_page);
    let around = if selection.start.page < last { AROUND } else { 0 };
    (
        selection.start.page.saturating_sub(around),
        (last + around).min(last_page),
    )
}

impl App {
    /// The text of a page, or `None` while the worker reads it. The first call asks for it.
    pub(crate) fn page_text(&mut self, page: PageRef) -> Option<Arc<PageText>> {
        self.texts.page_text(page, &self.worker, self.frame)
    }

    /// Called once a frame: lets go of the page text that was used least recently when the
    /// cache is over its limit.
    pub(super) fn trim_texts(&mut self) {
        if self.texts.over_limit(self.frame) {
            let keep = self.protected_pages();
            self.texts.trim(self.frame, &keep);
        }
        self.frame += 1;
    }

    /// Pages whose text must stay cached: those a copy or a press waits for, and those the
    /// search has asked for.
    fn protected_pages(&self) -> HashSet<Key> {
        let mut keep = HashSet::new();
        for tab in &self.tabs {
            let pages = tab.doc.pages();
            let waiting = [tab.waiting.anchor, tab.waiting.focus].into_iter().flatten();
            let mut positions: Vec<usize> = waiting.map(|spot| spot.page).collect();
            if let Some(selection) = tab.text_selection.as_ref().filter(|_| self.copy_waits_on(tab.id)) {
                let (first, last) = copy_span(selection, pages.len());
                positions.extend(first..=last);
            }
            keep.extend(
                positions
                    .iter()
                    .filter_map(|&i| pages.get(i))
                    .map(|p| (p.source, p.index)),
            );
        }
        keep.extend(
            self.tab()
                .and_then(|t| t.search.as_ref())
                .into_iter()
                .flat_map(|s| s.reading_keys()),
        );
        keep.extend(self.assistant_reading());
        keep
    }

    fn copy_waits_on(&self, tab: u64) -> bool {
        self.pending_copy.is_some_and(|(id, _)| id == tab)
    }

    /// Sets how many characters of page text are kept. For tests.
    pub fn limit_text_cache(&mut self, chars: usize) {
        self.texts.set_limit(chars);
    }

    /// How many characters of page text are kept now. For tests.
    pub fn text_cache_chars(&self) -> usize {
        self.texts.chars()
    }

    pub(super) fn text_read(
        &mut self,
        ctx: &egui::Context,
        source: SourceId,
        index: u32,
        result: Result<PageText, String>,
    ) {
        // Its document may have been closed meanwhile; a copy that waited for it then stops.
        if self.sizes.contains_key(&source) {
            // A page whose text cannot be read is treated as a page without text.
            self.texts
                .insert((source, index), Arc::new(result.unwrap_or_default()), self.frame);
        }
        self.copy_when_ready(ctx);
        self.assistant_text_arrived();
    }

    /// Copies the active tab's selected text once every selected page's text is read.
    pub(super) fn copy_selection(&mut self, ctx: &egui::Context, reflow: bool) {
        let Some(tab) = self.tab().map(|t| t.id) else { return };
        self.pending_copy = Some((tab, reflow));
        self.copy_when_ready(ctx);
    }

    pub(crate) fn copy_when_ready(&mut self, ctx: &egui::Context) {
        let Some((tab_id, reflow)) = self.pending_copy else {
            return;
        };
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) else {
            self.pending_copy = None;
            return;
        };
        // A press or a drag that waits for text has not made its selection yet. It settles only
        // in the active tab, so a copy whose tab is no longer active would wait forever.
        if !tab.waiting.is_empty() && tab.text_selection.is_some() {
            if self.tab().map(|t| t.id) != Some(tab_id) {
                self.pending_copy = None;
                self.tell("The copy was cancelled because you switched tabs. Copy again.", false);
                return;
            }
            self.tell("Getting the text ready to copy…", false);
            return;
        }
        let selection = tab
            .text_selection
            .clone()
            .filter(|s| !s.is_empty())
            .map(|s| (s, tab.doc.pages().to_vec()));
        let Some((selection, pages)) = selection else {
            self.pending_copy = None;
            return;
        };
        let (first, last) = copy_span(&selection, pages.len());
        let texts: Vec<_> = (first..=last).map(|i| self.page_text(pages[i])).collect();
        if texts.iter().any(Option::is_none) {
            self.tell("Getting the text ready to copy…", false);
            return;
        }
        let slices: Vec<PageSlice> = texts
            .iter()
            .flatten()
            .zip(first..)
            .map(|(text, page)| PageSlice {
                text,
                range: selection.on_page(page, text.chars.len()).unwrap_or(0..0),
            })
            .collect();
        let copied = copy_text(&slices, reflow);
        self.pending_copy = None;
        if copied.is_empty() {
            self.tell("The selection has no text to copy.", false);
        } else {
            ctx.copy_text(copied);
            self.tell("Copied the selected text.", false);
        }
    }

    /// Selects all the text of the active tab.
    pub(super) fn select_all_text(&mut self) {
        let Some(tab) = self.tab_mut() else { return };
        // A press that waits for text must not replace this selection when the text arrives.
        tab.waiting = Waiting::default();
        let last = tab.doc.len().saturating_sub(1);
        let all = (
            TextPos { page: 0, caret: 0 },
            TextPos {
                page: last,
                caret: usize::MAX,
            },
        );
        tab.text_selection = Some(TextSelection::new(Unit::Char, all));
    }
}
