//! End-to-end tests of searching a document: Ctrl+F, the count beside the field, moving
//! between matches, and what edits do to the results.

mod common;

use common::*;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::{App, PAGES_PER_FRAME};
use folio::engine::PageSize;
use std::time::{Duration, Instant};

type Item = (f32, f32, f32, &'static str);

const TALL: PageSize = PageSize {
    width: 612.0,
    height: 600.0,
};

/// Opens a PDF of `pages` and waits until the first page is drawn.
fn open(test: &str, size: PageSize, pages: &[&[Item]]) -> Harness<'static, App> {
    let mut harness = start(vec![make_text_pdf(test, size, pages)]);
    wait_for(&mut harness, "Viewer page 1");
    harness
}

/// Opens the search box if it is closed, and replaces what is in it with `phrase`.
fn search_for(harness: &mut Harness<'_, App>, phrase: &str) {
    if harness.query_by_label("Search").is_none() {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::F);
        harness.run_steps(2);
    }
    harness.get_by_label("Search").click();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.get_by_label("Search").type_text(phrase);
    harness.run_steps(2);
}

fn enter(harness: &mut Harness<'_, App>, shift: bool) {
    let modifiers = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
    harness.key_press_modifiers(modifiers, Key::Enter);
    harness.run_steps(2);
}

/// Clicks a page's thumbnail, which takes the keyboard away from the search box.
fn click_page(harness: &mut Harness<'_, App>, page: usize) {
    harness.get_by_label(&format!("Page {page}")).click();
    harness.run_steps(2);
}

const APPLES: [&[Item]; 4] = [
    &[(72.0, 100.0, 12.0, "Apple pie for dessert")],
    &[(72.0, 100.0, 12.0, "An apple tart and APPLE juice")],
    &[(72.0, 100.0, 12.0, "Nothing sweet here")],
    &[(72.0, 100.0, 12.0, "One last apple")],
];

#[test]
fn search_finds_matches_on_every_page_and_counts_them() {
    let mut harness = open("search-count", TALL, &APPLES);
    search_for(&mut harness, "apple");
    wait_for(&mut harness, "1 of 4 matches");
    search_for(&mut harness, "tart and apple");
    wait_for(&mut harness, "1 of 1 match");
    search_for(&mut harness, "pineapple");
    wait_for(&mut harness, "No matches");
}

#[test]
fn typing_waits_for_a_pause_before_it_searches() {
    let mut harness = open("search-debounce", TALL, &APPLES);
    search_for(&mut harness, "apple");
    assert_eq!(
        harness.state().search_pages_matched(),
        0,
        "nothing is matched while typing"
    );
    wait_for(&mut harness, "1 of 4 matches");
    assert_eq!(harness.state().search_pages_matched(), 4, "each page is matched once");
}

#[test]
fn enter_and_shift_enter_go_to_the_next_and_previous_match_and_scroll_to_it() {
    // The needle is on pages 1, 3 and 6, each far enough down the page to need a scroll.
    let needle: &[Item] = &[(72.0, 300.0, 12.0, "A needle in the page")];
    let hay: &[Item] = &[(72.0, 300.0, 12.0, "Only hay here")];
    let mut harness = open("search-go", TALL, &[needle, hay, needle, hay, hay, needle]);
    search_for(&mut harness, "needle");
    wait_for(&mut harness, "1 of 3 matches");
    wait_for(&mut harness, "Page 1 of 6");
    // Each step is a key press and a wait for the count and the page the view settles on.
    let steps = [
        (false, "2 of 3 matches", "Page 3 of 6"),
        (false, "3 of 3 matches", "Page 6 of 6"),
        (false, "1 of 3 matches", "Page 1 of 6"),
        (true, "3 of 3 matches", "Page 6 of 6"),
        (true, "2 of 3 matches", "Page 3 of 6"),
    ];
    for (shift, count, page) in steps {
        enter(&mut harness, shift);
        wait_for(&mut harness, count);
        wait_for(&mut harness, page);
    }
}

const PREVIOUS: &str = "Previous match (Shift+Enter)";
const NEXT: &str = "Next match (Enter)";

