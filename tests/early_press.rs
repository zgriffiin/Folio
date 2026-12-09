//! End-to-end tests of a press on a page before its text is read. The page has so much tiny
//! text that the worker needs a while to read it, so a press right after the page appears
//! comes first. Each test checks that the press is still waiting for the text, so it cannot pass
//! without the text being late.

mod common;

use common::*;
use egui::{CursorIcon, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::App;
use folio::engine::PageSize;

const WORDS: &str = "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima mike november oscar \
                     papa quebec romeo sierra tango uniform victor whiskey xray yankee zulu";

/// The text of row `n`: rows 0 to 29 are 5 points apart, in a font of 4 points.
fn row(n: usize) -> String {
    format!("row{n:03} {WORDS}")
}

/// Opens a page of 30 rows, and below them 1,000 lines of tiny text, and waits for the page
/// to appear. Its text is not read yet.
fn open(test: &str) -> Harness<'static, App> {
    let mut harness = start(vec![heavy_pdf(test)]);
    wait_for(&mut harness, "Viewer page 1");
    harness
}

/// Writes the page that `open` shows: 30 rows, and below them 1,000 lines of tiny text.
fn heavy_pdf(test: &str) -> std::path::PathBuf {
    let rows: Vec<_> = (0..30).map(|n| (72.0, 10.0 + 5.0 * n as f32, 4.0, row(n))).collect();
    let tiny: Vec<_> = (0..1000)
        .map(|n| (72.0, 170.0 + 0.6 * n as f32, 0.5, format!("tiny{n:03} {WORDS}")))
        .collect();
    let items: Vec<(f32, f32, f32, &str)> = rows
        .iter()
        .chain(&tiny)
        .map(|(x, y, size, text)| (*x, *y, *size, text.as_str()))
        .collect();
    let size = PageSize {
        width: 612.0,
        height: 792.0,
    };
    make_text_pdf(test, size, &[&items])
}

/// A place level with row `n`, `x` points from the left edge of the page.
fn place(harness: &Harness<'_, App>, n: usize, x: f32) -> Pos2 {
    at(harness, 1, x, 8.5 + 5.0 * n as f32)
}

/// A press on the page's text is waiting for the page to be read.
fn waiting(harness: &Harness<'_, App>) -> bool {
    !harness.state().tab().unwrap().waiting.is_empty()
}

/// Presses before the first letter of row `n` and releases past its last, with a move between.
fn drag_along(harness: &mut Harness<'_, App>, n: usize) {
    let (from, to) = (place(harness, n, 60.0), place(harness, n, 600.0));
    harness.hover_at(from);
    harness.step();
    button(harness, from, PointerButton::Primary, true);
    assert!(waiting(harness), "the press waits for the text");
    harness.hover_at(from + (to - from) / 2.0);
    harness.step();
    harness.hover_at(to);
    harness.step();
    button(harness, to, PointerButton::Primary, false);
    assert!(waiting(harness), "and so does the end of the drag");
}

/// Presses and releases `x` points from the left on row `n`, with `keys` held, after moving there.
fn click_with(harness: &mut Harness<'_, App>, n: usize, x: f32, keys: Modifiers) {
    let pos = place(harness, n, x);
    harness.hover_at(pos);
    harness.step();
    button_with(harness, pos, PointerButton::Primary, true, keys);
    button_with(harness, pos, PointerButton::Primary, false, keys);
}

/// Waits for the text of the page: the pointer over row 20 then shows a text cursor.
fn wait_for_text(harness: &mut Harness<'_, App>) {
    harness.hover_at(place(harness, 20, 150.0));
    wait_until(harness, "the text of the page", |h| {
        h.output().platform_output.cursor_icon == CursorIcon::Text
    });
}

#[test]
fn a_press_and_a_drag_before_the_text_is_read_select_where_they_were() {
    let mut harness = open("early-drag");
    drag_along(&mut harness, 20);
    wait_for_text(&mut harness);
    assert_eq!(copy(&mut harness), Some(row(20)));
}

#[test]
fn a_shift_click_before_the_text_is_read_grows_from_the_first_press() {
    let mut harness = open("early-shift");
    click_with(&mut harness, 20, 60.0, Modifiers::NONE);
    assert!(waiting(&harness), "the press waits for the text");
    click_with(&mut harness, 25, 600.0, Modifiers::SHIFT);
    assert!(waiting(&harness), "the press and the shift-click wait");
    wait_for_text(&mut harness);
    let copied = copy(&mut harness).expect("something is copied");
    assert!(copied.starts_with("row020 "), "from row 20: {copied}");
    assert!(
        copied.contains("row025 ") && copied.ends_with("zulu"),
        "to row 25: {copied}"
    );
}

#[test]
fn select_all_before_the_text_is_read_is_not_replaced_by_the_press() {
    let mut harness = open("early-all");
    click_with(&mut harness, 20, 60.0, Modifiers::NONE);
    assert!(waiting(&harness), "the press waits for the text");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    wait_for_text(&mut harness);
    let copied = copy(&mut harness).expect("something is copied");
    assert!(copied.starts_with("row000 "), "from the first row: {copied}");
    assert!(copied.contains("row029 "), "to the last: {copied}");
}

#[test]
fn a_copy_asked_for_before_the_text_is_read_waits_for_it() {
    let mut harness = open("early-copy");
    drag_along(&mut harness, 20);
    // No waiting for the text: the copy itself waits, and then copies the dragged row.
    assert_eq!(copy(&mut harness), Some(row(20)));
}

#[test]
fn a_copy_waiting_for_a_press_is_dropped_when_the_user_switches_tabs() {
    let other = make_pdfs("early-switch", &[("other.pdf", &[300.0])]).remove(0);
    let mut harness = start(vec![other, heavy_pdf("early-switch")]);
    // The files open in order, so the heavy page's tab opens last and is the active one.
    wait_until(&mut harness, "the heavy page in view", |h| {
        h.state().tab().is_some_and(|t| t.name == "text.pdf") && h.query_by_label("Viewer page 1").is_some()
    });
    drag_along(&mut harness, 20);
    harness.event(egui::Event::Copy);
    harness.step();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Tab);
    // The press can only settle in its own tab, so the copy must not wait for it in the other.
    wait_until(&mut harness, "the copy to stop waiting", |h| !h.state().is_busy());
}
