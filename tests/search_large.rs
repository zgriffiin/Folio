//! End-to-end tests of searching long documents: the work is spread over frames, each page is
//! matched once, closing the box stops it, and the cache of page text stays within its limit.

mod common;

use common::*;
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::{App, PAGES_PER_FRAME};
use folio::engine::PageSize;
use std::time::{Duration, Instant};

/// Opens a PDF of `count` short pages, page `n` with the text `text(n)`.
fn open_long(test: &str, count: usize, text: impl Fn(usize) -> String) -> Harness<'static, App> {
    let texts: Vec<String> = (0..count).map(text).collect();
    let items: Vec<[(f32, f32, f32, &str); 1]> = texts.iter().map(|t| [(72.0, 100.0, 12.0, t.as_str())]).collect();
    let pages: Vec<&[(f32, f32, f32, &str)]> = items.iter().map(|i| &i[..]).collect();
    let size = PageSize {
        width: 612.0,
        height: 200.0,
    };
    let mut harness = start(vec![make_text_pdf(test, size, &pages)]);
    wait_for(&mut harness, "Viewer page 1");
    harness
}

#[test]
fn a_large_document_is_matched_a_few_pages_at_a_time_and_each_page_once() {
    const PAGES: usize = 300;
    let mut harness = open_long("search-large", PAGES, |n| {
        format!("Page {n} {}", if n % 2 == 0 { "has a needle" } else { "is hay" })
    });

    // Every frame matches at most a few pages and takes a short time, and the search ends.
    search_for(&mut harness, "needle");
    let worst = watch(&mut harness, PAGES);
    println!("worst frame while searching {PAGES} pages: {worst:?}");
    assert!(worst < Duration::from_secs(1), "a frame took {worst:?}");
    assert_eq!(harness.state().search_summary().as_deref(), Some("1 of 150 matches"));

    // Once it is done, frames match nothing more, even with the keyboard busy.
    harness.run_steps(30);
    enter(&mut harness, false);
    assert_eq!(
        harness.state().search_pages_matched(),
        PAGES,
        "no frame matches pages again"
    );

    // A new phrase matches the pages again, from the text already read, a few pages a frame.
    search_for(&mut harness, "hay");
    watch(&mut harness, 2 * PAGES);
    // The first match counted is the first from the page in view, which Enter moved on.
    let summary = harness.state().search_summary().unwrap();
    assert!(summary.ends_with(" of 150 matches"), "{summary}");
}

#[test]
fn closing_the_box_stops_reading_pages() {
    let mut harness = open_long("search-close", 300, |n| format!("Page {n} is hay"));
    search_for(&mut harness, "needle");
    wait_until(&mut harness, "the search to read pages", |h| {
        h.state().search_pages_matched() >= 10
    });
    assert!(harness.state().is_busy(), "the search is still going");
    harness.key_press(Key::Escape);
    harness.run_steps(3);
    assert!(!harness.state().is_busy(), "closing the box stops the search");
    harness.run_steps(30);
    assert!(!harness.state().is_busy(), "and nothing asks for more pages");
}

/// The cache of page text holds a little over its limit, and a search of a document with more
/// text than that still finds every match.
#[test]
fn a_search_finishes_on_a_document_with_more_text_than_the_cache_holds() {
    const PAGES: usize = 120;
    const LIMIT: usize = 200;
    let mut harness = open_long("search-cache", PAGES, |n| {
        format!(
            "Page {n} of the long book {}",
            if n % 3 == 0 { "has a needle" } else { "is hay" }
        )
    });
    harness.state_mut().limit_text_cache(LIMIT);
    search_for(&mut harness, "needle");
    watch(&mut harness, PAGES);
    assert_eq!(harness.state().search_summary().as_deref(), Some("1 of 40 matches"));
    harness.run_steps(5);
    // Each page has about 45 characters, and the pages in view stay.
    let kept = harness.state().text_cache_chars();
    println!("{kept} characters of page text kept, with a limit of {LIMIT}");
    assert!(kept <= LIMIT + 8 * 50, "{kept} characters kept");
    assert!(kept < PAGES * 45 / 2, "the pages were not all kept");
    // A page that comes back into view is read again.
    enter(&mut harness, false);
    wait_for(&mut harness, "2 of 40 matches");
}