#[test]
fn the_count_is_in_the_box_and_the_buttons_follow_the_matches() {
    let mut harness = open("search-box", TALL, &APPLES);
    search_for(&mut harness, "zzz");
    wait_for(&mut harness, "No matches");
    // "No matches" is on the row of the field, right of it.
    let (field, count) = (
        harness.get_by_label("Search").rect(),
        harness.get_by_label("No matches").rect(),
    );
    assert!(count.left() >= field.right(), "the count is beside the field");
    assert!(field.y_range().contains(count.center().y), "and on its row");
    let disabled = |h: &Harness<'_, App>, label: &str| h.get_by_label(label).accesskit_node().is_disabled();
    assert!(
        disabled(&harness, PREVIOUS) && disabled(&harness, NEXT),
        "nothing to go to"
    );
    // Each button shows its tooltip: the label is then on the button and on the tooltip.
    for label in [PREVIOUS, NEXT, "Close search (Esc)"] {
        harness.hover_at(center(&harness, label));
        harness.run_steps(40);
        assert!(harness.get_all_by_label(label).count() >= 2, "{label} has no tooltip");
    }
    search_for(&mut harness, "apple");
    wait_for(&mut harness, "1 of 4 matches");
    assert!(
        !disabled(&harness, PREVIOUS) && !disabled(&harness, NEXT),
        "there are matches"
    );
    // Escape closes the box when it has no matches, too.
    search_for(&mut harness, "zzz");
    wait_for(&mut harness, "No matches");
    harness.key_press(Key::Escape);
    harness.run_steps(3);
    assert!(harness.query_by_label("Search").is_none(), "the box closed");
}

#[test]
fn escape_closes_the_box_and_clears_the_matches() {
    let mut harness = open("search-escape", TALL, &APPLES);
    search_for(&mut harness, "apple");
    wait_for(&mut harness, "1 of 4 matches");
    harness.key_press(Key::Escape);
    harness.run_steps(3);
    assert!(harness.query_by_label("Search").is_none(), "the box closed");
    assert!(harness.query_by_label("1 of 4 matches").is_none(), "the count went");
    assert_eq!(harness.state().search_summary(), None);
    // Ctrl+F opens it empty again.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::F);
    harness.run_steps(2);
    assert!(harness.query_by_label("Search").is_some());
    assert_eq!(harness.state().search_summary(), None);
}

#[test]
fn results_follow_their_pages_through_a_delete_a_move_and_undo() {
    let mut harness = open("search-edits", TALL, &APPLES);
    search_for(&mut harness, "apple");
    wait_for(&mut harness, "1 of 4 matches");
    enter(&mut harness, false);
    enter(&mut harness, false);
    enter(&mut harness, false);
    wait_for(&mut harness, "4 of 4 matches");

    // Delete page 1: its match is gone, and the current match is still the one on "One last apple".
    click_page(&mut harness, 1);
    harness.key_press(Key::Delete);
    wait_for(&mut harness, "3 of 3 matches");

    // Undo brings its match back.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    wait_for(&mut harness, "4 of 4 matches");

    // Move the last page, with the current match, to the front: it is the first match now.
    let (page, top) = (
        center(&harness, "Page 4"),
        harness.get_by_label("Page 1").rect().top() + 4.0,
    );
    drag(&mut harness, page, egui::pos2(page.x, top));
    wait_for(&mut harness, "1 of 4 matches");
    // The whole document was matched once: edits did not read or match a page again.
    assert_eq!(harness.state().search_pages_matched(), 4);
}

#[test]
fn a_phrase_across_a_line_break_is_found() {
    let wrapped: &[Item] = &[
        (72.0, 100.0, 12.0, "The quick brown"),
        (72.0, 116.0, 12.0, "fox jumps over"),
        (72.0, 132.0, 12.0, "the lazy dog."),
    ];
    let mut harness = open("search-wrap", TALL, &[wrapped]);
    search_for(&mut harness, "brown fox jumps");
    wait_for(&mut harness, "1 of 1 match");
    search_for(&mut harness, "brown  dog");
    wait_for(&mut harness, "No matches");
    search_for(&mut harness, "over the lazy");
    wait_for(&mut harness, "1 of 1 match");
}

#[test]
fn a_large_document_is_matched_a_few_pages_at_a_time_and_each_page_once() {
    const PAGES: usize = 300;
    let texts: Vec<String> = (0..PAGES)
        .map(|n| format!("Page {n} {}", if n % 2 == 0 { "has a needle" } else { "is hay" }))
        .collect();
    let items: Vec<[(f32, f32, f32, &str); 1]> = texts.iter().map(|t| [(72.0, 100.0, 12.0, t.as_str())]).collect();
    let pages: Vec<&[(f32, f32, f32, &str)]> = items.iter().map(|i| &i[..]).collect();
    let size = PageSize {
        width: 612.0,
        height: 200.0,
    };
    let mut harness = start(vec![make_text_pdf("search-large", size, &pages)]);
    wait_for(&mut harness, "Viewer page 1");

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
    let texts: Vec<String> = (0..300).map(|n| format!("Page {n} is hay")).collect();
    let items: Vec<[(f32, f32, f32, &str); 1]> = texts.iter().map(|t| [(72.0, 100.0, 12.0, t.as_str())]).collect();
    let pages: Vec<&[(f32, f32, f32, &str)]> = items.iter().map(|i| &i[..]).collect();
    let size = PageSize {
        width: 612.0,
        height: 200.0,
    };
    let mut harness = start(vec![make_text_pdf("search-close", size, &pages)]);
    wait_for(&mut harness, "Viewer page 1");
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
