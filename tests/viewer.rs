//! End-to-end tests for moving around a document: going to a page, and fitting a whole page.

mod common;

use common::*;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::{Action, App, Zoom};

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
    let view_bottom = harness.ctx.content_rect().bottom();
    let whole = harness.get_by_label("Viewer page 1").rect();
    assert!(
        whole.top() >= 0.0 && whole.bottom() < view_bottom,
        "the whole page is in view"
    );
    let cut_off = |h: &Harness<'_, App>| h.get_by_label("Viewer page 1").rect().bottom() > view_bottom;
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

/// Issue #37: no bar runs along the foot of the window, so the pages reach it. With the toolbar
/// on the left and the tabs on the right, no row runs along the top either: the tools stack
/// down the left side, and the page number and zoom float in the bottom-right corner.
#[test]
fn the_pages_get_the_window_height_and_the_toolbar_can_go_on_the_left() {
    // Tall pages, so "Fit page" is set by the height of the view.
    let tall = (200.0, 400.0);
    let mut harness = start(vec![make_sized_pdf("toolbar-left", "t.pdf", &[tall, tall])]);
    wait_for(&mut harness, "Viewer page 1");
    let window = harness.ctx.content_rect();
    let page = |h: &Harness<'_, App>| h.get_by_label("Viewer page 1").rect();
    // Fit page leaves the viewer's margin of 24 points under the page, and nothing more.
    assert!(page(&harness).bottom() > window.bottom() - 30.0, "{:?}", page(&harness));
    let below_header = harness.get_by_label("Open settings").rect().bottom();
    assert!(page(&harness).top() > below_header, "the toolbar is on top");

    choose_setting(&mut harness, "Tabs on the right");
    let with_header = page(&harness).height();
    // Chosen again, so the view was sent to page 1, as after "Go to page".
    harness.get_by_label("Fit page (Ctrl+9)").click();
    harness.run_steps(3);
    choose_setting(&mut harness, "Toolbar on the left");
    wait_until(&mut harness, "the page to grow", |h| {
        page(h).height() > with_header + 20.0
    });
    // The bigger view keeps showing the whole page, from its top.
    let top = page(&harness).top();
    assert!((top - 24.0).abs() < 2.0, "page 1 starts below the view's margin: {top}");
    let save = harness.get_by_label("Save (Ctrl+S). Save as: Ctrl+Shift+S").rect();
    assert!(
        save.left() < 20.0 && save.top() < 30.0,
        "the tools are on the left: {save:?}"
    );
    for corner in ["Page 1 of 2", "Zoom in (Ctrl+Plus)"] {
        let rect = harness.get_by_label(corner).rect();
        // The page area ends where the list of tabs on the right begins.
        let in_corner = rect.left() > window.center().x && rect.bottom() > window.bottom() - 60.0;
        assert!(
            in_corner,
            "{corner} is in the bottom-right corner of the pages: {rect:?}"
        );
    }

    // Fill & Sign is an icon in the strip, and still opens its bar.
    harness.get_by_label("Fill & Sign").click();
    wait_for(&mut harness, "Close Fill & Sign");
}

/// A note, such as a hint, lets clicks through to the page under it: only a message with a
/// button takes them.
#[test]
fn a_note_lets_clicks_through_to_the_page() {
    let mut harness = start(make_pdfs("note-click", &[("n.pdf", &[612.0])]));
    wait_for(&mut harness, "Viewer page 1");
    harness.state_mut().push_action(Action::InsertBlank(true));
    let note = "Select a page first. The blank page gets the same size.";
    wait_for(&mut harness, note);
    let at = harness.get_by_label(note).rect().center();
    let layer = harness.ctx.layer_id_at(at).map(|l| l.order);
    assert_ne!(layer, Some(egui::Order::Foreground), "the note takes no click");
}

