//! Inserting a blank page next to the selected pages.
//!
//! The worker makes a one-page PDF of the right size; when it is ready, the page goes into the
//! document with `Edit::Insert`, so undo works like for any other change.

use super::App;
use crate::doc::{Edit, PageRef};
use crate::engine::Opened;
use crate::worker::Command;

impl App {
    /// Starts a blank page after the last selected page, or before the first one.
    pub(super) fn insert_blank(&mut self, after: bool) {
        let Some(tab) = self.tab() else { return };
        let next_to = if after {
            tab.selection.last()
        } else {
            tab.selection.first()
        };
        let Some(&index) = next_to else {
            self.tell("Select a page first. The blank page gets the same size.", true);
            return;
        };
        let Some(&page) = tab.doc.pages().get(index) else {
            return;
        };
        let command = Command::Blank {
            tab: tab.id,
            at: if after { index + 1 } else { index },
            size: self.page_size(page),
        };
        self.blanking += 1;
        self.worker.send(command);
    }

    /// The worker made the blank page: insert it, unless its tab was closed meanwhile.
    pub(super) fn blank_ready(&mut self, tab: u64, at: usize, result: Result<Opened, String>) {
        self.blanking = self.blanking.saturating_sub(1);
        let opened = match result {
            Ok(opened) => opened,
            Err(error) => {
                self.tell(format!("Could not add a blank page. {error}"), true);
                return;
            }
        };
        let page = PageRef::new(opened.id, 0);
        self.sizes.insert(opened.id, opened.sizes);
        let inserted = self.tabs.iter().position(|t| t.id == tab).is_some_and(|index| {
            // Pages may have been deleted while the worker worked.
            let at = at.min(self.tabs[index].doc.len());
            self.edit_tab(index, &Edit::Insert { pages: vec![page], at })
        });
        if !inserted {
            self.release_unused_sources();
        }
    }
}
