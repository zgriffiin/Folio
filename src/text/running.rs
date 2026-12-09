//! Running headers, footers and page numbers: lines in a page's top or bottom margin that
//! repeat at the same place on a nearby page, or are only a page number. A copy across pages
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
    text: String,
    /// The letters of the text in lower case, without digits, spaces or punctuation, so
    /// "12 Chapter 3" and "Chapter 3 13" match.
    letters: String,
}

/// For each page, the lines that are running headers, footers or page numbers. Each page is
/// compared only with the pages up to [`NEARBY`] before and after it in `pages`.
pub(super) fn running_lines(pages: &[&PageText]) -> Vec<Vec<usize>> {
    let candidates: Vec<Vec<Candidate>> = pages.iter().map(|p| candidates(p)).collect();
    (0..pages.len())
        .map(|n| {
            let nearby = n.saturating_sub(NEARBY)..(n + NEARBY + 1).min(pages.len());
            let others: Vec<&Candidate> = nearby.filter(|&m| m != n).flat_map(|m| &candidates[m]).collect();
            candidates[n]
                .iter()
                .filter(|c| is_page_number(&c.text) || others.iter().any(|o| repeats(c, o)))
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
            let text: String = page.chars[page.lines[line].chars.clone()]
                .iter()
                .map(|c| c.ch)
                .collect();
            let letters = text
                .chars()
                .filter(|c| c.is_alphabetic())
                .flat_map(char::to_lowercase)
                .collect();
            Some(Candidate {
                line,
                top: rect.top(),
                height: rect.height(),
                text,
                letters,
            })
        })
        .collect()
}

/// True when two lines are at the same height on their pages and read the same, but for
/// their numbers.
fn repeats(a: &Candidate, b: &Candidate) -> bool {
    !a.letters.is_empty() && a.letters == b.letters && (a.top - b.top).abs() <= 0.5 * a.height.min(b.height)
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
    use super::is_page_number;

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
