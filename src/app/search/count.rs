//! The count of matches beside the search field, and the limit on how many matches a search
//! keeps.

use super::Search;
use std::ops::Range;

/// The most matches a search keeps, over all source pages, so a document with millions of
/// matches cannot fill the memory. Once it is reached, no more pages are read, and the count
/// shows that there are more.
pub const MAX_MATCHES: usize = 10_000;

impl Search {
    /// The count beside the search field: "3 of 41 matches", "41 matches so far…",
    /// "1 of 10,000+ matches" when the search kept its limit, or "No matches".
    pub fn summary(&self) -> Option<String> {
        if self.query.is_empty() {
            return None;
        }
        let n = self.total;
        let all = match (self.full, n) {
            (true, _) => format!("{}+ matches", grouped(n)),
            (false, 1) => "1 match".into(),
            (false, _) => format!("{} matches", grouped(n)),
        };
        Some(match (n, self.reading_pages(), self.place) {
            (0, true, _) => "Searching…".into(),
            (0, false, _) if !self.full => "No matches".into(),
            (_, true, _) => format!("{all} so far…"),
            (_, false, Some((_, ordinal))) => format!("{} of {all}", grouped(ordinal + 1)),
            (_, false, None) => all,
        })
    }

    /// True when there is a match to go to.
    pub fn has_matches(&self) -> bool {
        self.total > 0
    }

    /// True when the phrase has no match and every page has been read.
    pub fn found_nothing(&self) -> bool {
        !self.query.is_empty() && self.total == 0 && !self.reading_pages() && !self.full
    }

    /// The matches of a page to keep: all of them, unless that would keep more than
    /// [`MAX_MATCHES`]. Then it keeps the first ones up to the limit and stops the search.
    pub(super) fn keep(&mut self, mut found: Vec<Range<usize>>) -> Vec<Range<usize>> {
        let room = MAX_MATCHES - self.kept;
        if found.len() > room {
            found.truncate(room);
            found.shrink_to_fit();
            self.full = true;
            self.pending.clear();
            self.reading.clear();
        }
        self.kept += found.len();
        found
    }
}

/// `n` with a comma between each group of three digits, as in "10,000".
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn groups_digits_in_threes() {
        let cases = [
            (0, "0"),
            (7, "7"),
            (999, "999"),
            (1000, "1,000"),
            (10_000, "10,000"),
            (1_234_567, "1,234,567"),
        ];
        for (n, expected) in cases {
            assert_eq!(super::grouped(n), expected);
        }
    }
}
