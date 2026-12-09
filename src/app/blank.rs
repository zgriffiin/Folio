//! Inserting a blank page next to the selected pages.
//!
//! The worker makes a one-page PDF of the right size; when it is ready, the page goes into the
//! document with `Edit::Insert`, so undo works like for any other change.

use super::App;
use crate::doc::{Edit, PageRef};
use crate::engine::Opened;
use crate::worker::{Command, Placement};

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
            place: Placement {
                source: page.source,
                index: page.index,
                position: index,
                after,
            },
            size: self.page_size(page),
        };
        self.blanking += 1;
        self.worker.send(command);
    }

    /// The worker made the blank page: insert it next to the page it was meant for, unless its
    /// tab was closed, or that page is gone or shows more than once now.
    pub(super) fn blank_ready(&mut self, tab: u64, place: Placement, result: Result<Opened, String>) {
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
        if let Some(index) = self.tabs.iter().position(|t| t.id == tab) {
            match position_for(self.tabs[index].doc.pages(), place) {
                Some(at) => {
                    self.edit_tab(index, &Edit::Insert { pages: vec![page], at });
                }
                None => self.tell(
                    "The page for the blank page changed meanwhile. No blank page was added.",
                    true,
                ),
            }
        }
        self.release_unused_sources();
    }
}

/// Where a blank page goes in `pages`: next to the page it was meant for. That is the page still
/// at its old position, or else the only copy of it.
fn position_for(pages: &[PageRef], place: Placement) -> Option<usize> {
    let is_it = |p: &PageRef| p.source == place.source && p.index == place.index;
    let index = if pages.get(place.position).is_some_and(is_it) {
        place.position
    } else {
        let mut found = pages.iter().enumerate().filter(|(_, p)| is_it(p));
        let (index, _) = found.next()?;
        found.next().is_none().then_some(index)?
    };
    Some(index + usize::from(place.after))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_page_goes_next_to_its_page_wherever_that_page_is_now() {
        let page = |source, index| PageRef::new(source, index);
        let mut turned = page(1, 1);
        turned.turns = 1;
        // Page (1, 1) was selected at position 1.
        let place = |after| Placement {
            source: 1,
            index: 1,
            position: 1,
            after,
        };
        // (pages now, after, where the blank page goes)
        let cases = [
            (vec![page(1, 0), page(1, 1), page(1, 2)], true, Some(2)),
            (vec![page(1, 0), page(1, 1), page(1, 2)], false, Some(1)),
            // Pages moved or were deleted before it.
            (vec![page(1, 2), page(1, 1)], true, Some(2)),
            (vec![page(1, 1)], false, Some(0)),
            // The page was turned meanwhile: still the same page.
            (vec![page(1, 0), turned], true, Some(2)),
            // The page is gone.
            (vec![page(1, 0), page(1, 2)], true, None),
            // Two copies: the one still where it was selected.
            (vec![page(1, 0), page(1, 1), page(1, 1)], true, Some(2)),
            (vec![page(1, 0), page(1, 1), page(1, 1)], false, Some(1)),
            // Two copies, and neither is where it was selected: which one is unknown.
            (vec![page(1, 1), page(2, 0), page(1, 1)], true, None),
        ];
        for (pages, after, expected) in cases {
            assert_eq!(position_for(&pages, place(after)), expected, "{pages:?} {after}");
        }
    }
}