/// In a short window the tools on the left scroll, so none covers another, and Settings can
/// still be reached.
#[test]
fn in_a_short_window_the_left_toolbar_scrolls_to_settings() {
    let mut harness = start(make_pdfs("left-short", &[("s.pdf", &[612.0])]));
    wait_for(&mut harness, "Viewer page 1");
    choose_setting(&mut harness, "Toolbar on the left");
    // The smallest window Folio allows.
    harness.set_size(egui::vec2(WIDTH, 420.0));
    harness.run_steps(3);
    let tools: Vec<egui::Rect> = harness
        .query_all_by(|n| n.label().is_some())
        .map(|n| n.rect())
        .filter(|r| r.right() < 48.0 && r.height() < 48.0)
        .collect();
    for (i, a) in tools.iter().enumerate() {
        for b in &tools[i + 1..] {
            assert!(!a.shrink(1.0).intersects(*b), "{a:?} covers {b:?}");
        }
    }
    let save = harness.get_by_label("Save (Ctrl+S). Save as: Ctrl+Shift+S").rect();
    harness.hover_at(save.center());
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -2000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    harness.run_steps(5);
    let settings = harness.get_by_label("Open settings").rect();
    assert!(settings.bottom() <= 420.0, "Settings is in the window: {settings:?}");
    harness.get_by_label("Open settings").click();
    wait_for(&mut harness, "Toolbar on top");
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
        page.top() >= 0.0 && page.bottom() < h.ctx.content_rect().bottom()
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

/// Issue #47: a zoom keeps the view on the page it showed. The keys keep the current page; the
/// mouse wheel keeps the spot under the pointer where it is.
#[test]
fn zooming_keeps_the_view_on_the_same_page() {
    let mut harness = start(make_pdfs("zoom-place", &[("z.pdf", &[612.0; 12])]));
    wait_for(&mut harness, "Page 1 of 12");
    let keys = [
        Key::Minus,
        Key::Minus,
        Key::Minus,
        Key::Plus,
        Key::Plus,
        Key::Plus,
        Key::Plus,
    ];
    // A page in the middle, and the last page, where the view ends below the page that a third
    // of the way down the view shows.
    for page in ["12", "5"] {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::G);
        wait_for(&mut harness, "Page number");
        type_page_number(&mut harness, page);
        harness.key_press(Key::Enter);
        let indicator = format!("Page {page} of 12");
        wait_for(&mut harness, &indicator);
        for (n, key) in keys.into_iter().enumerate() {
            harness.key_press_modifiers(Modifiers::COMMAND, key);
            harness.run_steps(3);
            assert!(
                harness.query_by_label(&indicator).is_some(),
                "zoom {n} ({key:?}) left page {page}"
            );
        }
    }

    let spot = at(&harness, 5, 300.0, 200.0);
    harness.hover_at(spot);
    harness.step();
    harness.event(egui::Event::Zoom(0.5));
    harness.run_steps(3);
    let after = at(&harness, 5, 300.0, 200.0);
    // Down the page only: a page narrower than the view stays in its middle.
    assert!(
        (after.y - spot.y).abs() < 2.0,
        "the spot under the pointer moved: {spot:?} to {after:?}"
    );
}

/// At "Fit page", a page reached with "Go to page" stays in view when the window widens, even
/// where the view could not scroll that page up to its top.
#[test]
fn a_resize_keeps_a_page_reached_with_go_to_page_in_view() {
    let sizes = [(1000.0, 500.0), (1000.0, 100.0), (1000.0, 100.0)];
    let mut harness = start(vec![make_sized_pdf("goto-resize", "g.pdf", &sizes)]);
    harness.set_size(egui::vec2(820.0, 520.0));
    wait_for(&mut harness, "Page 1 of 3");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::G);
    wait_for(&mut harness, "Page number");
    type_page_number(&mut harness, "3");
    harness.key_press(Key::Enter);
    wait_for(&mut harness, "Page 3 of 3");
    wait_for(&mut harness, "Viewer page 3");
    // Wider, then shorter: the page grows, then shrinks to fit a shorter view.
    for size in [(1150.0, 520.0), (1150.0, 380.0)] {
        harness.set_size(egui::vec2(size.0, size.1));
        harness.run_steps(4);
        assert!(
            harness.query_by_label("Viewer page 3").is_some() && harness.query_by_label("Page 3 of 3").is_some(),
            "at {size:?}, page 3 is still in view and current"
        );
    }
}

/// At "Fit width", a reader halfway down a tall page stays there when the window's width
/// changes; it does not jump back to the top of the page.
#[test]
fn a_resize_at_fit_width_keeps_the_place_in_the_page() {
    let tall = (612.0, 1584.0);
    let mut harness = start(vec![make_sized_pdf("fit-width-resize", "w.pdf", &[tall; 3])]);
    wait_for(&mut harness, "Viewer page 1");
    harness.state_mut().push_action(Action::SetZoom(Zoom::FitWidth));
    harness.run_steps(3);
    harness.hover_at(at(&harness, 1, 300.0, 100.0));
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -1500.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    // How far down page 1 the top of the view is.
    let view_top = harness.get_by_label("Open settings").rect().bottom() + 6.0;
    let down = move |h: &Harness<'_, App>| {
        let page = h.get_by_label("Viewer page 1").rect();
        (view_top - page.top()) / page.height()
    };
    wait_until(&mut harness, "the view to be partway down page 1", |h| down(h) > 0.2);
    harness.run_steps(10);
    let before = down(&harness);
    harness.set_size(egui::vec2(WIDTH - 80.0, 800.0));
    harness.run_steps(4);
    let after = down(&harness);
    assert!(
        (after - before).abs() < 0.03,
        "the place moved from {before} to {after}"
    );
}
