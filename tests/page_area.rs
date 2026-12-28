//! End-to-end tests that nothing stays over the pages (#48): the page number and zoom are in the
//! toolbar, the count of selected pages is in the thumbnail panel, and problems and the print
//! progress are in a bar that moves the pages down.

mod common;

use common::fake_print::fake;
use common::*;
use egui::{Key, Modifiers, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::{Action, App, Zoom};
use std::path::PathBuf;

const PAGE_1: &str = "Viewer page 1";

fn page(harness: &Harness<'_, App>, label: &str) -> Rect {
    harness.get_by_label(label).rect()
}

/// Checks that nothing with a label is over a page in the view.
fn check_nothing_over_the_pages(harness: &Harness<'_, App>, case: &str) {
    let labelled: Vec<(String, Rect)> = harness
        .query_all_by(|n| n.label().is_some())
        .map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect()))
        .collect();
    let (pages, mut others): (Vec<_>, Vec<_>) = labelled.iter().partition(|(l, _)| l.starts_with("Viewer page"));
    assert!(!pages.is_empty(), "{case}: a page shows");
    let area = page(harness, "Page text");
    others.retain(|(label, _)| label != "Page text");
    for (name, rect) in &pages {
        let shown = rect.intersect(area).shrink(1.0);
        for (label, over) in &others {
            assert!(
                !shown.intersects(*over),
                "{case}: {label} {over:?} covers {name} {rect:?}"
            );
        }
    }
}

/// With the toolbar on the left, the page number and zoom are at the foot of the strip, and no
/// part of a page is covered at any zoom, also with a page selected, or at the end.
#[test]
fn with_the_toolbar_on_the_left_nothing_covers_a_page() {
    // Wide pages, which would reach under a box in a corner of the page area.
    let wide = (900.0, 700.0);
    let mut harness = start(vec![make_sized_pdf("area-left", "w.pdf", &[wide; 3])]);
    wait_for(&mut harness, PAGE_1);
    choose_setting(&mut harness, "Toolbar on the left");
    harness.get_by_label("Page 1").click();
    harness.run_steps(3);
    let window = harness.ctx.content_rect();
    let foot = [
        "Page 1 of 3",
        "Zoom out (Ctrl+Minus)",
        "Zoom in (Ctrl+Plus)",
        "Fit width (Ctrl+0)",
        "Fit page (Ctrl+9)",
    ];
    for label in foot {
        let rect = page(&harness, label);
        assert!(
            rect.right() <= 48.0 && rect.top() > window.center().y && rect.bottom() <= window.bottom(),
            "{label} is at the foot of the strip: {rect:?}"
        );
    }
    for (case, zoom) in [("fit page", Zoom::FitPage), ("fit width", Zoom::FitWidth)] {
        harness.state_mut().push_action(Action::SetZoom(zoom));
        harness.run_steps(3);
        check_nothing_over_the_pages(&harness, case);
        harness.state_mut().tab_mut().unwrap().scroll_to = Some(2);
        harness.run_steps(3);
        check_nothing_over_the_pages(&harness, &format!("{case}, at the end"));
    }

    // The page number still opens "Go to page".
    harness.get_by_label("Page 3 of 3").click();
    wait_for(&mut harness, "Page number");
}

/// A document with many pages has a page number too wide for one line of the strip.
#[test]
fn a_long_page_number_fits_in_the_left_toolbar() {
    let mut harness = start(vec![make_sized_pdf("area-many", "m.pdf", &[(200.0, 200.0); 1200])]);
    wait_for(&mut harness, PAGE_1);
    choose_setting(&mut harness, "Toolbar on the left");
    let first = page(&harness, "Page 1 of 1200");
    assert!(first.left() >= 0.0 && first.right() <= 48.0, "{first:?}");
    harness.state_mut().tab_mut().unwrap().scroll_to = Some(1199);
    wait_for(&mut harness, "Page 1200 of 1200");
    let last = page(&harness, "Page 1200 of 1200");
    assert_eq!(first, last, "the button keeps its place and size");
}

