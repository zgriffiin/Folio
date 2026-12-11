//! End-to-end tests for moving around a document: going to a page, and fitting a whole page.

mod common;

use common::*;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::{Action, App};

fn type_page_number(harness: &mut Harness<'_, App>, text: &str) {
    harness.get_by_label("Page number").type_text(text);
    harness.run_steps(2);
}

#[test]
fn go_to_page_jumps_to_the_typed_number_and_explains_a_bad_one() {
    let widths = [100.0; 8];
    let mut harness = start(make_pdfs("goto", &[("g.pdf", &widths)]));
    wait_for(&mut harness, "g.pdf");
    wait_for(&mut harness, "Viewer page 1");

    // Clicking the page indicator opens the box.
    harness.get_by_label("Page 1 of 8").click();
    wait_for(&mut harness, "Page number");
    type_page_number(&mut harness, "9");
    harness.get_by_label("Go").click();
    wait_for(
        &mut harness,
        "This document has 8 pages. Type a page number from 1 to 8.",
    );
    assert!(
        harness.query_by_label("Viewer page 1").is_some(),
        "a bad number does not move"
    );

    // The box stays open; the user corrects the number and presses Enter.
    harness.key_press(Key::Backspace);
    type_page_number(&mut harness, "7");
    harness.key_press(Key::Enter);
    wait_until(&mut harness, "page 7 to show", |h| {
        h.query_by_label("Viewer page 7").is_some() && h.query_by_label("Viewer page 1").is_none()
    });
    assert!(harness.query_by_label("Page number").is_none(), "the box closed");
    wait_for(&mut harness, "Page 7 of 8");

    // Ctrl+G opens the box too, and Escape closes it without moving.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::G);
    wait_for(&mut harness, "Page number");
    harness.key_press(Key::Escape);
    wait_until(&mut harness, "the box to close", |h| {
        h.query_by_label("Page number").is_none()
    });
    assert!(harness.query_by_label("Viewer page 7").is_some());
}

/// Issue #35: a file opens at "Fit page", so its whole first page shows. "Default zoom" in
/// Settings can make new tabs start at "Fit width" instead; a tab already open keeps its zoom.
#[test]
fn files_open_at_fit_page_or_at_the_default_zoom_chosen_in_settings() {
    let pages: &[f32] = &[200.0, 200.0];
    let files = make_pdfs("fit-page", &[("p.pdf", pages), ("q.pdf", pages)]);
    let mut harness = start(vec![files[0].clone()]);
    wait_for(&mut harness, "p.pdf");
    wait_for(&mut harness, "Viewer page 1");
    let status_top = harness.get_by_label("Page 1 of 2").rect().top();
    let whole = harness.get_by_label("Viewer page 1").rect();
    assert!(
        whole.top() >= 0.0 && whole.bottom() < status_top,
        "the whole page is in view"
    );
    let cut_off = |h: &Harness<'_, App>| h.get_by_label("Viewer page 1").rect().bottom() > status_top;
    let at_fit_page =
        |h: &Harness<'_, App>| (h.get_by_label("Viewer page 1").rect().height() - whole.height()).abs() < 1.0;

    // Fit width makes the page larger, and Fit page brings it back.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Num0);
    wait_until(&mut harness, "fit width to cut the page off", cut_off);
    harness.get_by_label("Fit page (Ctrl+9)").click();
    wait_until(&mut harness, "the page to shrink", at_fit_page);

    // With "Fit width" chosen, the next file opens at fit width, and p.pdf stays at fit page.
    choose_setting(&mut harness, "Fit width");
    harness.state_mut().push_action(Action::Open(vec![files[1].clone()]));
    wait_for(&mut harness, "q.pdf");
    wait_until(&mut harness, "q.pdf to open at fit width", cut_off);
    harness.get_by_label("p.pdf").click();
    wait_until(&mut harness, "p.pdf to stay at fit page", at_fit_page);
}

/// A very tall page (PDF pages go up to 14,400 points) still shows whole with "Fit page".
#[test]
fn fit_page_shows_a_very_tall_page_whole() {
    let tall = make_sized_pdf("fit-tall", "t.pdf", &[(200.0, 14_400.0)]);
    let mut harness = start(vec![tall]);
    wait_for(&mut harness, "Viewer page 1");
    harness.get_by_label("Fit page (Ctrl+9)").click();
    wait_until(&mut harness, "the whole page to be in view", |h| {
        let page = h.get_by_label("Viewer page 1").rect();
        page.top() >= 0.0 && page.bottom() < h.get_by_label("Page 1 of 1").rect().top()
    });
}

/// After "go to" the last page, the indicator must show it, even when the view cannot scroll far
/// enough to put that page at the top: a short document that scrolls a little, and one that fits.
#[test]
fn going_to_the_last_page_shows_it_as_the_current_page() {
    for (name, count) in [("scrolls", 3), ("fits", 2)] {
        let widths = vec![612.0; count];
        let mut harness = start(make_pdfs(&format!("last-{name}"), &[("l.pdf", &widths)]));
        wait_for(&mut harness, "l.pdf");
        wait_for(&mut harness, "Viewer page 1");
        wait_for(&mut harness, &format!("Page 1 of {count}"));

        harness.key_press_modifiers(Modifiers::COMMAND, Key::G);
        wait_for(&mut harness, "Page number");
        type_page_number(&mut harness, &count.to_string());
        harness.key_press(Key::Enter);
        wait_for(&mut harness, &format!("Page {count} of {count}"));
        harness.run_steps(5);
        assert!(
            harness.query_by_label(&format!("Page {count} of {count}")).is_some(),
            "{name}: the indicator keeps showing the last page"
        );
    }
}

#[test]
fn scrolling_to_the_very_end_shows_the_last_page() {
    let mut harness = start(make_pdfs("scroll-end", &[("s.pdf", &[612.0; 3])]));
    wait_for(&mut harness, "Page 1 of 3");
    harness.hover_at(center(&harness, "Viewer page 1"));
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -2000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    wait_for(&mut harness, "Page 3 of 3");
}

#[test]
fn the_current_page_follows_the_view_after_a_zoom_that_keeps_the_scroll_position() {
    let mut harness = start(make_pdfs("pin-zoom", &[("z.pdf", &[100.0; 12])]));
    wait_for(&mut harness, "Page 1 of 12");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::G);
    wait_for(&mut harness, "Page number");
    type_page_number(&mut harness, "3");
    harness.key_press(Key::Enter);
    wait_for(&mut harness, "Page 3 of 12");

    // Zooming out changes every page's place; the view stays at its offset, which is now
    // over another page, so the indicator must not keep naming page 3.
    for _ in 0..3 {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Minus);
        harness.run_steps(3);
    }
    wait_until(&mut harness, "the indicator to follow the zoom", |h| {
        h.query_by_label("Page 3 of 12").is_none()
    });
}
