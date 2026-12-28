//! Highlights, sticky notes and ink on a page: reading, adding, changing and deleting them.
//!
//! They are standard PDF annotations, so other PDF programs show them too, and markups made in
//! those can be read, changed and deleted here. Like filling a field, a change makes a changed
//! copy of the source PDF.
//!
//! Places are in points from the top-left corner of the page as shown, before extra turns.

mod draw;
mod read;

use super::text::ToShown;
use super::{Library, Opened, describe, objects};
use crate::doc::{PageRef, SourceId};
use eframe::egui::{Pos2, Rect, Vec2, vec2};

/// The colors of markups, as red, green and blue.
pub const HIGHLIGHT: [u8; 3] = [255, 221, 51];
pub const INK: [u8; 3] = [214, 40, 40];
pub const NOTE: [u8; 3] = [255, 209, 26];
/// The width of an ink line, in points.
pub const INK_WIDTH: f32 = 2.0;
/// The side of a note's icon, in points.
pub const NOTE_SIDE: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkupKind {
    Highlight,
    Note,
    Ink,
}

/// Where a markup is.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// The boxes of the text, one for each line.
    Highlight(Vec<Rect>),
    /// The middle of the icon, which is upright on a page shown with `turns` extra turns.
    Note { at: Pos2, turns: u8 },
    /// The lines drawn.
    Ink(Vec<Vec<Pos2>>),
}

/// A markup to add to page `index`, with its comment.
#[derive(Clone, Debug, PartialEq)]
pub struct NewMarkup {
    pub index: u32,
    pub shape: Shape,
    pub text: String,
}

/// A change to the markups of a source PDF. `annot` is the markup's place in the page's list.
#[derive(Clone, Debug, PartialEq)]
pub enum MarkupChange {
    Add(Vec<NewMarkup>),
    SetText {
        index: u32,
        annot: u32,
        text: String,
    },
    /// Deletes the markup and the replies to it.
    Delete {
        index: u32,
        annot: u32,
    },
}

/// A markup on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Markup {
    /// Its position in the page's list of annotations.
    pub annot: u32,
    pub kind: MarkupKind,
    pub rect: Rect,
    /// The boxes of a highlight, or the lines of ink.
    pub parts: Vec<Vec<Pos2>>,
    /// The comment; empty when it has none.
    pub text: String,
}

impl Markup {
    /// Whether `p` is on the markup, or within `slack` of it. Ink counts only near its lines, so
    /// what a drawn circle surrounds can still be clicked.
    pub fn hit(&self, p: Pos2, slack: f32) -> bool {
        if !self.rect.expand(slack).contains(p) {
            return false;
        }
        match self.kind {
            _ if self.parts.is_empty() => true,
            MarkupKind::Note => true,
            MarkupKind::Highlight => self
                .parts
                .iter()
                .any(|b| Rect::from_points(b).expand(slack).contains(p)),
            MarkupKind::Ink => self.parts.iter().any(|line| near(line, p, slack)),
        }
    }
}

/// Whether `p` is within `slack` of `line`.
fn near(line: &[Pos2], p: Pos2, slack: f32) -> bool {
    let to_segment = |a: Pos2, b: Pos2| {
        let along = b - a;
        let t = ((p - a).dot(along) / along.length_sq().max(1e-6)).clamp(0.0, 1.0);
        p.distance(a + along * t)
    };
    match line {
        [only] => only.distance(p) <= slack,
        _ => line.windows(2).any(|s| to_segment(s[0], s[1]) <= slack),
    }
}

impl Library {
    /// A copy of source `source` with the markups changed, loaded as a new source.
    pub(super) fn change_markups(&mut self, source: SourceId, change: &MarkupChange) -> Result<Opened, String> {
        let doc = self.source(source)?;
        let count = doc.pages().len() as usize;
        let edit = match change {
            MarkupChange::Add(list) => objects::MarkupEdit::Add(self.drawn(source, list)?),
            MarkupChange::SetText { index, annot, text } => objects::MarkupEdit::SetText {
                page: *index,
                annot: *annot,
                text,
            },
            MarkupChange::Delete { index, annot } => objects::MarkupEdit::Delete {
                page: *index,
                annot: *annot,
            },
        };
        let bytes = doc.save_to_bytes().map_err(|e| describe(&e))?;
        self.open_bytes(objects::change_markups(&bytes, edit, count)?)
    }

    /// The annotations for `list`, in the space of their pages.
    fn drawn(&self, source: SourceId, list: &[NewMarkup]) -> Result<Vec<objects::NewAnnotation>, String> {
        list.iter()
            .map(|new| {
                let page = self.pdf_page(PageRef::new(source, new.index))?;
                let size: Vec2 = vec2(page.width().value, page.height().value);
                Ok(draw::annotation(new, &ToShown::of(&page)?, size))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn a_click_hits_the_boxes_of_a_highlight_and_the_lines_of_ink() {
        let corners = |x0: f32, y0: f32, x1: f32, y1: f32| vec![pos2(x0, y0), pos2(x1, y1)];
        let markup = |kind, parts: Vec<Vec<Pos2>>| Markup {
            annot: 0,
            kind,
            rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0)),
            parts,
            text: String::new(),
        };
        let two_lines = vec![corners(50.0, 0.0, 100.0, 20.0), corners(0.0, 80.0, 40.0, 100.0)];
        let square = vec![vec![
            pos2(0.0, 0.0),
            pos2(100.0, 0.0),
            pos2(100.0, 100.0),
            pos2(0.0, 100.0),
        ]];
        let cases = [
            (MarkupKind::Highlight, two_lines.clone(), (60.0, 10.0), true),
            (MarkupKind::Highlight, two_lines, (10.0, 10.0), false),
            (MarkupKind::Ink, square.clone(), (50.0, 2.0), true),
            (MarkupKind::Ink, square, (50.0, 50.0), false),
            (MarkupKind::Ink, vec![vec![pos2(5.0, 5.0)]], (6.0, 6.0), true),
            // Ink of another program, without lines that can be read.
            (MarkupKind::Ink, vec![], (50.0, 50.0), true),
            (MarkupKind::Note, vec![], (50.0, 50.0), true),
            (MarkupKind::Note, vec![], (150.0, 50.0), false),
        ];
        for (kind, parts, (x, y), expected) in cases {
            assert_eq!(
                markup(kind, parts).hit(pos2(x, y), 3.0),
                expected,
                "{kind:?} at {x}, {y}"
            );
        }
    }
}
