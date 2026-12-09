//! Finding text under the pointer, and the selection: a range between two caret positions
//! that may span pages.

use super::{Line, PageText, turn};
use eframe::egui::{Pos2, Rect, pos2};
use std::ops::Range;

/// A caret position: before character `caret` of the page at `page` in the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextPos {
    pub page: usize,
    pub caret: usize,
}

/// What a selection grows by while the pointer drags: set by single, double, or triple click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Char,
    Word,
    Paragraph,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextSelection {
    pub unit: Unit,
    /// The caret, word, or paragraph where the selection started.
    anchor: (TextPos, TextPos),
    pub start: TextPos,
    pub end: TextPos,
}

impl TextSelection {
    pub fn new(unit: Unit, anchor: (TextPos, TextPos)) -> Self {
        Self {
            unit,
            anchor,
            start: anchor.0,
            end: anchor.1,
        }
    }

    /// Grows the selection from its anchor to `focus`: the unit under the pointer.
    pub fn extend_to(&mut self, focus: (TextPos, TextPos)) {
        if focus.0 >= self.anchor.0 {
            self.start = self.anchor.0;
            self.end = self.anchor.1.max(focus.1);
        } else {
            self.start = focus.0;
            self.end = self.anchor.1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }

    /// The selected characters of `page`, which has `len` characters.
    pub fn on_page(&self, page: usize, len: usize) -> Option<Range<usize>> {
        if self.is_empty() || page < self.start.page || page > self.end.page {
            return None;
        }
        let from = if page == self.start.page { self.start.caret } else { 0 };
        let to = if page == self.end.page { self.end.caret } else { len };
        let range = from.min(len)..to.min(len);
        (!range.is_empty()).then_some(range)
    }
}

#[derive(PartialEq)]
enum Class {
    Word,
    Space,
    Other,
}

fn class(ch: char) -> Class {
    if ch.is_alphanumeric() || ch == '_' {
        Class::Word
    } else if ch.is_whitespace() {
        Class::Space
    } else {
        Class::Other
    }
}

impl PageText {
    /// The line nearest to `p`. Vertical distance counts double, so a point between lines
    /// picks the closer one, and a point beside two columns picks the nearer column.
    fn nearest_line(&self, p: Pos2) -> Option<usize> {
        let distance = |r: Rect| {
            let dx = (r.left() - p.x).max(p.x - r.right()).max(0.0);
            let dy = (r.top() - p.y).max(p.y - r.bottom()).max(0.0);
            dx * dx + 4.0 * dy * dy
        };
        (0..self.lines.len()).min_by(|&a, &b| distance(self.lines[a].rect).total_cmp(&distance(self.lines[b].rect)))
    }

    /// The characters with a box on line `line`.
    fn boxed(&self, line: usize) -> impl Iterator<Item = usize> + '_ {
        self.lines[line].chars.clone().filter(|&i| self.chars[i].has_box())
    }

    /// How far along line `line` the point `p` is, in the direction its text runs.
    fn along(&self, line: usize, p: Pos2) -> f32 {
        turn::upright(p, self.lines[line].turns).x
    }

    /// The caret position nearest to `p`.
    pub fn caret_at(&self, p: Pos2) -> usize {
        let Some(line) = self.nearest_line(p) else {
            return 0;
        };
        let at = self.along(line, p);
        let mut end = self.lines[line].chars.start;
        for i in self.boxed(line) {
            if self.along(line, self.chars[i].rect.center()) > at {
                return i;
            }
            end = i + 1;
        }
        end
    }

    /// The character under or nearest to `p`, on the nearest line.
    pub fn char_at(&self, p: Pos2) -> Option<usize> {
        let line = self.nearest_line(p)?;
        let at = self.along(line, p);
        self.boxed(line).min_by(|&a, &b| {
            let d = |i: usize| (self.along(line, self.chars[i].rect.center()) - at).abs();
            d(a).total_cmp(&d(b))
        })
    }

