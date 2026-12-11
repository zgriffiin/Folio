//! Page text the worker has read, kept up to a limit.
//!
//! Text is read once and kept, so selecting, copying and searching do not read a page again.
//! A long document would fill the memory with it, so the cache holds at most [`LIMIT`]
//! characters: when it holds more, the pages used least recently are let go, and read again if
//! they are needed again. Pages used in this frame or the one before (the pages in view) and
//! the pages the caller names are never let go.

use crate::doc::{PageRef, SourceId};
use crate::text::PageText;
use crate::worker::{Command, Worker};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// A page of a source PDF.
pub type Key = (SourceId, u32);

pub(super) fn key(page: PageRef) -> Key {
    (page.source, page.index)
}

/// The most characters of page text kept: about 50 to 100 MB.
pub const LIMIT: usize = 2_000_000;

enum Entry {
    /// The worker is reading it.
    Reading,
    Ready {
        text: Arc<PageText>,
        /// The last frame that used it.
        used: u64,
    },
}

pub struct TextCache {
    entries: HashMap<Key, Entry>,
    /// The characters of all the pages that are ready.
    chars: usize,
    limit: usize,
    /// A page was added since the last trim.
    grown: bool,
    /// The last trim left the cache over its limit: the frame to look again.
    retry: Option<u64>,
}

impl TextCache {
    pub fn new(limit: usize) -> Self {
        Self {
            entries: HashMap::new(),
            chars: 0,
            limit,
            grown: false,
            retry: None,
        }
    }

    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }

    /// The characters of the pages kept.
    pub fn chars(&self) -> usize {
        self.chars
    }

    /// The text of a page, or `None` while the worker reads it. The first call, or the first
    /// after the page was let go, asks for it.
    pub fn page_text(&mut self, page: PageRef, worker: &Worker, frame: u64) -> Option<Arc<PageText>> {
        let key = key(page);
        match self.entries.get_mut(&key) {
            Some(Entry::Ready { text, used }) => {
                *used = frame;
                Some(text.clone())
            }
            Some(Entry::Reading) => None,
            None => {
                self.entries.insert(key, Entry::Reading);
                worker.send(Command::Text {
                    source: page.source,
                    index: page.index,
                });
                None
            }
        }
    }

    pub fn insert(&mut self, key: Key, text: Arc<PageText>, frame: u64) {
        self.chars += text.chars.len();
        self.grown = true;
        if let Some(Entry::Ready { text: old, .. }) = self.entries.insert(key, Entry::Ready { text, used: frame }) {
            self.chars -= old.chars.len();
        }
    }

    /// Gives the pages of source `to`, a changed copy of `from` with the same text, the text
    /// read for `from`.
    pub fn carry(&mut self, from: SourceId, to: SourceId) {
        let carried: Vec<(Key, Arc<PageText>)> = self
            .entries
            .iter()
            .filter_map(|(&(s, i), e)| match e {
                Entry::Ready { text, .. } if s == from => Some(((to, i), text.clone())),
                _ => None,
            })
            .collect();
        for (key, text) in carried {
            self.insert(key, text, 0);
        }
    }

    /// Forgets the pages of sources that are not in `sources`.
    pub fn retain_sources(&mut self, sources: &HashSet<SourceId>) {
        self.entries.retain(|(source, _), _| sources.contains(source));
        self.chars = self
            .entries
            .values()
            .map(|e| match e {
                Entry::Ready { text, .. } => text.chars.len(),
                Entry::Reading => 0,
            })
            .sum();
    }

    /// True when the cache holds more than its limit and pages were added since the last
    /// trim, or two frames have passed since a trim that could not let go of enough pages
    /// because they were in use or named by the caller.
    pub fn over_limit(&self, frame: u64) -> bool {
        self.chars > self.limit && (self.grown || self.retry.is_some_and(|f| frame >= f))
    }

    /// Lets go of the pages used least recently, down to three quarters of the limit, so
    /// this does not run for every page that arrives. Pages in `keep`, and pages used in
    /// `frame` or the frame before, stay.
    pub fn trim(&mut self, frame: u64, keep: &HashSet<Key>) {
        self.grown = false;
        let mut candidates: Vec<(u64, Key, usize)> = self
            .entries
            .iter()
            .filter_map(|(key, entry)| match entry {
                Entry::Ready { text, used } if used + 1 < frame && !keep.contains(key) => {
                    Some((*used, *key, text.chars.len()))
                }
                _ => None,
            })
            .collect();
        candidates.sort_unstable();
        let target = self.limit - self.limit / 4;
        for (_, key, len) in candidates {
            if self.chars <= target {
                break;
            }
            self.entries.remove(&key);
            self.chars -= len;
        }
        // Only pages in use or named are left: they can be let go once they are not.
        self.retry = (self.chars > self.limit).then_some(frame + 2);
    }
}

