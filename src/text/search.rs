//! Finding a phrase in a page's text.
//!
//! Both the page and the phrase are folded before they are compared:
//! - Case is ignored, and ligatures are spelled out (a "ﬁ" matches "fi").
//! - A run of spaces, tabs and line breaks is one space, so a phrase that wraps onto the next
//!   line is found, and two spaces in the phrase match one on the page. The phrase is trimmed.
//! - A line that ends with a hyphen is joined to the next: "well-" and "known" on two lines
//!   match "well-known", and when PDFium marked the hyphen as splitting a word, they match
//!   "wellknown" as well.
//! - Soft hyphens and zero-width marks are ignored.
//!
//! Matches do not overlap: after a match, the search goes on behind it.

use super::PageText;
use std::ops::Range;

/// A phrase to look for, folded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query(Vec<char>);

impl Query {
    pub fn new(phrase: &str) -> Self {
        Self(fold(phrase.chars().map(|ch| (ch, false))).0)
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
    let (hay, at) = fold(text.chars.iter().map(|c| (c.ch, c.hyphen)));
    let mut found = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if hay[i..i + needle.len()] == needle[..] {
            found.push(at[i]..at[i + needle.len() - 1] + 1);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    found
}

/// The folded characters of `chars` (each a character and whether PDFium marked it as a
/// hyphen that splits a word), and for each the position of the character it came from.
fn fold(chars: impl Iterator<Item = (char, bool)>) -> (Vec<char>, Vec<usize>) {
    let mut out = Folded::default();
    for (i, (ch, hyphen)) in chars.enumerate() {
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
        _ => return ch.to_lowercase().collect(),
    };
    ligature.chars().collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{line_break, page};
    use super::*;
    use crate::text::TextChar;
    use eframe::egui::Rect;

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
