//! End-to-end test of the toolbar in the narrowest window Folio allows: every control stays in
//! the window, and none covers another.

mod common;

use common::*;
use egui::Rect;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::App;

/// The smallest window width Folio allows.
const NARROWEST: f32 = 640.0;

/// The controls above the pages, by label, with where they are.
fn controls(harness: &Harness<'_, App>) -> Vec<(String, Rect)> {
    let pages_top = harness.get_by_label("Viewer page 1").rect().top();
    harness
        .query_all_by(|n| n.label().is_some())
        .map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect()))
        .filter(|(_, r)| r.bottom() <= pages_top)
        .collect()
}

/// Checks the controls above the pages, of which `shown` must be some.
fn check(harness: &Harness<'_, App>, layout: &str, shown: &[&str]) {
    let controls = controls(harness);
    for (label, rect) in &controls {
        assert!(
            rect.left() >= 0.0 && rect.right() <= NARROWEST,
            "{layout}: {label} is outside the window: {rect:?}"
        );
    }
    for (i, (a, ra)) in controls.iter().enumerate() {
        for (b, rb) in &controls[i + 1..] {
            // A tab holds its close button; that is not one covering the other.
            let nested = ra.contains_rect(*rb) || rb.contains_rect(*ra);
            assert!(
                nested || !ra.shrink(1.0).intersects(*rb),
                "{layout}: {a} {ra:?} covers {b} {rb:?}"
            );
        }
    }
    for label in shown {
        assert!(controls.iter().any(|(l, _)| l == label), "{layout}: {label} is shown");
    }
}

#[test]
fn in_the_narrowest_window_every_toolbar_control_is_in_view() {
    let mut harness = start(make_pdfs("narrow", &[("a long file name.pdf", &[612.0; 12])]));
    wait_for(&mut harness, "Viewer page 1");
    harness.set_size(egui::vec2(NARROWEST, 600.0));
    harness.run_steps(4);
    let tools = ["Open settings", "Fill & Sign", "Save (Ctrl+S). Save as: Ctrl+Shift+S"];
    let with_tabs = [&tools[..], &["Open a PDF", "Recent files"]].concat();
    check(&harness, "tabs on top", &with_tabs);
    // Wide again, the tabs and the tools share one row again, and the bar is one row high.
    harness.set_size(egui::vec2(WIDTH, 600.0));
    harness.run_steps(4);
    let tab = harness.get_by_label("a long file name.pdf").rect();
    let settings = harness.get_by_label("Open settings").rect();
    assert!(
        (tab.center().y - settings.center().y).abs() < 4.0,
        "one row: {tab:?} {settings:?}"
    );
    let pages_top = harness.get_by_label("Viewer page 1").rect().top();
    assert!(
        pages_top < settings.bottom() + 40.0,
        "the bar is one row high: pages at {pages_top}"
    );
    harness.set_size(egui::vec2(NARROWEST, 600.0));
    harness.run_steps(4);
    // The tabs, and the buttons that open a file, go to a panel on the right.
    choose_setting(&mut harness, "Tabs on the right");
    harness.run_steps(4);
    check(&harness, "tabs on the right", &tools);
}

/// With many files open, the active tab stays in view when the window gets too narrow for the
/// tabs to share a row with the tools, and they move to a row of their own.
#[test]
fn the_active_tab_stays_in_view_when_the_tabs_get_a_row_of_their_own() {
    let names: Vec<String> = (1..=10).map(|n| format!("file {n}.pdf")).collect();
    let files: Vec<(&str, &[f32])> = names.iter().map(|n| (n.as_str(), &[612.0][..])).collect();
    let mut harness = start(make_pdfs("narrow-tabs", &files));
    wait_for(&mut harness, "file 10.pdf");
    wait_until(&mut harness, "the last file to be active", |h| {
        h.state().tab().is_some_and(|t| t.name == "file 10.pdf")
    });
    harness.set_size(egui::vec2(NARROWEST, 600.0));
    harness.run_steps(6);
    let tab = harness.get_by_label("file 10.pdf").rect();
    assert!(
        tab.left() >= 0.0 && tab.right() <= NARROWEST,
        "the active tab is in view: {tab:?}"
    );
    // Just wide enough for the tabs to share the row with the tools again: the strip is now
    // much narrower, and still shows the active tab.
    harness.set_size(egui::vec2(1080.0, 600.0));
    harness.run_steps(6);
    let tab = harness.get_by_label("file 10.pdf").rect();
    let save = harness.get_by_label("Save (Ctrl+S). Save as: Ctrl+Shift+S").rect();
    assert!(
        (tab.center().y - save.center().y).abs() < 4.0,
        "one row again: {tab:?} {save:?}"
    );
    assert!(
        tab.left() >= 0.0 && tab.right() <= save.left(),
        "the active tab is in view: {tab:?}, tools from {save:?}"
    );
}
