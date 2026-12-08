//! A page's text: its characters in reading order, grouped into lines and paragraphs.
//!
//! Coordinates are points from the top-left corner of the page as shown before any extra
//! rotation (`PageRef::turns`). PDFium gives the characters in reading order and adds spaces
//! and line breaks of its own; those have no box.

mod columns;
mod copy;
mod select;
pub mod turn;

pub use copy::{PageSlice, copy_text};
pub use select::{TextPos, TextSelection, Unit};

use eframe::egui::{Rect, Vec2};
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
        let mut lines = split_lines(&chars);
        if turns != 0 {
            // PDFium lists the lines of turned text out of order: read them column by column.
            chars = columns::column_order(&lines)
                .into_iter()
                .flat_map(|i| chars[lines[i].chars.clone()].to_vec())
                .collect();
            lines = split_lines(&chars);
        }
        assign_paragraphs(&chars, &mut lines);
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

fn is_break(ch: char) -> bool {
    matches!(ch, '\r' | '\n')
}

/// True when a character box belongs on the line whose boxes span `line`: it shares most of
/// the line's height and does not jump back far to the left.
fn same_line(line: Rect, c: Rect) -> bool {
    let overlap = line.bottom().min(c.bottom()) - line.top().max(c.top());
    let height = line.height().min(c.height());
    overlap >= 0.5 * height && c.center().x > line.left() - 2.0 * line.height()
}

/// Splits the characters into lines, at PDFium's line breaks and where the text moves to
/// another line. Characters without a box join the line before them.
fn split_lines(chars: &[TextChar]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut rect = Rect::NOTHING;
    for (i, c) in chars.iter().enumerate() {
        if c.has_box() && rect.is_positive() && !same_line(rect, c.rect) {
            start = push_line(&mut lines, start..i, rect);
            rect = Rect::NOTHING;
        }
        if c.has_box() {
            rect = rect.union(c.rect);
        }
        if is_break(c.ch) {
            start = push_line(&mut lines, start..i + 1, rect);
            rect = Rect::NOTHING;
        }
    }
    push_line(&mut lines, start..chars.len(), rect);
    lines
}

/// Adds a line and returns where the next one starts. A run without boxes joins the line
/// before it, or the line after it at the start of the page.
fn push_line(lines: &mut Vec<Line>, chars: Range<usize>, rect: Rect) -> usize {
    if rect.is_positive() {
        let end = chars.end;
        lines.push(Line {
            chars,
            rect,
            paragraph: 0,
        });
        return end;
    }
    match lines.last_mut() {
        Some(last) => {
            last.chars.end = chars.end;
            chars.end
        }
        None => chars.start,
    }
}

/// The usual space between consecutive lines of the page, so double-spaced text is not taken
/// as one paragraph per line.
fn usual_gap(lines: &[Line]) -> f32 {
    let mut gaps: Vec<f32> = lines
        .windows(2)
        .map(|w| w[1].rect.top() - w[0].rect.bottom())
        .filter(|gap| *gap > -1.0)
        .collect();
    if gaps.is_empty() {
        return 0.0;
    }
    gaps.sort_by(f32::total_cmp);
    gaps[(gaps.len() - 1) / 2].max(0.0)
}

fn line_text(chars: &[TextChar], line: &Line) -> String {
    chars[line.chars.clone()].iter().map(|c| c.ch).collect()
}

/// A list item starts with a bullet, a dash, or a number or letter followed by "." or ")".
fn starts_list_item(text: &str) -> bool {
    let text = text.trim_start();
    let mut chars = text.chars();
    let Some(first) = chars.next() else { return false };
    if matches!(first, '•' | '◦' | '▪' | '‣' | '–' | '—' | '-' | '*' | '·') {
        return chars.next().is_some_and(char::is_whitespace);
    }
    let marker: String = text.chars().take_while(|c| c.is_alphanumeric()).collect();
    let after = text.chars().nth(marker.chars().count());
    (1..=3).contains(&marker.chars().count())
        && (marker.chars().all(|c| c.is_ascii_digit()) || marker.chars().count() == 1)
        && matches!(after, Some('.' | ')'))
}

fn ends_sentence(text: &str) -> bool {
    text.trim_end().ends_with(['.', '!', '?', ':', '"', '”', ')', ';'])
}

/// The paragraph being built while lines are grouped.
struct Block {
    left: f32,
    right: f32,
    list_item: bool,
}

/// Groups lines into paragraphs by spacing, size, alignment, list markers, and short last lines.
fn assign_paragraphs(chars: &[TextChar], lines: &mut [Line]) {
    let gap = usual_gap(lines);
    let mut paragraph = 0;
    let Some(first) = lines.first() else { return };
    let mut block = Block {
        left: first.rect.left(),
        right: first.rect.right(),
        list_item: starts_list_item(&line_text(chars, first)),
    };
    for i in 1..lines.len() {
        let (prev, cur) = (&lines[i - 1], &lines[i]);
        let cur_text = line_text(chars, cur);
        if starts_paragraph(&block, prev, cur, &line_text(chars, prev), &cur_text, gap) {
            paragraph += 1;
            block = Block {
                left: cur.rect.left(),
                right: cur.rect.right(),
                list_item: starts_list_item(&cur_text),
            };
        } else {
            block.left = block.left.min(cur.rect.left());
            block.right = block.right.max(cur.rect.right());
        }
        lines[i].paragraph = paragraph;
    }
}