    /// True when `p` is over a line of text, so the pointer shows a text cursor.
    pub fn is_over_text(&self, p: Pos2) -> bool {
        self.lines.iter().any(|l| l.rect.contains(p))
    }

    /// The word, run of spaces, or single symbol around character `i`. Apostrophes inside
    /// words, and points and commas inside numbers, are part of the word.
    pub fn word_at(&self, i: usize) -> Range<usize> {
        let Some(c) = self.chars.get(i) else {
            return i..i;
        };
        match class(c.ch) {
            Class::Other => i..i + 1,
            Class::Space => self.run(i, |ch| class(ch) == Class::Space),
            Class::Word => {
                let (mut start, mut end) = (i, i + 1);
                while start > 0 && self.joins_word(start - 1) {
                    start -= 1;
                }
                while end < self.chars.len() && self.joins_word(end) {
                    end += 1;
                }
                start..end
            }
        }
    }

    fn run(&self, i: usize, keep: impl Fn(char) -> bool) -> Range<usize> {
        let mut start = i;
        while start > 0 && keep(self.chars[start - 1].ch) {
            start -= 1;
        }
        let mut end = i + 1;
        while end < self.chars.len() && keep(self.chars[end].ch) {
            end += 1;
        }
        start..end
    }

    /// True when character `i` is part of a word: a letter or digit, or a joining mark
    /// between two of them.
    fn joins_word(&self, i: usize) -> bool {
        let ch = |j: usize| self.chars.get(j).map(|c| c.ch);
        match ch(i) {
            Some(c) if class(c) == Class::Word => true,
            Some('\'' | '’') => {
                i > 0 && ch(i - 1).is_some_and(char::is_alphanumeric) && ch(i + 1).is_some_and(char::is_alphanumeric)
            }
            Some('.' | ',') => {
                i > 0 && ch(i - 1).is_some_and(|c| c.is_ascii_digit()) && ch(i + 1).is_some_and(|c| c.is_ascii_digit())
            }
            _ => false,
        }
    }

    /// The range a click at `p` selects for `unit`.
    pub fn unit_at(&self, p: Pos2, unit: Unit) -> Range<usize> {
        match (unit, self.char_at(p)) {
            (Unit::Word, Some(i)) => self.word_at(i),
            (Unit::Paragraph, Some(i)) => self.paragraph_at(i),
            _ => {
                let caret = self.caret_at(p);
                caret..caret
            }
        }
    }

    /// One highlight band per line for the selected characters `range`.
    pub fn bands(&self, range: &Range<usize>) -> Vec<Rect> {
        self.band_iter(range).collect()
    }

    /// The bands of `bands`, one at a time, without a list.
    pub fn band_iter<'a>(&'a self, range: &'a Range<usize>) -> impl Iterator<Item = Rect> + 'a {
        // Lines are in order of their characters, so only the lines the range touches are looked at.
        let first = self.lines.partition_point(|l| l.chars.end <= range.start);
        self.lines[first..]
            .iter()
            .take_while(|l| l.chars.start < range.end)
            .filter_map(|line| self.band(line, range))
    }

    /// The band of `line` for the selected characters `range`, if it has any.
    fn band(&self, line: &Line, range: &Range<usize>) -> Option<Rect> {
        // Only the line's characters in the range are looked at, so a line with many matches
        // is not walked once for each.
        let span = range.start.max(line.chars.start)..range.end.min(line.chars.end);
        let mut selected = span.filter(|&i| self.chars[i].has_box()).peekable();
        let &first = selected.peek()?;
        let last = selected.last().unwrap_or(first);
        // Measured with the line's text upright, then turned back.
        let upright = |r: Rect| turn::upright_rect(r, line.turns);
        let (left, right) = (
            upright(self.chars[first].rect).left(),
            upright(self.chars[last].rect).right(),
        );
        let span = upright(line.rect);
        let band = Rect::from_min_max(pos2(left, span.top()), pos2(right, span.bottom()));
        Some(turn::upright_rect(band, (4 - line.turns) % 4))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PAGE, line_break, page, sideways};
    use super::*;

