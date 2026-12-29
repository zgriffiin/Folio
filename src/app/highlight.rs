//! Highlighting the selected text, which waits until the text of its pages is read.

use super::App;
use super::markup::new;
use crate::doc::SourceId;
use crate::engine::{NewMarkup, Shape};
use crate::text::turn::turn_rect;
use eframe::egui::Rect;

/// What a highlight on a scanned page answers.
pub const NO_TEXT: &str = "There is no text to highlight here. Draw on the page instead.";

/// What a highlight answers whose text is no longer selected.
const NOT_MADE: &str = "The highlight was not made. Select the text again.";

impl App {
    /// Highlights the selected text of the active tab once its pages are read.
    pub(crate) fn highlight_selection(&mut self) {
        let Some(tab) = self.tab().map(|t| t.id) else { return };
        self.marking.highlights.insert(tab);
        self.resume_highlight(tab);
        if self.marking.waits_on(tab) {
            self.tell("Getting the text ready to highlight…", false);
        }
    }

    /// Makes the highlights whose text is read now.
    pub(super) fn resume_highlights(&mut self) {
        for tab in self.marking.highlights.clone() {
            self.resume_highlight(tab);
        }
    }

    fn resume_highlight(&mut self, wanted: u64) {
        let shown = self.tab().is_some_and(|t| t.id == wanted);
        let tab = self.tabs.iter().find(|t| t.id == wanted);
        let selected =
            tab.and_then(|t| Some((t.text_selection.clone()?, t.doc.pages().to_vec(), t.waiting.is_empty())));
        let (selection, pages) = match selected {
            Some((selection, pages, true)) => (selection, pages),
            // A press that waits for text settles only in the tab that is shown.
            Some(_) if shown => return,
            // An edit cleared the selection, or it was not made yet when another tab was shown.
            _ => {
                self.tell(NOT_MADE, false);
                self.drop_highlight(wanted);
                return;
            }
        };
        let last = selection.end.page.min(pages.len().saturating_sub(1));
        let read: Vec<_> = (selection.start.page..=last)
            .map(|i| (i, self.page_text(pages[i])))
            .collect();
        let mut found: Vec<(SourceId, NewMarkup)> = Vec::new();
        let mut has_text = false;
        for (i, text) in read {
            // Every page is asked for before the first that is not read stops this.
            let Some(text) = text else { return };
            has_text |= !text.chars.is_empty();
            let Some(range) = selection.on_page(i, text.chars.len()) else {
                continue;
            };
            let bands = text.band_iter(&range);
            let boxes: Vec<Rect> = bands.map(|b| turn_rect(b, text.size, text.turns)).collect();
            if !boxes.is_empty() {
                let shape = Shape::Highlight(boxes);
                found.push((pages[i].source, new(pages[i], shape, String::new())));
            }
        }
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == wanted) {
            tab.text_selection = None;
        }
        if found.is_empty() {
            self.tell(if has_text { NOT_MADE } else { NO_TEXT }, false);
        }
        self.add_markups(wanted, found);
        self.drop_highlight(wanted);
    }

    /// The highlight that waited for text in `tab` is made, or will not be. What waited for it goes
    /// on. False when there was none.
    pub(super) fn drop_highlight(&mut self, tab: u64) -> bool {
        let waited = self.marking.highlights.remove(&tab);
        if waited {
            self.changes_made(tab);
        }
        waited
    }
}
