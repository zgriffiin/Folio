//! Which places to sign already hold a mark.
//!
//! A place is found again in every changed copy of its source PDF by its page and box, so each
//! place keeps the set of sources whose page has its mark. A place is signed when the page in the
//! document now comes from a source in the set. Undo puts an older source back, so the place is
//! unsigned again; redo makes it signed.

use crate::doc::SourceId;
use eframe::egui::Rect;
use std::collections::{HashMap, HashSet};

/// A place to sign, as the same in every copy of its source: the page's index and the box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlaceKey {
    index: u32,
    /// The box in tenths of a point, before the page's extra turns.
    rect: [i32; 4],
}

impl PlaceKey {
    pub fn new(index: u32, rect: Rect) -> Self {
        let tenths = |v: f32| (v * 10.0).round() as i32;
        Self {
            index,
            rect: [
                tenths(rect.min.x),
                tenths(rect.min.y),
                tenths(rect.max.x),
                tenths(rect.max.y),
            ],
        }
    }
}

/// The sources that hold the mark of each place, by tab.
#[derive(Default)]
pub struct Signed(HashMap<(u64, PlaceKey), HashSet<SourceId>>);

impl Signed {
    pub fn is_signed(&self, tab: u64, place: PlaceKey, source: SourceId) -> bool {
        self.0.get(&(tab, place)).is_some_and(|s| s.contains(&source))
    }

    /// The tab's pages now come from `to` instead of `from`, a copy of it; when the copy was made
    /// to put a mark in `stamped`, `to` holds that mark. A copy of a signed source is signed.
    pub fn swapped(&mut self, tab: u64, from: SourceId, to: SourceId, stamped: Option<PlaceKey>) {
        for ((t, _), sources) in &mut self.0 {
            if *t == tab && sources.contains(&from) {
                sources.insert(to);
            }
        }
        if let Some(place) = stamped {
            self.0.entry((tab, place)).or_default().insert(to);
        }
    }

    /// Forgets sources that no tab can reach any more, and the places left with none.
    pub fn retain_sources(&mut self, used: &HashSet<SourceId>) {
        self.0.retain(|_, sources| {
            sources.retain(|s| used.contains(s));
            !sources.is_empty()
        });
    }

    pub fn close_tab(&mut self, tab: u64) {
        self.0.retain(|(t, _), _| *t != tab);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2};

    const TAB: u64 = 1;

    type Step = (SourceId, SourceId, Option<u32>);

    fn key(index: u32) -> PlaceKey {
        PlaceKey::new(index, Rect::from_min_size(pos2(72.0, 100.0), vec2(120.0, 30.0)))
    }

    #[test]
    fn a_place_is_signed_while_the_page_comes_from_a_source_with_its_mark() {
        // Sources: 1 is the file; 2 has the first place signed; 3 has a field filled in over 2;
        // 4 has the second place signed over 3; 5 has a field filled in over the file. A step is
        // `(from, to, index of the page whose place the copy signs)`. Undo and redo change only
        // which source the page comes from.
        let first: &[Step] = &[(1, 2, Some(0))];
        let filled: &[Step] = &[(1, 2, Some(0)), (2, 3, None)];
        let both: &[Step] = &[(1, 2, Some(0)), (2, 3, None), (3, 4, Some(1))];
        // (steps, source the page comes from, place 0 signed, place 1 signed)
        let cases: &[(&[Step], SourceId, bool, bool)] = &[
            (&[], 1, false, false),
            (first, 2, true, false),
            // A later fill: a copy of a signed source is signed.
            (filled, 3, true, false),
            // Undo of the fill, then of the signing, then redo of the signing.
            (filled, 2, true, false),
            (filled, 1, false, false),
            (first, 2, true, false),
            // A second place signed over the copy; undo of that one leaves the first.
            (both, 4, true, true),
            (both, 3, true, false),
            // A fill on the file, which holds no mark, is not signed.
            (&[(1, 5, None), (1, 2, Some(0))], 5, false, false),
        ];
        for (n, (steps, shown, first, second)) in cases.iter().enumerate() {
            let mut signed = Signed::default();
            for &(from, to, stamped) in *steps {
                signed.swapped(TAB, from, to, stamped.map(key));
            }
            assert_eq!(signed.is_signed(TAB, key(0), *shown), *first, "case {n}: first");
            assert_eq!(signed.is_signed(TAB, key(1), *shown), *second, "case {n}: second");
            assert!(!signed.is_signed(TAB + 1, key(0), *shown), "case {n}: another tab");
        }
    }

    #[test]
    fn forgetting_unused_sources_and_closed_tabs_leaves_the_rest() {
        let mut signed = Signed::default();
        signed.swapped(TAB, 1, 2, Some(key(0)));
        signed.swapped(TAB, 2, 3, None);
        signed.swapped(TAB + 1, 7, 8, Some(key(0)));
        signed.retain_sources(&HashSet::from([3, 8]));
        assert!(!signed.is_signed(TAB, key(0), 2) && signed.is_signed(TAB, key(0), 3));
        signed.close_tab(TAB);
        assert!(!signed.is_signed(TAB, key(0), 3) && signed.is_signed(TAB + 1, key(0), 8));
    }
}
