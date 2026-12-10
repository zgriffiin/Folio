//! End-to-end tests of searching a document: Ctrl+F, the count beside the field, moving
//! between matches, and what edits do to the results.

mod common;

use common::*;
use egui::{Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::App;
use folio::engine::PageSize;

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

/// A tab can open in the middle of a frame, when dragged pages hover it. Its search must not
/// look for a match on a page that was deleted while the tab was in the background.
#[test]
fn a_tab_opened_by_dragged_pages_survives_a_deleted_match_page() {
    let text = make_text_pdf("search-stale", TALL, &APPLES);
    let other = make_pdfs("search-stale-other", &[("b.pdf", &[300.0])]).remove(0);
    let mut harness = start(vec![text, other]);
    wait_for(&mut harness, "b.pdf");
    harness.get_by_label("text.pdf").click();
    wait_for(&mut harness, "Viewer page 1");
    // Only pages in view keep their text, so showing the match again must read page 4 again.
    harness.state_mut().limit_text_cache(1);
    click_page(&mut harness, 4);
    search_for(&mut harness, "last apple");
    wait_for(&mut harness, "1 of 1 match");
    harness.get_by_label("Page 4 of 4").click();
    wait_for(&mut harness, "Page number");
    harness.get_by_label("Page number").type_text("1");
    harness.get_by_label("Go").click();
    wait_for(&mut harness, "Page 1 of 4");
    harness.run_steps(5);

    // The match is asked for again. Before page 4's text is back, the selected page 4 is
    // deleted and b.pdf becomes active, in one frame.
    harness.get_by_label("Next match (Enter)").click();
    harness.step();
    delete_and_click(&mut harness, "b.pdf");
    wait_for(&mut harness, "Page 1 of 1");
    wait_for(&mut harness, "text.pdf (unsaved changes)");

    // A page of b.pdf dragged over the text.pdf tab opens it after a moment.
    let (from, to) = (
        center(&harness, "Page 1"),
        center(&harness, "text.pdf (unsaved changes)"),
    );
    harness.hover_at(from);
    harness.step();
    harness.drag_at(from);
    harness.step();
    harness.hover_at(to);
    wait_for(&mut harness, "Page 3");
    harness.drop_at(to);
    wait_for(&mut harness, "Page 4");
}

/// Presses Delete and clicks `label` in one frame. The harness runs a frame for each queued
/// event, so the events go straight into one frame's input instead.
fn delete_and_click(harness: &mut Harness<'_, App>, label: &str) {
    let pos = center(harness, label);
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let input = harness.input_mut();
    input.events.push(egui::Event::PointerMoved(pos));
    input.events.push(egui::Event::Key {
        key: Key::Delete,
        pressed: true,
        modifiers: Modifiers::NONE,
        repeat: false,
        physical_key: None,
    });
    input.events.push(press(true));
    input.events.push(press(false));
    harness.step();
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

/// The rectangles drawn as highlights in the last frame: matches, and the current match.
fn highlights(harness: &Harness<'_, App>) -> (usize, usize) {
    // The colors of `ui_search`, as the painter keeps them.
    let (found, current) = (
        egui::Color32::from_rgba_premultiplied(110, 85, 0, 110),
        egui::Color32::from_rgba_premultiplied(170, 76, 0, 170),
    );
    fn count(shape: &egui::Shape, colors: (egui::Color32, egui::Color32), n: &mut (usize, usize)) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| count(s, colors, n)),
            egui::Shape::Rect(r) if r.fill == colors.0 => n.0 += 1,
            egui::Shape::Rect(r) if r.fill == colors.1 => n.1 += 1,
            _ => {}
        }
    }
    let mut n = (0, 0);
    for clipped in &harness.output().shapes {
        count(&clipped.shape, (found, current), &mut n);
    }
    n
}

#[test]
fn matches_in_view_are_highlighted_and_the_highlights_go_with_the_box() {
    let mut harness = open("search-highlights", TALL, &APPLES);
    // Page 1, the only page in view, has four e's: one is the current match.
    search_for(&mut harness, "e");
    wait_for(&mut harness, "1 of 13 matches");
    assert_eq!(highlights(&harness), (3, 1));
    harness.key_press(Key::Escape);
    harness.run_steps(3);
    assert_eq!(highlights(&harness), (0, 0), "Escape clears the highlights");
}
