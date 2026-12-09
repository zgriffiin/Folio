//! Finding a phrase in a page's text.
//!
//! Both the page and the phrase are folded before they are compared:
//! - Case is ignored, and ligatures are spelled out (a "ﬁ" matches "fi").
//! - A run of spaces, tabs and line breaks is one space, so a phrase that wraps onto the next
//!   line is found, and two spaces in the phrase match one on the page. The phrase is trimmed.
//!   Each line is apart from the next, even with no line break between them, unless it goes
//!   on in the same row (a subscript set so low that it is a line of its own).
//! - A line that ends with a hyphen is joined to the next: "well-" and "known" on two lines
//!   match "well-known", or "wellknown" when PDFium marked the hyphen as splitting a word. A
//!   line that ends with a soft hyphen is joined to the next with no hyphen.
//! - Soft hyphens and zero-width marks are otherwise ignored.
//!
//! Matches do not overlap: after a match, the search goes on behind it.

use super::{Line, PageText, turn};
use std::ops::Range;

/// A phrase to look for, folded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query(Vec<char>);

impl Query {
    pub fn new(phrase: &str) -> Self {
        Self(fold(phrase.chars().map(|ch| (ch, false, false))).0)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The ranges of the characters of `text` that match `query`, in order.
pub fn find_matches(text: &PageText, query: &Query) -> Vec<Range<usize>> {
    let needle = &query.0;
    if needle.is_empty() {
        return Vec::new();
    }
    // A line can start with no line break before it, as when PDFium lists turned lines out
    // of order: it is apart from the line before all the same, unless it goes on in its row.
    let mut starts = text
        .lines
        .windows(2)
        .filter(|w| !same_row(&w[0], &w[1]))
        .map(|w| w[1].chars.start)
        .peekable();
    let chars = text.chars.iter().enumerate().map(|(i, c)| {
        let mut starts_line = false;
        while starts.next_if(|&s| s <= i).is_some() {
            starts_line = true;
        }
        (c.ch, c.hyphen, starts_line)
    });
    let (hay, at) = fold(chars);
    let mut found = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if hay[i..i + needle.len()] == needle[..] {
            let last = at[i + needle.len() - 1];
            found.push(at[i]..last + 1);
            // The rest of a character spelled as several ("ß" as "ss") is part of the match.
            i += needle.len();
            while at.get(i) == Some(&last) {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    found
}

/// True when `line` goes on in the row of `prev`, right after it, as a subscript set so low
/// that it is a line of its own does.
fn same_row(prev: &Line, line: &Line) -> bool {
    if prev.turns != line.turns {
        return false;
    }
    let (a, b) = (
        turn::upright_rect(prev.rect, line.turns),
        turn::upright_rect(line.rect, line.turns),
    );
    let shares_height = a.top() < b.bottom() && b.top() < a.bottom();
    // It goes on after `prev` in the direction the text runs, not below or above it.
    let goes_on = b.center().x > a.right() && b.left() - a.right() <= 0.5 * a.height().min(b.height());
    shares_height && goes_on
}

/// The folded characters of `chars` (each a character, whether PDFium marked it as a hyphen
/// that splits a word, and whether it starts a line), and for each the position of the
/// character it came from.
fn fold(chars: impl Iterator<Item = (char, bool, bool)>) -> (Vec<char>, Vec<usize>) {
    let mut out = Folded::default();
    for (i, (ch, hyphen, starts_line)) in chars.enumerate() {
        if starts_line {
            out.gap.get_or_insert((i, true)).1 = true;
        }
        // A soft hyphen joins its word to the next line, as a copy does.
        if ch == '\u{00AD}' && !hyphen {
            out.soft_hyphen();
            continue;
        }
        // PDFium gives a hyphen that splits a word as a control character.
        if ignored(ch) && !hyphen {
            continue;
        }
        if ch.is_whitespace() && !hyphen {
            out.gap.get_or_insert((i, false)).1 |= matches!(ch, '\r' | '\n');
        } else {
            out.push(ch, hyphen, i);
        }
    }
    (out.chars, out.at)
}

/// Invisible marks, which are neither text nor a gap.
fn ignored(ch: char) -> bool {
    matches!(ch, '\u{00AD}' | '\u{200B}' | '\u{FEFF}' | '\u{FFFE}' | '\u{FFFF}')
        || (ch.is_control() && !ch.is_whitespace())
}

#[derive(Default)]
struct Folded {
    chars: Vec<char>,
    at: Vec<usize>,
    /// A run of whitespace since the last character: where it starts, and whether it holds
    /// a line break.
    gap: Option<(usize, bool)>,
    /// The last character is a hyphen: `Some(true)` when PDFium marked it as splitting a word.
    hyphen: Option<bool>,
}

impl Folded {
    fn push(&mut self, ch: char, hyphen: bool, i: usize) {
        if let Some((start, breaks)) = self.gap.take() {
            self.close_gap(start, breaks);
        }
        self.hyphen = (hyphen || matches!(ch, '-' | '\u{2010}')).then_some(hyphen);
        for folded in spelled(if hyphen { '-' } else { ch }) {
            self.chars.push(folded);
            self.at.push(i);
        }
    }

    /// A soft hyphen right after a character: a line break after it joins the two lines.
    fn soft_hyphen(&mut self) {
        if self.gap.is_none() && !self.chars.is_empty() {
            self.hyphen = Some(false);
        }
    }

    /// Puts one space where a run of whitespace was, but not at the start, and not after a
    /// hyphen at the end of a line: that joins the two lines.
    fn close_gap(&mut self, start: usize, breaks: bool) {
        match self.hyphen {
            Some(true) if breaks => {
                self.chars.pop();
                self.at.pop();
            }
            Some(_) if breaks => {}
            _ if self.chars.is_empty() => {}
            _ => {
                self.chars.push(' ');
                self.at.push(start);
            }
        }
    }
}

/// The lowercase characters `ch` stands for.
fn spelled(ch: char) -> Vec<char> {
    let ligature = match ch {
        'ﬀ' => "ff",
        'ﬁ' => "fi",
        'ﬂ' => "fl",
        'ﬃ' => "ffi",
        'ﬄ' => "ffl",
        'ﬅ' | 'ﬆ' => "st",
        // Letters whose lowercase form is not the one case-insensitive matching uses.
        'ß' | 'ẞ' => "ss",
        'ς' => "σ",
        'ſ' => "s",
        _ => return ch.to_lowercase().collect(),
    };
    ligature.chars().collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PAGE, line_break, page, turned};
    use super::*;
    use crate::text::TextChar;
    use eframe::egui::{Rect, pos2, vec2};

    /// The text each match covers, for a page of `lines` searched for `phrase`.
    fn found(lines: &[&str], phrase: &str) -> Vec<String> {
        let rows: Vec<_> = lines
            .iter()
            .enumerate()
            .map(|(n, text)| (50.0, 100.0 + 20.0 * n as f32, 10.0, *text))
            .collect();
        let text = page(&rows);
        find_matches(&text, &Query::new(phrase))
            .into_iter()
            .map(|r| text.chars[r].iter().map(|c| c.ch).collect())
            .collect()
    }

    #[test]
    fn finds_phrases() {
        let cases: &[(&str, &[&str], &str, &[&str])] = &[
            (
                "ignores case",
                &["Folio finds FOLIO and folio"],
                "FoLiO",
                &["Folio", "FOLIO", "folio"],
            ),
            ("collapses spaces on the page", &["a  b   c"], "a b c", &["a  b   c"]),
            ("collapses spaces in the phrase", &["a b c"], "a    b", &["a b"]),
            ("trims the phrase", &["a b c"], "  b \t", &["b"]),
            (
                "a phrase across a line break",
                &["the quick brown", "fox jumps"],
                "brown fox",
                &["brown\r\nfox"],
            ),
            (
                "a word split by a hyphen",
                &["well-", "known"],
                "well-known",
                &["well-\r\nknown"],
            ),
            ("a match at the end of the page", &["end of page"], "page", &["page"]),
            ("a match at the start of the page", &["page start"], "page", &["page"]),
            ("matches do not overlap", &["aaaaa"], "aa", &["aa", "aa"]),
            ("overlapping candidates take the first", &["abab"], "bab", &["bab"]),
            ("a ligature", &["of\u{FB01}ce"], "office", &["of\u{FB01}ce"]),
            (
                "a soft hyphen",
                &["co\u{00AD}operate"],
                "cooperate",
                &["co\u{00AD}operate"],
            ),
            (
                "a soft hyphen at the end of a line",
                &["co\u{00AD}", "operate"],
                "cooperate",
                &["co\u{00AD}\r\noperate"],
            ),
            ("a final sigma", &["ΟΔΟΣ"], "οδος", &["ΟΔΟΣ"]),
            ("a sharp s", &["Straße"], "STRASSE", &["Straße"]),
            ("a letter spelled as two matches once", &["Straße"], "s", &["S", "ß"]),
            ("no match", &["nothing here"], "needle", &[]),
            ("an empty phrase", &["nothing here"], "", &[]),
            ("a phrase of spaces", &["nothing here"], "   ", &[]),
            ("a phrase longer than the page", &["ab"], "abc", &[]),
        ];
        for &(name, lines, phrase, expected) in cases {
            assert_eq!(found(lines, phrase), expected, "{name}");
        }
    }

    #[test]
    fn lines_with_no_break_between_them_are_apart() {
        // PDFium lists turned lines out of order, so the line read first comes last, with no
        // line break after it.
        let lines = [(50.0, 100.0, 10.0, "the quick brown"), (50.0, 120.0, 10.0, "fox jumps")];
        let text = turned(&lines, 1);
        for (phrase, expected) in [("brown fox", 1), ("brownfox", 0)] {
            assert_eq!(find_matches(&text, &Query::new(phrase)).len(), expected, "{phrase}");
        }
    }

    #[test]
    fn a_line_that_goes_on_in_the_same_row_is_not_apart() {
        /// A character, the left and top of its box, and its font size.
        type Boxed = (char, f32, f32, f32);
        let boxed = |&(ch, left, top, size): &Boxed| TextChar {
            ch,
            rect: Rect::from_min_size(pos2(left, top), vec2(0.5 * size, 1.2 * size)),
            hyphen: false,
        };
        // (name, characters, each a line of its own after the first line, phrase, matches)
        let cases: [(&str, &[Boxed], &str, usize); 3] = [
            (
                "a subscript set so low that it is a line of its own",
                &[
                    ('H', 50.0, 100.0, 10.0),
                    ('2', 55.0, 108.0, 7.0),
                    ('O', 58.5, 100.0, 10.0),
                ],
                "H2O",
                1,
            ),
            (
                "a letter below another is apart",
                &[('A', 50.0, 100.0, 10.0), ('B', 50.0, 107.0, 10.0)],
                "A B",
                1,
            ),
            (
                "a letter below another is not joined",
                &[('A', 50.0, 100.0, 10.0), ('B', 50.0, 107.0, 10.0)],
                "AB",
                0,
            ),
        ];
        for (name, row, phrase, expected) in cases {
            let mut chars = page(&[(50.0, 80.0, 10.0, "Water is the same as")]).chars;
            chars.extend(line_break());
            chars.extend(row.iter().map(boxed));
            let text = PageText::new(chars, PAGE);
            assert_eq!(text.lines.len(), 1 + row.len(), "{name}: a line for each");
            assert_eq!(find_matches(&text, &Query::new(phrase)).len(), expected, "{name}");
        }
    }

    #[test]
    fn a_hyphen_that_splits_a_word_is_dropped_at_the_end_of_a_line() {
        let chars = |text: &str, hyphen_at: usize| -> Vec<TextChar> {
            text.chars()
                .enumerate()
                .map(|(i, ch)| TextChar {
                    ch,
                    rect: Rect::NOTHING,
                    hyphen: i == hyphen_at,
                })
                .collect()
        };
        let mut all = chars("extra\u{2}", 5);
        all.extend(line_break());
        all.extend(chars("ordinary", usize::MAX));
        let text = PageText {
            chars: all,
            ..PageText::default()
        };
        for (phrase, expected) in [("extraordinary", 1), ("extra-ordinary", 0)] {
            assert_eq!(find_matches(&text, &Query::new(phrase)).len(), expected, "{phrase}");
        }
        // Without the line break the hyphen stays, and so does the match on it.
        let mut same_line = chars("extra\u{2}", 5);
        same_line.extend(chars("ordinary", usize::MAX));
        let text = PageText {
            chars: same_line,
            ..PageText::default()
        };
        assert_eq!(find_matches(&text, &Query::new("extra-ordinary")).len(), 1);
    }
}