#[test]
fn the_count_of_selected_pages_is_in_the_thumbnail_panel() {
    let mut harness = start(make_pdfs("area-count", &[("c.pdf", &[612.0; 3])]));
    wait_for(&mut harness, PAGE_1);
    assert!(harness.query_by_label_contains("selected").is_none());
    harness.get_by_label("Page 1").click();
    wait_for(&mut harness, "1 page selected");
    harness.get_by_label("Page 3").click_modifiers(Modifiers::SHIFT);
    wait_for(&mut harness, "3 pages selected");
    let thumbs = page(&harness, "Page 1").x_range();
    let count = page(&harness, "3 pages selected");
    assert!(
        thumbs.contains(count.left()) && thumbs.contains(count.right()),
        "{count:?}"
    );
    check_nothing_over_the_pages(&harness, "three selected");
}

fn damaged_files(names: &[&str]) -> Vec<PathBuf> {
    let folder = test_folder("folio-area", "damaged");
    let files = names.iter().map(|name| folder.join(name));
    files.inspect(|f| std::fs::write(f, "no PDF").unwrap()).collect()
}

/// Problems move the pages down, stack, and stay until they are dismissed. Then the pages move
/// back up.
#[test]
fn problems_show_in_a_bar_that_moves_the_pages_down() {
    let mut harness = start(make_pdfs("area-problem", &[("p.pdf", &[612.0; 2])]));
    wait_for(&mut harness, PAGE_1);
    harness.state_mut().push_action(Action::SetZoom(Zoom::Scale(0.5)));
    harness.run_steps(3);
    let before = page(&harness, PAGE_1);
    let mut top = before.top();
    for file in damaged_files(&["one.pdf", "two.pdf"]) {
        harness.state_mut().push_action(Action::Open(vec![file]));
        wait_until(&mut harness, "the problem to move the page down", |h| {
            page(h, PAGE_1).top() > top + 20.0
        });
        top = page(&harness, PAGE_1).top();
    }
    for name in ["one.pdf", "two.pdf"] {
        let problem = harness.get_by_label_contains(name).rect();
        assert!(problem.bottom() < top, "{name} is above the page: {problem:?}");
    }
    check_nothing_over_the_pages(&harness, "two problems");
    for left in [1, 0] {
        harness.get_all_by_label("Dismiss message").next().unwrap().click();
        harness.run_steps(3);
        assert_eq!(harness.query_all_by_label("Dismiss message").count(), left);
    }
    assert_eq!(page(&harness, PAGE_1), before, "the page is back where it was");
}

/// The print progress is in the bar too, and goes with the job. The note that says how the job
/// ended floats, so it moves nothing.
#[test]
fn the_print_progress_shows_in_the_bar_while_the_job_runs() {
    let mut harness = start(make_pdfs("area-print", &[("q.pdf", &[612.0; 2])]));
    let fake = fake(&mut harness, true);
    wait_for(&mut harness, PAGE_1);
    harness.state_mut().push_action(Action::SetZoom(Zoom::Scale(0.5)));
    harness.run_steps(3);
    let before = page(&harness, PAGE_1);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::P);
    wait_for(&mut harness, "Printing page 1 of 2");
    harness.run_steps(2);
    let progress = page(&harness, "Printing page 1 of 2");
    assert!(
        page(&harness, PAGE_1).top() > before.top() + 20.0,
        "the page moved down"
    );
    assert!(progress.bottom() < page(&harness, PAGE_1).top());
    check_nothing_over_the_pages(&harness, "printing");
    harness.get_by_label("Cancel printing").click();
    harness.run_steps(2);
    fake.permits.send(()).unwrap();
    wait_for(&mut harness, "Printing was cancelled.");
    harness.run_steps(2);
    assert_eq!(page(&harness, PAGE_1), before, "the page is back where it was");
}
