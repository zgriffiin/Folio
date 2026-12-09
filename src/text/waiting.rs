//! A press or a drag on a page whose text is not read yet.
//!
//! Text is read in the background, so a press can land on a page before its text is there. The
//! press is kept as a place on the page, and turned into a caret when the text arrives.

use super::{TextPos, TextSelection, Unit};
use eframe::egui::Vec2;

/// A place on a page, and what a press there selects.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// The page's position in the document.
    pub page: usize,
    /// The place as a share of the page's width and height, so it holds when the view scrolls
    /// or zooms before the text arrives.
    pub at: Vec2,
    pub unit: Unit,
}

/// The parts of a selection that wait for text: where the press was, and where the pointer
/// is now. `None` for a part that is settled, or not there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Waiting {
    pub anchor: Option<Spot>,
    pub focus: Option<Spot>,
}

impl Waiting {
    pub fn is_empty(&self) -> bool {
        self.anchor.is_none() && self.focus.is_none()
    }

    /// Settles the parts whose text is read, in `selection`. `resolve` gives the carets a spot
    /// selects, or `None` while its text is unread. The press comes first: the pointer's place
    /// grows the selection from it.
    pub fn settle(
        &mut self,
        selection: &mut TextSelection,
        mut resolve: impl FnMut(&Spot) -> Option<(TextPos, TextPos)>,
    ) {
        if let Some(anchor) = self.anchor
            && let Some(carets) = resolve(&anchor)
        {
            *selection = TextSelection::new(anchor.unit, carets);
            self.anchor = None;
        }
        if self.anchor.is_none()
            && let Some(focus) = self.focus
            && let Some(carets) = resolve(&focus)
        {
            selection.extend_to(carets);
            self.focus = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;

    fn spot(page: usize, unit: Unit) -> Spot {
        Spot {
            page,
            at: vec2(0.5, 0.5),
            unit,
        }
    }

    /// The carets of a spot on a page whose text is read: the word `10..15` of that page.
    fn word(page: usize) -> (TextPos, TextPos) {
        (TextPos { page, caret: 10 }, TextPos { page, caret: 15 })
    }

    #[test]
    fn settles_the_press_and_the_drag_as_their_pages_are_read() {
        let empty = TextSelection::new(
            Unit::Char,
            (TextPos { page: 0, caret: 0 }, TextPos { page: 0, caret: 0 }),
        );
        // (name, read pages, press, pointer, what is left waiting, selected after)
        type Case = (&'static str, &'static [usize], Option<usize>, Option<usize>, bool, bool);
        let cases: [Case; 6] = [
            ("nothing read yet", &[], Some(0), Some(1), true, false),
            ("the press page read", &[0], Some(0), Some(1), true, true),
            ("both pages read", &[0, 1], Some(0), Some(1), false, true),
            ("only the press, no drag", &[0], Some(0), None, false, true),
            ("the pointer's page read first", &[1], Some(0), Some(1), true, false),
            ("a shift-click, press settled", &[1], None, Some(1), false, true),
        ];
        for (name, read, press, pointer, waits, selected) in cases {
            let mut selection = empty.clone();
            let mut waiting = Waiting {
                anchor: press.map(|p| spot(p, Unit::Word)),
                focus: pointer.map(|p| spot(p, Unit::Word)),
            };
            waiting.settle(&mut selection, |s| read.contains(&s.page).then(|| word(s.page)));
            assert_eq!(!waiting.is_empty(), waits, "{name}: waiting");
            assert_eq!(!selection.is_empty(), selected, "{name}: selected");
        }
    }

    #[test]
    fn the_drag_grows_from_the_press() {
        let mut selection = TextSelection::new(
            Unit::Char,
            (TextPos { page: 0, caret: 0 }, TextPos { page: 0, caret: 0 }),
        );
        let mut waiting = Waiting {
            anchor: Some(spot(0, Unit::Word)),
            focus: Some(spot(2, Unit::Word)),
        };
        waiting.settle(&mut selection, |s| Some(word(s.page)));
        assert_eq!(selection.start, TextPos { page: 0, caret: 10 });
        assert_eq!(selection.end, TextPos { page: 2, caret: 15 });
        assert_eq!(selection.unit, Unit::Word);
    }
}