fn starts_paragraph(block: &Block, prev: &Line, cur: &Line, prev_text: &str, cur_text: &str, gap: f32) -> bool {
    let (p, c) = (prev.rect, cur.rect);
    let height = p.height().max(c.height());
    let spaced = c.top() - p.bottom() > gap + 0.35 * height;
    let moved_up = c.top() < p.top();
    let apart = c.left() > p.right() || c.right() < p.left();
    let resized = (p.height() - c.height()).abs() > 0.2 * height;
    spaced
        || moved_up
        || apart
        || resized
        || starts_list_item(cur_text)
        || ends_short(block, p, c, prev_text)
        || (c.left() > p.left() + height && !block.list_item)
}

/// True when the previous line stops well short of the paragraph's width, so it ended the
/// paragraph: it ends a sentence, or it is very short.
fn ends_short(block: &Block, prev: Rect, cur: Rect, prev_text: &str) -> bool {
    let right = block.right.max(cur.right());
    let width = right - block.left.min(cur.left());
    let short = prev.right() < right - 0.15 * width;
    short && (ends_sentence(prev_text) || prev.width() < 0.6 * width)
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

    fn paragraphs(text: &PageText) -> Vec<usize> {
        text.lines.iter().map(|l| l.paragraph).collect()
    }

    const BODY: &str = "Lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod";

    /// A named page of lines, and the paragraph each line should be in.
    type Case = (&'static str, Vec<(f32, f32, f32, &'static str)>, Vec<usize>);

    #[test]
    fn groups_lines_into_paragraphs() {
        let cases: [Case; 8] = [
            (
                "lines close together are one paragraph",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 112.0, 10.0, BODY),
                    (50.0, 124.0, 10.0, "end."),
                ],
                vec![0, 0, 0],
            ),
            (
                "a larger gap starts a paragraph",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 112.0, 10.0, "end."),
                    (50.0, 136.0, 10.0, BODY),
                    (50.0, 148.0, 10.0, BODY),
                ],
                vec![0, 0, 1, 1],
            ),
            (
                "double-spaced lines stay one paragraph",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 124.0, 10.0, BODY),
                    (50.0, 148.0, 10.0, BODY),
                ],
                vec![0, 0, 0],
            ),
            (
                "a short line that ends a sentence ends the paragraph",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 112.0, 10.0, "short end."),
                    (50.0, 124.0, 10.0, BODY),
                ],
                vec![0, 0, 1],
            ),
            (
                "an indented first line starts a paragraph",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 112.0, 10.0, BODY),
                    (70.0, 124.0, 10.0, BODY),
                    (50.0, 136.0, 10.0, BODY),
                ],
                vec![0, 0, 1, 1],
            ),
            (
                "a heading in a larger size is its own paragraph",
                vec![
                    (50.0, 90.0, 16.0, "Introduction"),
                    (50.0, 112.0, 10.0, BODY),
                    (50.0, 124.0, 10.0, BODY),
                ],
                vec![0, 1, 1],
            ),
            (
                "list items with hanging indents",
                vec![
                    (50.0, 100.0, 10.0, "• First item that wraps onto"),
                    (70.0, 112.0, 10.0, "a second line"),
                    (50.0, 124.0, 10.0, "• Second item"),
                ],
                vec![0, 0, 1],
            ),
            (
                "text that moves up starts a new column",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 112.0, 10.0, BODY),
                    (450.0, 100.0, 10.0, BODY),
                ],
                vec![0, 0, 1],
            ),
        ];
        for (name, lines, expected) in cases {
            assert_eq!(paragraphs(&page(&lines)), expected, "{name}");
        }
    }

    #[test]
    fn splits_lines_by_position_even_without_line_breaks() {
        let mut chars = page(&[(50.0, 100.0, 10.0, "ab")]).chars;
        chars.extend(page(&[(50.0, 112.0, 10.0, "cd")]).chars);
        let text = PageText::new(chars, PAGE);
        let ranges: Vec<_> = text.lines.iter().map(|l| l.chars.clone()).collect();
        assert_eq!(ranges, vec![0..2, 2..4]);
    }

    #[test]
    fn line_breaks_belong_to_the_line_before_them() {
        let text = page(&[(50.0, 100.0, 10.0, "ab"), (50.0, 112.0, 10.0, "cd")]);
        let ranges: Vec<_> = text.lines.iter().map(|l| l.chars.clone()).collect();
        assert_eq!(ranges, vec![0..4, 4..6]);
        assert_eq!(text.paragraph_at(5), 0..6);
    }
}