/// The text cache with the worker and the frame it asks through, so code that holds other
/// parts of the app can still ask for pages.
pub struct Reader<'a> {
    pub texts: &'a mut TextCache,
    pub worker: &'a Worker,
    pub frame: u64,
}

impl Reader<'_> {
    pub fn page_text(&mut self, page: PageRef) -> Option<Arc<PageText>> {
        self.texts.page_text(page, self.worker, self.frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextChar;
    use eframe::egui::Rect;

    fn text(len: usize) -> Arc<PageText> {
        let chars = (0..len)
            .map(|_| TextChar {
                ch: 'a',
                rect: Rect::NOTHING,
                hyphen: false,
            })
            .collect();
        Arc::new(PageText {
            chars,
            ..PageText::default()
        })
    }

    /// A cache with a limit of 100 characters and pages 0 to 4 of 30 characters, page `n`
    /// last used in frame `n`.
    fn cache() -> TextCache {
        let mut cache = TextCache::new(100);
        for n in 0..5 {
            cache.insert((0, n), text(30), u64::from(n));
        }
        cache
    }

    fn kept(cache: &TextCache) -> Vec<u32> {
        let mut pages: Vec<u32> = cache.entries.keys().map(|k| k.1).collect();
        pages.sort_unstable();
        pages
    }

    #[test]
    fn lets_go_of_the_pages_used_least_recently_but_never_the_ones_in_use() {
        // (name, frame, pages to keep, pages left)
        let cases: [(&str, u64, &[u32], &[u32]); 4] = [
            ("the oldest go first, down to three quarters", 10, &[], &[3, 4]),
            ("a named page stays", 10, &[0], &[0, 4]),
            ("pages used this frame or the last stay", 5, &[], &[3, 4]),
            ("everything is in use", 1, &[], &[0, 1, 2, 3, 4]),
        ];
        for (name, frame, keep, left) in cases {
            let mut cache = cache();
            assert!(cache.over_limit(frame), "{name}: 150 characters over a limit of 100");
            cache.trim(frame, &keep.iter().map(|&n| (0, n)).collect());
            assert_eq!(kept(&cache), left, "{name}");
            assert_eq!(cache.chars(), 30 * left.len(), "{name}: the count follows");
        }
    }

    #[test]
    fn a_cache_left_over_its_limit_by_pages_in_use_is_trimmed_once_they_are_not() {
        // As after a copy of the whole document: every page was used in the last frames, or a
        // waiting copy named them, and no page arrives after it to start another trim.
        // (name, frame of the first trim, pages named then, pages left)
        let cases: [(&str, u64, &[u32], &[u32]); 2] = [
            ("used in the last frames", 1, &[], &[2, 3, 4]),
            ("named by the caller", 10, &[0, 1, 2, 3, 4], &[3, 4]),
        ];
        for (name, first, keep, left) in cases {
            let mut cache = cache();
            cache.trim(first, &keep.iter().map(|&n| (0, n)).collect());
            assert_eq!(kept(&cache), [0, 1, 2, 3, 4], "{name}: all in use");
            for frame in first + 1..first + 10 {
                if cache.over_limit(frame) {
                    cache.trim(frame, &HashSet::new());
                }
            }
            assert_eq!(kept(&cache), left, "{name}: the oldest go, until it is under the limit");
            assert!(!cache.over_limit(first + 10), "{name}: nothing more to do");
        }
    }
}
