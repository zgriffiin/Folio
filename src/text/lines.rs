//! Splitting a page's characters into lines. Each line keeps the direction its own text runs
//! in, so sideways text on an upright page (a stamp in the margin) is one line too.

use super::{Line, TextChar, turn};
use eframe::egui::Rect;
use std::ops::Range;

pub(super) fn is_break(ch: char) -> bool {
    matches!(ch, '\r' | '\n')
}

/// True when a character box belongs on the line whose boxes span `line`: it shares most of
/// the line's height and does not jump back far to the left.
pub(super) fn same_line(line: Rect, c: Rect) -> bool {
    let overlap = line.bottom().min(c.bottom()) - line.top().max(c.top());
    let height = line.height().min(c.height());
    overlap >= 0.5 * height && c.center().x > line.left() - 2.0 * line.height()
}

/// The direction, in quarter turns from the page's text, in which `c` continues the line of
/// boxes `line`. A line of one character continues upright if it can, and else in the
/// direction where `c` comes right after it.
fn continues(line: Rect, turns: Option<u8>, c: Rect) -> Option<u8> {
    match turns {
        Some(t) => same_line(turn::upright_rect(line, t), turn::upright_rect(c, t)).then_some(t),
        None if same_line(line, c) => Some(0),
        None => (1..4).find(|&t| comes_after(line, c, t)),
    }
}

/// True when `c` comes right after the character `first` in a line that runs at `turns`.
fn comes_after(first: Rect, c: Rect, turns: u8) -> bool {
    let (a, b) = (turn::upright_rect(first, turns), turn::upright_rect(c, turns));
    same_line(a, b) && b.center().x > a.center().x && b.left() - a.right() <= 0.5 * a.height()
}

/// The lines found so far, and the one being built.
struct Lines {
    lines: Vec<Line>,
    start: usize,
    rect: Rect,
    turns: Option<u8>,
}

impl Lines {
    fn add(&mut self, i: usize, c: &TextChar) {
        if c.has_box() {
            if self.rect.is_positive() {
                match continues(self.rect, self.turns, c.rect) {
                    Some(t) => self.turns = Some(t),
                    None => self.close(i),
                }
            }
            self.rect = self.rect.union(c.rect);
        }
        if is_break(c.ch) {
            self.close(i + 1);
        }
    }

    /// Ends the line being built before character `end`.
    fn close(&mut self, end: usize) {
        let turns = self.turns.unwrap_or(0);
        self.start = push_line(&mut self.lines, self.start..end, self.rect, turns);
        self.rect = Rect::NOTHING;
        self.turns = None;
    }
}

/// Splits the characters into lines, at PDFium's line breaks and where the text moves to
/// another line. Characters without a box join the line before them.
pub(super) fn split_lines(chars: &[TextChar]) -> Vec<Line> {
    let mut lines = Lines {
        lines: Vec::new(),
        start: 0,
        rect: Rect::NOTHING,
        turns: None,
    };
    for (i, c) in chars.iter().enumerate() {
        lines.add(i, c);
    }
    lines.close(chars.len());
    lines.lines
}

/// Adds a line and returns where the next one starts. A run without boxes joins the line
/// before it, or the line after it at the start of the page.
fn push_line(lines: &mut Vec<Line>, chars: Range<usize>, rect: Rect, turns: u8) -> usize {
    if rect.is_positive() {
        let end = chars.end;
        lines.push(Line {
            chars,
            rect,
            paragraph: 0,
            turns,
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

#[cfg(test)]
mod tests {
    use super::super::PageText;
    use super::super::tests::{PAGE, copy_all, line_break, page, sideways};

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

    #[test]
    fn reads_sideways_text_on_an_upright_page_as_one_line() {
        let body = |top: f32, text: &str| page(&[(72.0, top, 10.0, text)]).chars;
        for turns in [1, 3] {
            let mut chars = body(100.0, "The first line of the body text");
            chars.extend(line_break());
            chars.extend(sideways(21.0, 500.0, turns, "arXiv:2401.00001v1 [cs.CL]"));
            chars.extend(line_break());
            chars.extend(body(112.0, "The second line of the body text"));
            let text = PageText::new(chars, PAGE);
            assert_eq!(text.turns, 0, "turns {turns}");
            assert_eq!(
                copy_all(&text),
                "The first line of the body text\narXiv:2401.00001v1 [cs.CL]\nThe second line of the body text",
                "turns {turns}"
            );
        }
    }
}
