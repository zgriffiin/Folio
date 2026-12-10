//! Running headers, footers and page numbers: lines in a page's top or bottom margin that
//! repeat at the same place on a nearby page, but for their numbers. A copy across pages
//! leaves them out, so a sentence that runs on to the next page stays whole.

use super::PageText;

/// How many lines at the start and at the end of a page, in reading order, are checked.
const EDGE_LINES: usize = 3;
/// The share of the page height at its top and at its bottom that counts as margin.
const MARGIN: f32 = 0.12;
/// How many pages before and after a page are compared with it.
const NEARBY: usize = 2;

/// A line in a margin that could be a header, a footer or a page number.
struct Candidate {
    line: usize,
    top: f32,
    height: f32,
    /// It reads like a page number. A word such as "did" or "I" does too, so it counts
    /// only where a nearby page has one at the same height.
    number: bool,
    /// The letters of the text in lower case, without digits, spaces or punctuation, so
    /// "12 Chapter 3" and "Chapter 3 13" match.
    letters: String,
}

/// For each page, the lines that are running headers, footers or page numbers. Each page is
/// compared only with the pages up to [`NEARBY`] before and after it in `pages`, which may
/// include pages around the selection. A page that is in the document twice has one text
/// for both (the text cache keeps one per source page), and is never compared with itself:
/// all its lines would repeat.
pub(super) fn running_lines(pages: &[&PageText]) -> Vec<Vec<usize>> {
    let candidates: Vec<Vec<Candidate>> = pages.iter().map(|p| candidates(p)).collect();
    (0..pages.len())
        .map(|n| {
            let nearby = n.saturating_sub(NEARBY)..(n + NEARBY + 1).min(pages.len());
            let others: Vec<&Candidate> = nearby
                .filter(|&m| !std::ptr::eq(pages[m], pages[n]))
                .flat_map(|m| &candidates[m])
                .collect();
            candidates[n]
                .iter()
                .filter(|c| others.iter().any(|o| repeats(c, o)))
                .map(|c| c.line)
                .collect()
        })
        .collect()
}

/// The first and last few lines of the page that lie in its top or bottom margin.
fn candidates(page: &PageText) -> Vec<Candidate> {
    let n = page.lines.len();
    let last = n.saturating_sub(EDGE_LINES).max(EDGE_LINES.min(n));
    let (top, bottom) = (MARGIN * page.size.y, (1.0 - MARGIN) * page.size.y);
    (0..EDGE_LINES.min(n))
        .chain(last..n)
        .filter_map(|line| {
            let rect = page.lines[line].rect;
            let y = rect.center().y;
            if y > top && y < bottom {
                return None;
            }
            let text = super::paragraphs::line_text(&page.chars, &page.lines[line]);
            let letters = text
                .chars()
                .filter(|c| c.is_alphabetic())
                .flat_map(char::to_lowercase)
                .collect();
            Some(Candidate {
                line,
                top: rect.top(),
                height: rect.height(),
                number: is_page_number(&text),
                letters,
            })
        })
        .collect()
}

/// True when two lines are at the same height on their pages and read the same, but for
/// their numbers, or are both page numbers.
fn repeats(a: &Candidate, b: &Candidate) -> bool {
    let same_height = (a.top - b.top).abs() <= 0.5 * a.height.min(b.height);
    let same_letters = !a.letters.is_empty() && a.letters == b.letters;
    same_height && (same_letters || (a.number && b.number))
}

/// True for a page number: digits or a roman numeral, perhaps after "page" or between dashes.
fn is_page_number(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    let number = lower.strip_prefix("page").unwrap_or(&lower);
    let number = number.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '—' | '|' | '.'));
    let digits = number.chars().all(|c| c.is_ascii_digit());
    let roman = number.len() <= 6 && number.chars().all(|c| "ivxlcdm".contains(c));
    !number.is_empty() && (digits || roman)
}

#[cfg(test)]
mod tests {
    use super::super::tests::page;
    use super::super::{PageSlice, PageText, copy_text};
    use super::is_page_number;

