//! Page text: loading it on the worker, selecting it, and copying it.

use super::App;
use crate::doc::{PageRef, SourceId};
use crate::text::{PageSlice, PageText, TextPos, TextSelection, Unit, copy_text};
use crate::worker::Command;
use eframe::egui;
use std::sync::Arc;

/// How many pages before and after a copy across pages are read to compare with it.
const AROUND: usize = 2;

impl App {
    /// The text of a page, or `None` while the worker reads it. The first call asks for it.
    pub(crate) fn page_text(&mut self, page: PageRef) -> Option<Arc<PageText>> {
        let key = (page.source, page.index);
        if let Some(text) = self.texts.get(&key) {
            return text.clone();
        }
        self.texts.insert(key, None);
        self.worker.send(Command::Text {
            source: page.source,
            index: page.index,
        });
        None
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
                .insert((source, index), Some(Arc::new(result.unwrap_or_default())));
        }
        self.copy_when_ready(ctx);
    }

    /// Copies the active tab's selected text once every selected page's text is read.
    pub(super) fn copy_selection(&mut self, ctx: &egui::Context, reflow: bool) {
        let Some(tab) = self.tab().map(|t| t.id) else { return };
        self.pending_copy = Some((tab, reflow));
        self.copy_when_ready(ctx);
    }

    fn copy_when_ready(&mut self, ctx: &egui::Context) {
        let Some((tab_id, reflow)) = self.pending_copy else {
            return;
        };
        let selection = self.tabs.iter().find(|t| t.id == tab_id).and_then(|t| {
            t.text_selection
                .clone()
                .filter(|s| !s.is_empty())
                .map(|s| (s, t.doc.pages().to_vec()))
        });
        let Some((selection, pages)) = selection else {
            self.pending_copy = None;
            return;
        };
        let last_page = pages.len().saturating_sub(1);
        let last = selection.end.page.min(last_page);
        // A copy across pages also reads the pages around the selection. They are never
        // copied; their running headers and footers show which lines to leave out.
        let around = if selection.start.page < last { AROUND } else { 0 };
        let first = selection.start.page.saturating_sub(around);
        let texts: Vec<_> = (first..=(last + around).min(last_page))
            .map(|i| self.page_text(pages[i]))
            .collect();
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
