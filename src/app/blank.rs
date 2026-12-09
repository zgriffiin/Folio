//! Inserting a blank page next to the selected pages.
//!
//! The worker makes a one-page PDF of the right size; when it is ready, the page goes into the
//! document with `Edit::Insert`, so undo works like for any other change.

use super::App;
use super::tabs::apply_edit;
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
                list: fingerprint(tab.doc.pages()),
                after,
            },
            size: self.page_size(page),
            ticket: None,
        };
        self.blanking += 1;
        self.worker.send(command);
    }

    /// The worker made the blank page: insert it next to the page it was meant for, unless its
    /// tab was closed, that page is gone or shows more than once now, or the assistant's request
    /// that asked for it (with `ticket`) was stopped.
    pub(super) fn blank_ready(
        &mut self,
        tab: u64,
        (place, ticket): (Placement, Option<u64>),
        result: Result<Opened, String>,
    ) {
        self.blanking = self.blanking.saturating_sub(1);
        if ticket.is_some_and(|t| !self.blank_wanted(t)) {
            // Known to `sizes`, the unused blank PDF is closed with the other unused sources.
            if let Ok(opened) = result {
                self.sizes.insert(opened.id, opened.sizes);
            }
            return self.release_unused_sources();
        }
        let before = self.revision(tab).unwrap_or_default();
        let outcome = self.insert_blank_page(tab, place, result);
        if let Err(error) = &outcome {
            self.tell(error.clone(), true);
        }
        if let Some(ticket) = ticket {
            self.blank_answered(tab, (ticket, before), &outcome);
        }
        self.release_unused_sources();
    }

    fn insert_blank_page(&mut self, tab: u64, place: Placement, result: Result<Opened, String>) -> Result<(), String> {
        let opened = result.map_err(|error| format!("Could not add a blank page. {error}"))?;
        let page = PageRef::new(opened.id, 0);
        self.sizes.insert(opened.id, opened.sizes);
        let Some(index) = self.tabs.iter().position(|t| t.id == tab) else {
            return Ok(());
        };
        let at = position_for(self.tabs[index].doc.pages(), place)
            .ok_or("The page for the blank page changed meanwhile. No blank page was added.")?;
        apply_edit(&mut self.tabs[index], &Edit::Insert { pages: vec![page], at }).map_err(|e| e.to_string())
    }
}

/// Which pages are in the list, in order, with their turns, which tell copies apart.
pub(super) fn fingerprint(pages: &[PageRef]) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    pages.hash(&mut hasher);
    hasher.finish()
}

/// Where a blank page goes in `pages`: next to the page it was meant for. While the list is the
/// same, that is the page at its old position; after a change, the only copy of it.
fn position_for(pages: &[PageRef], place: Placement) -> Option<usize> {
    let is_it = |p: &PageRef| p.source == place.source && p.index == place.index;
    let unchanged = fingerprint(pages) == place.list;
    let index = if unchanged && pages.get(place.position).is_some_and(is_it) {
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
        let one = vec![page(1, 0), page(1, 1), page(1, 2)];
        let copies = vec![page(1, 0), page(1, 1), page(1, 1), page(1, 1)];
        let turned_copies = vec![page(1, 0), page(1, 1), turned];
        // Page (1, 1) was selected at position 1 of the list `before`.
        let place = |before: &[PageRef], after| Placement {
            source: 1,
            index: 1,
            position: 1,
            list: fingerprint(before),
            after,
        };
        // (pages before, pages now, after, where the blank page goes)
        let cases = [
            (&one, vec![page(1, 0), page(1, 1), page(1, 2)], true, Some(2)),
            (&one, vec![page(1, 0), page(1, 1), page(1, 2)], false, Some(1)),
            // Pages moved or were deleted before it.
            (&one, vec![page(1, 2), page(1, 1)], true, Some(2)),
            (&one, vec![page(1, 1)], false, Some(0)),
            // The page was turned meanwhile: still the same page.
            (&one, vec![page(1, 0), turned, page(1, 2)], true, Some(2)),
            // The page is gone.
            (&one, vec![page(1, 0), page(1, 2)], true, None),
            // Copies, and nothing changed: the selected copy.
            (&copies, copies.clone(), true, Some(2)),
            (&copies, copies.clone(), false, Some(1)),
            // The selected copy was deleted, and another slid into its place.
            (&copies, vec![page(1, 0), page(1, 1), page(1, 1)], true, None),
            // Copies with different turns swapped places: which one was selected is unknown.
            (&turned_copies, vec![page(1, 0), turned, page(1, 1)], true, None),
            // Copies moved: which one was selected is unknown.
            (&one, vec![page(1, 1), page(2, 0), page(1, 1)], true, None),
        ];
        for (before, pages, after, expected) in cases {
            let got = position_for(&pages, place(before, after));
            assert_eq!(got, expected, "{before:?} -> {pages:?} {after}");
        }
    }
}
