//! The count of matches beside the search field, and the limit on how many matches a search
//! keeps.

use super::Search;
use std::fmt::Write;
use std::ops::Range;

/// The most matches a search keeps, over all source pages, so a document with millions of
/// matches cannot fill the memory. Once it is reached, no more pages are read, and the count
/// shows that there are more.
pub const MAX_MATCHES: usize = 10_000;

impl Search {
    /// The count beside the search field: "3 of 41 matches", "41 matches so far…",
    /// "1 of 10,000+ matches" when the search kept its limit, or "No matches".
    /// It builds only the string it returns, as the box asks for it every frame.
    pub fn summary(&self) -> Option<String> {
        if self.query.is_empty() {
            return None;
        }
        let (n, reading) = (self.total, self.reading_pages());
        match (n, reading, self.full) {
            (0, true, _) => return Some("Searching…".into()),
            (0, false, false) => return Some("No matches".into()),
            _ => {}
        }
        let mut text = String::with_capacity(40);
        if let (false, Some((_, ordinal))) = (reading, self.place) {
            push_grouped(&mut text, ordinal + 1);
            text.push_str(" of ");
        }
        // Copies of a page with matches can add up to more than the limit kept.
        push_grouped(&mut text, if self.full { n.min(MAX_MATCHES) } else { n });
        text.push_str(match (self.full, n) {
            (true, _) => "+ matches",
            (false, 1) => " match",
            (false, _) => " matches",
        });
        if reading {
            text.push_str(" so far…");
        }
        Some(text)
    }

    /// True when there is a match to go to.
    pub fn has_matches(&self) -> bool {
        self.total > 0
    }

    /// True when the phrase has no match and every page has been read.
    pub fn found_nothing(&self) -> bool {
        !self.query.is_empty() && self.total == 0 && !self.reading_pages() && !self.full
    }

    /// Counts the matches kept, which never pass the limit. Matches of pages that left the
    /// document count too: they are kept so that an undo finds them at once, until the search
    /// needs their room. A full search lets go of them, and goes on when that leaves room: the
    /// page that was cut short is read again, and the pages not read yet, including pages that
    /// come back, are queued by the caller.
    pub(super) fn recount(&mut self) {
        if self.full {
            self.let_go_of_gone_pages();
        }
        self.kept = self.results.values().map(Vec::len).sum();
        if self.full && self.kept < MAX_MATCHES {
            self.full = false;
            if let Some(cut) = self.cut.take().and_then(|cut| self.results.remove(&cut)) {
                self.kept -= cut.len();
            }
        }
    }

    /// The matches of a page to keep: all of them, unless that would keep more than
    /// [`MAX_MATCHES`]. Then it keeps the first ones up to the limit and stops the search.
    pub(super) fn keep(&mut self, mut found: Vec<Range<usize>>) -> Vec<Range<usize>> {
        if found.len() > MAX_MATCHES.saturating_sub(self.kept) {
            self.let_go_of_gone_pages();
        }
        let room = MAX_MATCHES.saturating_sub(self.kept);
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

impl Search {
    /// Lets go of the matches of pages that left the document, to make room.
    fn let_go_of_gone_pages(&mut self) {
        if let Some(present) = &self.present {
            self.results.retain(|k, _| present.contains(k));
        }
        self.kept = self.results.values().map(Vec::len).sum();
    }
}

/// Adds `n` to `out` with a comma between each group of three digits, as in "10,000".
fn push_grouped(out: &mut String, n: usize) {
    let mut unit = 1;
    while n / unit >= 1000 {
        unit *= 1000;
    }
    let _ = write!(out, "{}", n / unit);
    while unit > 1 {
        unit /= 1000;
        let _ = write!(out, ",{:03}", n / unit % 1000);
    }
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
            let mut text = String::new();
            super::push_grouped(&mut text, n);
            assert_eq!(text, expected);
        }
    }
}
