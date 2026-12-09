//! The text of a selection, for the clipboard.
//!
//! With `reflow`, lines that only wrapped inside a paragraph are joined with a space, a word
//! split by a hyphen at the end of a line is joined again, and each paragraph becomes one
//! line. Without it, every line of the page stays a line.

use super::{PageText, TextChar};
use std::ops::Range;

/// The selected characters of one page.
pub struct PageSlice<'a> {
    pub text: &'a PageText,
    pub range: Range<usize>,
}

/// A selected part of one line.
struct Piece {
    text: String,
    page: usize,
    paragraph: usize,
    /// It ends with a hyphen that splits a word.
    hyphen: bool,
}

/// The selected text. A copy across pages leaves out running headers, footers and page
/// numbers.
pub fn copy_text(slices: &[PageSlice], reflow: bool) -> String {
    let running = if slices.len() > 1 {
        let pages: Vec<&PageText> = slices.iter().map(|s| s.text).collect();
        super::running::running_lines(&pages)
    } else {
        vec![Vec::new(); slices.len()]
    };
    let pieces: Vec<Piece> = slices
        .iter()
        .zip(&running)
        .enumerate()
        .flat_map(|(n, (s, skip))| pieces(n, s, skip))
        .collect();
    let mut out = String::new();
    for (i, piece) in pieces.iter().enumerate() {
        if i > 0 {
            join(&mut out, &pieces[i - 1], piece, reflow);
        }
        out.push_str(&piece.text);
    }
    out.trim_end().to_string()
}

/// The selected parts of the lines of one page, but for the lines in `skip`.
fn pieces(page: usize, slice: &PageSlice, skip: &[usize]) -> Vec<Piece> {
    let chars = &slice.text.chars;
    slice
        .text
        .lines
        .iter()
        .enumerate()
        .filter(|(n, _)| !skip.contains(n))
        .filter_map(|(_, line)| {
            let from = line.chars.start.max(slice.range.start);
            let to = line.chars.end.min(slice.range.end);
            let selected: Vec<&TextChar> = chars.get(from..to)?.iter().filter(|c| !super::is_break(c.ch)).collect();
            let last = selected.iter().rposition(|c| !c.ch.is_whitespace())?;
            let hyphen = selected[last].hyphen || matches!(selected[last].ch, '-' | '\u{00AD}' | '\u{2010}');
            let text = selected.iter().enumerate().map(|(i, c)| plain(c, i == last)).collect();
            Some(Piece {
                text,
                page,
                paragraph: line.paragraph,
                hyphen,
            })
        })
        .collect()
}

/// The character as plain text: ligatures spelled out, invisible marks dropped.
fn plain(c: &TextChar, ends_line: bool) -> String {
    let text = match c.ch {
        _ if c.hyphen => "-",
        'ﬀ' => "ff",
        'ﬁ' => "fi",
        'ﬂ' => "fl",
        'ﬃ' => "ffi",
        'ﬄ' => "ffl",
        'ﬅ' | 'ﬆ' => "st",
        '\u{00A0}' | '\u{2007}' | '\u{202F}' => " ",
        // A soft hyphen shows only where it splits a word at the end of a line.
        '\u{00AD}' if ends_line => "-",
        '\u{00AD}' | '\u{200B}' | '\u{FEFF}' | '\u{FFFE}' | '\u{FFFF}' => "",
        ch if ch.is_control() && ch != '\t' => "",
        ch => return ch.to_string(),
    };
    text.to_string()
}

fn starts_lowercase(text: &str) -> bool {
    text.trim_start().chars().next().is_some_and(char::is_lowercase)
}