    fn text_of(text: &PageText, range: Range<usize>) -> String {
        text.chars[range].iter().map(|c| c.ch).collect()
    }

    #[test]
    fn finds_the_caret_nearest_the_pointer() {
        // Characters are 5 wide: "hello" spans x 50..75 on the first line.
        let text = page(&[(50.0, 100.0, 10.0, "hello"), (50.0, 112.0, 10.0, "world")]);
        let cases = [
            ("before the first character", pos2(40.0, 105.0), 0),
            ("left half of a character", pos2(51.0, 105.0), 0),
            ("right half of a character", pos2(54.0, 105.0), 1),
            ("past the end of the line stops before the break", pos2(200.0, 105.0), 5),
            ("above the text picks the first line", pos2(60.0, 0.0), 2),
            ("below the text picks the last line", pos2(60.0, 900.0), 9),
            ("between lines picks the nearer", pos2(52.0, 113.0), 7),
        ];
        for (name, p, caret) in cases {
            assert_eq!(text.caret_at(p), caret, "{name}");
        }
    }

    #[test]
    fn selects_words() {
        let text = page(&[(0.0, 0.0, 10.0, "It's 3.14, said O'Brien!  ok")]);
        let cases = [
            (0, "It's"),
            (3, "It's"),
            (5, "3.14"),
            (7, "3.14"),
            (9, ","),
            (12, "said"),
            (16, "O'Brien"),
            (23, "!"),
            (24, "  "),
        ];
        for (i, word) in cases {
            assert_eq!(text_of(&text, text.word_at(i)), word, "word at {i}");
        }
    }

    #[test]
    fn selection_grows_from_its_anchor_in_both_directions() {
        let pos = |page, caret| TextPos { page, caret };
        let mut s = TextSelection::new(Unit::Word, (pos(1, 10), pos(1, 15)));
        s.extend_to((pos(2, 3), pos(2, 8)));
        assert_eq!(
            (s.start, s.end),
            (pos(1, 10), pos(2, 8)),
            "forward keeps the whole first word"
        );
        s.extend_to((pos(0, 4), pos(0, 9)));
        assert_eq!(
            (s.start, s.end),
            (pos(0, 4), pos(1, 15)),
            "backward keeps the whole first word"
        );
        assert_eq!(s.on_page(0, 50), Some(4..50));
        assert_eq!(s.on_page(1, 50), Some(0..15));
        assert_eq!(s.on_page(2, 50), None);
    }

    #[test]
    fn selects_along_sideways_text() {
        // A line, a line break, then a stamp from character 16 that runs up the left margin.
        let mut chars = page(&[(72.0, 100.0, 10.0, "Body text line")]).chars;
        chars.extend(line_break());
        chars.extend(sideways(21.0, 500.0, 3, "arXiv"));
        let text = PageText::new(chars, PAGE);
        // Character 16 + 2 spans y 485..490.
        let cases = [
            ("the lower half of a character", pos2(30.0, 489.0), 18),
            ("the upper half of a character", pos2(24.0, 486.0), 19),
        ];
        for (name, p, caret) in cases {
            assert_eq!(text.caret_at(p), caret, "{name}");
        }
        let bands = text.bands(&(17..19));
        assert_eq!(bands, vec![Rect::from_min_max(pos2(21.0, 485.0), pos2(32.0, 495.0))]);
    }

    #[test]
    fn highlights_one_band_per_line() {
        let text = page(&[(50.0, 100.0, 10.0, "hello"), (50.0, 112.0, 10.0, "world")]);
        let bands = text.bands(&(2..9));
        assert_eq!(bands.len(), 2);
        assert_eq!((bands[0].left(), bands[0].right()), (60.0, 75.0));
        assert_eq!((bands[1].left(), bands[1].right()), (50.0, 60.0));
        assert_eq!(bands[0].height(), 12.0);
    }
}