/// A search keeps at most 10,000 matches, so a huge document cannot fill the memory. The
/// count shows that there are more, and Enter and Shift+Enter go through the ones kept.
#[test]
fn a_search_keeps_at_most_ten_thousand_matches() {
    const PAGES: usize = 40;
    // 10 lines of 30 matches on each page: 12,000 in all.
    let line = "x ".repeat(30);
    let items: Vec<(f32, f32, f32, &str)> = (0..10)
        .map(|n| (40.0, 20.0 + 16.0 * n as f32, 8.0, line.as_str()))
        .collect();
    let pages = vec![&items[..]; PAGES];
    let size = PageSize {
        width: 612.0,
        height: 200.0,
    };
    let mut harness = start(vec![make_text_pdf("search-cap", size, &pages)]);
    wait_for(&mut harness, "Viewer page 1");
    search_for(&mut harness, "x");
    wait_until(&mut harness, "the search to stop", |h| !h.state().is_busy());
    assert_eq!(
        harness.state().search_summary().as_deref(),
        Some("1 of 10,000+ matches")
    );
    assert_eq!(harness.state().search_matches_kept(), 10_000);
    assert!(
        harness.state().search_pages_matched() < PAGES,
        "it stopped reading pages"
    );
    enter(&mut harness, false);
    wait_for(&mut harness, "2 of 10,000+ matches");
    enter(&mut harness, true);
    enter(&mut harness, true);
    wait_for(&mut harness, "10,000 of 10,000+ matches");
}

/// After the search kept its limit, deleting pages that held matches makes room again: the
/// pages that were never read are searched, and the count is exact once they are.
#[test]
fn a_search_at_its_limit_goes_on_when_pages_with_matches_are_deleted() {
    const HEAVY: usize = 30;
    const PAGES: usize = 100;
    // A heavy page has 400 matches: the limit is reached on page 26. A light page has one.
    let line = "x ".repeat(40);
    let heavy: Vec<(f32, f32, f32, &str)> = (0..10)
        .map(|n| (40.0, 20.0 + 16.0 * n as f32, 8.0, line.as_str()))
        .collect();
    let light = [(40.0, 20.0, 8.0, "x")];
    let pages: Vec<&[(f32, f32, f32, &str)]> = (0..PAGES)
        .map(|n| if n < HEAVY { &heavy[..] } else { &light[..] })
        .collect();
    let size = PageSize {
        width: 612.0,
        height: 200.0,
    };
    let mut harness = start(vec![make_text_pdf("search-cap-delete", size, &pages)]);
    wait_for(&mut harness, "Viewer page 1");
    search_for(&mut harness, "x");
    wait_until(&mut harness, "the search to stop", |h| !h.state().is_busy());
    assert_eq!(
        harness.state().search_summary().as_deref(),
        Some("1 of 10,000+ matches")
    );

    // Delete the first 50 pages: every match kept is gone, and 50 pages were never read.
    harness.get_by_label("Page 1").click();
    harness.run_steps(2);
    harness.state_mut().tab_mut().unwrap().selection = (0..50).collect();
    harness.key_press(Key::Delete);
    wait_until(&mut harness, "the search to read the rest", |h| {
        h.state().search_summary().as_deref() == Some("1 of 50 matches")
    });
    assert!(!harness.state().is_busy(), "the search is done");
    // The deleted pages' matches are let go, so going on stays within the limit.
    assert_eq!(harness.state().search_matches_kept(), 50);
}

/// Steps until the search has matched `target` pages in all, checking that no frame matches
/// more than `PAGES_PER_FRAME`. Returns the longest frame.
fn watch(harness: &mut Harness<'_, App>, target: usize) -> Duration {
    let (mut worst, mut last) = (Duration::ZERO, harness.state().search_pages_matched());
    let deadline = Instant::now() + Duration::from_secs(60);
    while last < target {
        assert!(Instant::now() < deadline, "the search did not finish");
        let frame = Instant::now();
        harness.step();
        worst = worst.max(frame.elapsed());
        let matched = harness.state().search_pages_matched();
        assert!(
            matched - last <= PAGES_PER_FRAME,
            "a frame matched {} pages",
            matched - last
        );
        last = matched;
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.run_steps(2);
    assert_eq!(last, target, "each page was matched once");
    worst
}