/// Adds what goes between two pieces: a line break, or with `reflow`, a space or nothing.
fn join(out: &mut String, prev: &Piece, next: &Piece, reflow: bool) {
    let same_paragraph = if prev.page == next.page {
        prev.paragraph == next.paragraph
    } else {
        // A sentence that runs on to the next page.
        !super::ends_sentence(&prev.text) && starts_lowercase(&next.text)
    };
    if !(reflow && same_paragraph) {
        out.truncate(out.trim_end().len());
        out.push('\n');
        return;
    }
    out.truncate(out.trim_end().len());
    if prev.hyphen && starts_lowercase(&next.text) {
        out.pop();
    } else {
        out.push(' ');
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PAGE, line_break, page};
    use super::*;

    fn copy(text: &PageText, reflow: bool) -> String {
        let range = 0..text.chars.len();
        copy_text(&[PageSlice { text, range }], reflow)
    }

    const L1: &str = "The quick brown fox jumps over the lazy dog and keeps on running far";
    const L2: &str = "and then it stops for a moment to look around with an extra-";
    const L3: &str = "ordinary pause before it resumes its long journey with a hyphen-";

    #[test]
    fn copies_paragraphs_as_lines_or_keeps_line_breaks() {
        let lines = [
            (50.0, 100.0, 10.0, L1),
            (50.0, 112.0, 10.0, L2),
            (50.0, 124.0, 10.0, L3),
            (50.0, 136.0, 10.0, "ated word."),
            (50.0, 160.0, 10.0, "Next ﬁne paragraph."),
        ];
        let text = page(&lines);
        assert_eq!(
            copy(&text, true),
            format!(
                "{L1} and then it stops for a moment to look around with an extraordinary pause before it \
                 resumes its long journey with a hyphenated word.\nNext fine paragraph."
            )
        );
        assert_eq!(
            copy(&text, false),
            format!("{L1}\n{L2}\n{L3}\nated word.\nNext fine paragraph.")
        );
    }

    #[test]
    fn copies_part_of_a_line_and_joins_pages() {
        let first = page(&[(50.0, 100.0, 10.0, "a sentence that")]);
        let second = page(&[(50.0, 100.0, 10.0, "continues here. Done.")]);
        let slices = [
            PageSlice {
                text: &first,
                range: 2..first.chars.len(),
            },
            PageSlice {
                text: &second,
                range: 0..15,
            },
        ];
        assert_eq!(copy_text(&slices, true), "sentence that continues here.");
        assert_eq!(copy_text(&slices, false), "sentence that\ncontinues here.");
    }

    type Lines = Vec<(f32, f32, f32, &'static str)>;

    #[test]
    fn leaves_out_running_headers_and_page_numbers_across_pages() {
        let body = |text| (72.0, 100.0, 10.0, text);
        let header = |x, text| (x, 40.0, 9.0, text);
        let footer = |text| (300.0, 750.0, 9.0, text);
        let numbered = |a, b| (vec![body("the results"), footer(a)], vec![body("show it."), footer(b)]);
        let (dashes, words, roman) = (
            numbered("- 12 -", "- 13 -"),
            numbered("Page 12", "Page 13"),
            numbered("xii", "xiii"),
        );
        let cases: Vec<(&str, Lines, Lines, &str)> = vec![
            (
                "a repeated header and page numbers",
                vec![
                    header(72.0, "Journal of Examples"),
                    body("We ran it for a week and the results"),
                    footer("12"),
                ],
                vec![
                    header(72.0, "Journal of Examples"),
                    body("show that it works."),
                    footer("13"),
                ],
                "We ran it for a week and the results show that it works.",
            ),
            (
                "headers with the page number on alternate sides",
                vec![header(72.0, "12 Chapter 3 Methods"), body("the results")],
                vec![header(400.0, "Chapter 3 Methods 13"), body("show it.")],
                "the results show it.",
            ),
            (
                "page numbers between dashes",
                dashes.0,
                dashes.1,
                "the results show it.",
            ),
            ("page numbers after a word", words.0, words.1, "the results show it."),
            (
                "page numbers in roman numerals",
                roman.0,
                roman.1,
                "the results show it.",
            ),
            (
                "different headings at the same place stay",
                vec![header(72.0, "Results"), body("the end of it.")],
                vec![header(72.0, "Discussion"), body("Next part of the text.")],
                "Results\nthe end of it.\nDiscussion\nNext part of the text.",
            ),
            (
                "a number in the body stays",
                vec![body("The answer is"), (72.0, 300.0, 10.0, "42")],
                vec![body("right.")],
                "The answer is 42 right.",
            ),
        ];
        for (name, one, two, expected) in cases {
            let (one, two) = (page(&one), page(&two));
            let slices = [
                PageSlice {
                    text: &one,
                    range: 0..one.chars.len(),
                },
                PageSlice {
                    text: &two,
                    range: 0..two.chars.len(),
                },
            ];
            assert_eq!(copy_text(&slices, true), expected, "{name}");
        }
        // A copy within one page keeps them.
        let one = page(&[header(72.0, "Journal of Examples"), body("Text."), footer("12")]);
        assert_eq!(copy(&one, false), "Journal of Examples\nText.\n12");
    }

    #[test]
    fn ignores_line_breaks_where_the_line_goes_on() {
        // Each case lists its lines, the characters PDFium puts a line break after, and the
        // text it copies with line breaks kept.
        let line = |x, text| (x, 100.0, 10.0, text);
        let cases: Vec<(&str, Lines, Vec<usize>, &str)> = vec![
            (
                "a switch to an emoji font and back",
                vec![line(50.0, "a😀b x")],
                vec![0, 1],
                "a😀b x",
            ),
            (
                "a switch to a math font after a space",
                vec![line(50.0, "b 𝐀x")],
                vec![1, 2],
                "b 𝐀x",
            ),
            (
                "a break in place of a space",
                vec![line(50.0, "ab"), line(63.0, "cd")],
                vec![],
                "ab cd",
            ),
            (
                "text far to the right stays apart",
                vec![line(50.0, "ab"), line(150.0, "cd")],
                vec![],
                "ab\ncd",
            ),
            (
                "text to the left stays apart",
                vec![line(150.0, "ab"), line(50.0, "cd")],
                vec![],
                "ab\ncd",
            ),
            (
                "the next line stays apart",
                vec![line(50.0, "ab"), (50.0, 112.0, 10.0, "cd")],
                vec![],
                "ab\ncd",
            ),
        ];
        for (name, lines, after, expected) in cases {
            let mut chars = page(&lines).chars;
            for &i in after.iter().rev() {
                chars.splice(i + 1..i + 1, line_break());
            }
            let text = PageText::new(chars, PAGE);
            assert_eq!(copy(&text, false), expected, "{name}");
        }
    }

    #[test]
    fn drops_invisible_characters() {
        let text = page(&[(50.0, 100.0, 10.0, "soft\u{00AD}ware\u{00A0}x\u{FFFE}")]);
        assert_eq!(copy(&text, true), "software x");
    }
}