    type Lines = Vec<(f32, f32, f32, &'static str)>;

    /// Copies all of `selected`, reflowed, with `before` and `after` given only to compare.
    fn copy_pages(before: &[PageText], selected: &[PageText], after: &[PageText]) -> String {
        let slice = |text, range| PageSlice { text, range };
        let slices: Vec<PageSlice> = (before.iter().map(|t| slice(t, 0..0)))
            .chain(selected.iter().map(|t| slice(t, 0..t.chars.len())))
            .chain(after.iter().map(|t| slice(t, 0..0)))
            .collect();
        copy_text(&slices, true)
    }

    #[test]
    fn leaves_out_running_headers_and_page_numbers_across_pages() {
        let body = |text| (72.0, 100.0, 10.0, text);
        let header = |x, text| (x, 40.0, 9.0, text);
        let footer = |text| (300.0, 750.0, 9.0, text);
        let numbered = |a, b| (vec![body("the results"), footer(a)], vec![body("show it."), footer(b)]);
        // A last body line, low on the page, that reads like a page number.
        let low = |text| {
            (
                vec![body("It ended in"), (72.0, 710.0, 10.0, text)],
                vec![body("Next part.")],
            )
        };
        let (dashes, words, roman) = (
            numbered("- 12 -", "- 13 -"),
            numbered("Page 12", "Page 13"),
            numbered("xii", "xiii"),
        );
        let (did, i, year) = (low("did."), low("I"), low("1999."));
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
                "a last line that is a roman word stays",
                did.0,
                did.1,
                "It ended in did.\nNext part.",
            ),
            (
                "a last line that is a roman letter stays",
                i.0,
                i.1,
                "It ended in I\nNext part.",
            ),
            (
                "a last line that is a year stays",
                year.0,
                year.1,
                "It ended in 1999.\nNext part.",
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
            assert_eq!(copy_pages(&[], &[page(&one), page(&two)], &[]), expected, "{name}");
        }
    }

    #[test]
    fn compares_with_the_pages_around_a_selection() {
        // A book: even pages have the book's title at the top left, odd pages the chapter's
        // at the top right. Each page has its number at the bottom.
        let numbers = ["10", "11", "12", "13", "14", "15"];
        let book = |n: usize, text: &'static str| {
            let header = match n % 2 {
                0 => (72.0, 40.0, 9.0, "Book Title"),
                _ => (400.0, 40.0, 9.0, "Chapter 3 Methods"),
            };
            page(&[header, (72.0, 100.0, 10.0, text), (300.0, 750.0, 9.0, numbers[n - 10])])
        };
        let before = [book(10, "Some text."), book(11, "Some text.")];
        let selected = [book(12, "the results"), book(13, "show it.")];
        let after = [book(14, "Some text."), book(15, "Some text.")];
        assert_eq!(copy_pages(&before, &selected, &after), "the results show it.");
        // A copy within one page keeps them, even with pages around it.
        let one = page(&[
            (72.0, 40.0, 9.0, "Book Title"),
            (72.0, 100.0, 10.0, "Text."),
            (300.0, 750.0, 9.0, "12"),
        ]);
        let copied = copy_pages(&before, std::slice::from_ref(&one), &after);
        assert!(copied.starts_with("Book Title") && copied.ends_with("12"), "{copied:?}");
    }

    #[test]
    fn removes_a_running_header_when_a_page_is_in_the_selection_twice() {
        // Layout X, A, A, Y: A's one text serves both copies and is never compared with
        // itself, but X and Y still show that the header repeats.
        let header = (72.0, 40.0, 9.0, "Journal of Examples");
        let [x, a, y] = ["one", "two", "three"].map(|body| page(&[header, (72.0, 100.0, 10.0, body)]));
        let slices: Vec<PageSlice> = [&x, &a, &a, &y]
            .into_iter()
            .map(|text| PageSlice {
                text,
                range: 0..text.chars.len(),
            })
            .collect();
        assert_eq!(copy_text(&slices, true), "one two two three");
    }

    #[test]
    fn knows_page_numbers() {
        let cases = [
            ("12", true),
            (" 7 ", true),
            ("- 12 -", true),
            ("— 3 —", true),
            ("Page 12", true),
            ("page 4.", true),
            ("xii", true),
            ("XIV", true),
            ("| 9 |", true),
            ("", false),
            ("-", false),
            ("12a", false),
            ("Figure 3", false),
            ("Page", false),
            ("3.14", false),
            ("Chapter 3", false),
        ];
        for (text, expected) in cases {
            assert_eq!(is_page_number(text), expected, "{text:?}");
        }
    }
}
