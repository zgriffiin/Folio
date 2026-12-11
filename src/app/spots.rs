//! The places to sign on the pages of the active tab. The worker reads them page by page, but
//! only while Fill & Sign is open, so a PDF that is only viewed does no such work.

use super::App;
use crate::doc::{PageRef, SourceId};
use crate::engine::{Spot, SpotKind};
use crate::text::turn::turn_rect;
use crate::worker::Command;
use eframe::egui::{Rect, Vec2, vec2};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The places to sign on a page of a source PDF.
#[derive(Default)]
pub struct SpotCache {
    /// `None` while the worker reads the page.
    pages: HashMap<(SourceId, u32), Option<Arc<Vec<Spot>>>>,
}

impl SpotCache {
    pub fn retain_sources(&mut self, used: &HashSet<SourceId>) {
        self.pages.retain(|(s, _), _| used.contains(s));
    }

    /// Gives the pages of `to`, a changed copy of `from`, the places read for `from`. A filled
    /// field or a mark moves none of them, so the places stay as the user saw them.
    pub fn carry(&mut self, from: SourceId, to: SourceId) {
        let carried: Vec<_> = self
            .pages
            .iter()
            .filter(|((s, _), _)| *s == from)
            .filter_map(|((_, i), spots)| Some(((to, *i), Some(spots.clone()?))))
            .collect();
        self.pages.extend(carried);
    }
}

/// A place to sign, on the page at `position` of the tab.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub position: usize,
    /// Points from the top-left corner of the page as shown, with its extra turns.
    pub rect: Rect,
    pub kind: SpotKind,
    /// A line to sign on, not a box to fill.
    pub line: bool,
    pub label: String,
}

/// The places to sign in a tab, in reading order: page by page, each from top to bottom.
#[derive(Default)]
pub struct Places {
    pub list: Vec<Place>,
    /// Some page has not been read yet.
    pub pending: bool,
}

/// The places on one page, turned as the page is shown and in reading order. `size` is the page
/// before extra turns.
fn page_places(position: usize, spots: &[Spot], size: Vec2, turns: u8) -> Vec<Place> {
    let mut places: Vec<Place> = spots
        .iter()
        .map(|s| Place {
            position,
            rect: turn_rect(s.rect, size, turns),
            kind: s.kind,
            line: s.line,
            label: s.label.clone(),
        })
        .collect();
    places.sort_by(|a, b| {
        a.rect
            .min
            .y
            .total_cmp(&b.rect.min.y)
            .then(a.rect.min.x.total_cmp(&b.rect.min.x))
    });
    places
}

/// The place after `last`, or the first; wraps at the end. `None` when there are no places.
pub fn next_index(len: usize, last: Option<usize>) -> Option<usize> {
    (len > 0).then(|| last.map_or(0, |i| (i + 1) % len))
}

impl App {
    /// Asks for the places of every page of the active tab that was not asked for yet. The first
    /// page is asked for last, so the worker, which takes the newest request first, reads it first.
    pub(crate) fn read_spots(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        for page in tab.doc.pages().iter().rev() {
            if let Entry::Vacant(entry) = self.signing.spots.pages.entry((page.source, page.index)) {
                entry.insert(None);
                self.worker.send(Command::Spots {
                    source: page.source,
                    index: page.index,
                });
            }
        }
    }

    pub(super) fn spots_read(&mut self, source: SourceId, index: u32, result: Result<Vec<Spot>, String>) {
        // The page's source may be let go while the worker reads it.
        if self.sizes.contains_key(&source) {
            // A page whose places cannot be read has none.
            let spots = Arc::new(result.unwrap_or_default());
            self.signing.spots.pages.insert((source, index), Some(spots));
        }
    }

    /// The places to sign in the active tab, from the pages read so far.
    pub(crate) fn find_places(&self) -> Places {
        let mut places = Places::default();
        let Some(tab) = self.tab() else { return places };
        for (position, &page) in tab.doc.pages().iter().enumerate() {
            let Some(Some(spots)) = self.signing.spots.pages.get(&(page.source, page.index)) else {
                places.pending = true;
                continue;
            };
            let size = self.page_size(PageRef { turns: 0, ..page });
            places
                .list
                .extend(page_places(position, spots, vec2(size.width, size.height), page.turns));
        }
        places
    }

    pub(super) fn retain_spot_sources(&mut self, used: &HashSet<SourceId>) {
        self.signing.spots.retain_sources(used);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    fn spot(x: f32, y: f32, label: &str) -> Spot {
        Spot {
            kind: SpotKind::Signature,
            rect: Rect::from_min_size(pos2(x, y), vec2(100.0, 20.0)),
            line: true,
            label: label.into(),
        }
    }

    #[test]
    fn places_are_in_reading_order_as_the_page_is_shown() {
        let spots = [
            spot(300.0, 50.0, "right"),
            spot(50.0, 50.0, "left"),
            spot(50.0, 10.0, "top"),
        ];
        let size = vec2(400.0, 600.0);
        // (extra turns, labels in order)
        let cases = [
            (0, ["top", "left", "right"]),
            // Turned once clockwise, the page's top is at the right and its left is at the top:
            // "left" and "top" share a row, "top" being further right, and "right" is lowest.
            (1, ["left", "top", "right"]),
        ];
        for (turns, expected) in cases {
            let labels: Vec<_> = page_places(0, &spots, size, turns)
                .into_iter()
                .map(|p| p.label)
                .collect();
            assert_eq!(labels, expected, "turns {turns}");
        }
    }

    #[test]
    fn the_next_place_follows_the_last_one_and_wraps() {
        // (how many, last one visited, the next)
        let cases = [
            (0, None, None),
            (3, None, Some(0)),
            (3, Some(0), Some(1)),
            (3, Some(2), Some(0)),
            (1, Some(0), Some(0)),
        ];
        for (len, last, expected) in cases {
            assert_eq!(next_index(len, last), expected, "{len} {last:?}");
        }
    }
}
