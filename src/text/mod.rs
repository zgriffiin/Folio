//! A page's text: its characters in reading order, grouped into lines and paragraphs.
//!
//! Coordinates are points from the top-left corner of the page as shown before any extra
//! rotation (`PageRef::turns`). PDFium gives the characters in reading order and adds spaces
//! and line breaks of its own; those have no box.

mod breaks;
mod columns;
mod copy;
mod lines;
mod paragraphs;
mod running;
mod search;
mod select;
mod table;
pub mod turn;
mod waiting;

pub use copy::{PageSlice, copy_text};
pub use search::{Query, find_matches};
pub use select::{TextPos, TextSelection, Unit};
pub use waiting::{Spot, Waiting};

use eframe::egui::{Rect, Vec2};
use lines::{is_break, split_lines};
use paragraphs::ends_sentence;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub struct TextChar {
    pub ch: char,
    /// `Rect::NOTHING` for spaces and line breaks that PDFium added.
    pub rect: Rect,
    /// PDFium marks a hyphen that ends a line where a word was split.
    pub hyphen: bool,
}

impl TextChar {
    pub fn has_box(&self) -> bool {
        self.rect.is_positive()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// The characters of the line, including the line break after it.
    pub chars: Range<usize>,
    /// The union of the line's character boxes.
    pub rect: Rect,
    pub paragraph: usize,
    /// Clockwise quarter turns the line runs at, from the page's text (`PageText::turns`):
    /// 0, except for sideways text such as a stamp in the margin. The line's characters
    /// follow each other in that direction.
    pub turns: u8,
}

#[derive(Debug, Default)]
pub struct PageText {
    pub chars: Vec<TextChar>,
    pub lines: Vec<Line>,
    /// Clockwise quarter turns the text runs at on the page. Boxes are kept turned back so
    /// the text reads left to right; [`turn`] maps them to the page.
    pub turns: u8,
    /// The page size with the text upright.
    pub size: Vec2,
}

impl PageText {
    /// Builds the lines and paragraphs of a page of `page_size` points.
    pub fn new(mut chars: Vec<TextChar>, page_size: Vec2) -> Self {
        let turns = turn::text_turns(&chars);
        let size = turn::turned_size(page_size, turns);
        if turns != 0 {
            for c in chars.iter_mut().filter(|c| c.has_box()) {
                c.rect = turn::unturn_rect(c.rect, size, turns);
            }
        }
        let chars = breaks::drop_false_breaks(chars);
        let mut lines = split_lines(&chars);
        // PDFium lists the lines of turned text out of order: read them column by column.
        let chars = if turns == 0 {
            chars
        } else {
            let ordered = columns::reading_order(&chars, &lines);
            lines = split_lines(&ordered);
            ordered
        };
        paragraphs::assign_paragraphs(&chars, &mut lines);
        Self {
            chars,
            lines,
            turns,
            size,
        }
    }

    /// The line that holds character `i`.
    pub fn line_of(&self, i: usize) -> Option<usize> {
        self.lines.iter().position(|l| l.chars.contains(&i))
    }

    /// The characters of the paragraph that holds character `i`.
    pub fn paragraph_at(&self, i: usize) -> Range<usize> {
        let Some(line) = self.line_of(i) else {
            return i..i;
        };
        let paragraph = self.lines[line].paragraph;
        let mut of_paragraph = self.lines.iter().filter(|l| l.paragraph == paragraph);
        let first = of_paragraph.next().map_or(i, |l| l.chars.start);
        let last = of_paragraph
            .next_back()
            .map_or(self.lines[line].chars.end, |l| l.chars.end);
        first..last
    }
}

/// The letters a ligature stands for, such as "fi" for "ﬁ". Copy and search spell them out.
fn ligature(ch: char) -> Option<&'static str> {
    Some(match ch {
        'ﬀ' => "ff",
        'ﬁ' => "fi",
        'ﬂ' => "fl",
        'ﬃ' => "ffi",
        'ﬄ' => "ffl",
        'ﬅ' | 'ﬆ' => "st",
        _ => return None,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2};

    /// Lays out lines of text as boxes: one entry per line with its left edge, top, and font
    /// size. Each character is `0.5 * size` wide; PDFium-style spaces and line breaks have no box.
    pub fn page(lines: &[(f32, f32, f32, &str)]) -> PageText {
        let mut chars = Vec::new();
        for (n, &(left, top, size, text)) in lines.iter().enumerate() {
            let mut x = left;
            for ch in text.chars() {
                let rect = Rect::from_min_size(pos2(x, top), vec2(0.5 * size, 1.2 * size));
                chars.push(TextChar {
                    ch,
                    rect,
                    hyphen: false,
                });
                x += 0.5 * size;
            }
            if n + 1 < lines.len() {
                for ch in ['\r', '\n'] {
                    chars.push(TextChar {
                        ch,
                        rect: Rect::NOTHING,
                        hyphen: false,
                    });
                }
            }
        }
        PageText::new(chars, PAGE)
    }

    pub const PAGE: Vec2 = Vec2::new(612.0, 792.0);

    /// The page of `lines` turned `turns` clockwise quarter turns, with its lines listed in
    /// reverse, as PDFium lists the lines of turned text out of order.
    pub fn turned(lines: &[(f32, f32, f32, &str)], turns: u8) -> PageText {
        let mut chars = page(&lines.iter().rev().copied().collect::<Vec<_>>()).chars;
        for c in chars.iter_mut().filter(|c| c.has_box()) {
            c.rect = turn::turn_rect(c.rect, PAGE, turns);
        }
        PageText::new(chars, turn::turned_size(PAGE, turns))
    }

    /// A run of text turned `turns` quarter turns, starting at `(x, y)`, as PDFium reports a
    /// stamp in the margin: each box is 11 wide across the run and 5 long along it, and no
    /// line breaks come between the characters.
    pub fn sideways(x: f32, y: f32, turns: u8, text: &str) -> Vec<TextChar> {
        let step = if turns == 3 { -5.0 } else { 5.0 };
        let chars = text.chars().enumerate().map(|(i, ch)| {
            let along = y + step * i as f32;
            TextChar {
                ch,
                rect: Rect::from_two_pos(pos2(x, along), pos2(x + 11.0, along + step)),
                hyphen: false,
            }
        });
        chars.collect()
    }

    pub fn line_break() -> [TextChar; 2] {
        ['\r', '\n'].map(|ch| TextChar {
            ch,
            rect: Rect::NOTHING,
            hyphen: false,
        })
    }

    /// Copies all of a page, keeping its line breaks.
    pub fn copy_all(text: &PageText) -> String {
        copy_text(
            &[PageSlice {
                text,
                range: 0..text.chars.len(),
            }],
            false,
        )
    }
}
