//! End-to-end tests of text selection: drive the page view with the pointer and keyboard as a
//! user would, and check what Folio copies to the clipboard.

mod common;

use common::*;
use egui::{CursorIcon, Event, Key, Modifiers, OutputCommand, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::App;
use folio::engine::PageSize;
use std::time::{Duration, Instant};

/// Two pages: a paragraph that wraps, a second paragraph, and a line on page 2.
const PAGE_1: &[(f32, f32, f32, &str)] = &[
    (72.0, 60.0, 12.0, "Folio selects text the way"),
    (72.0, 76.0, 12.0, "you expect it to."),
    (72.0, 110.0, 12.0, "A second paragraph here."),
];
const PAGE_2: &[(f32, f32, f32, &str)] = &[(72.0, 60.0, 12.0, "Across the page break.")];

/// Opens the two pages; both are in view.
fn load(test: &str) -> Harness<'static, App> {
    let size = PageSize {
        width: 612.0,
        height: 260.0,
    };
    let mut harness = start(vec![make_text_pdf(test, size, &[PAGE_1, PAGE_2])]);
    wait_for(&mut harness, "Viewer page 1");
    wait_for(&mut harness, "Viewer page 2");
    harness
}

fn open(test: &str) -> Harness<'static, App> {
    let mut harness = load(test);
    // The text is ready when the pointer shows a text cursor over it.
    harness.hover_at(at(&harness, 1, 80.0, 56.0));
    wait_until(&mut harness, "the text of page 1", |h| {
        h.output().platform_output.cursor_icon == CursorIcon::Text
    });
    harness
}

/// The screen position of a point on page `page`, in points from its top-left corner.
fn at(harness: &Harness<'_, App>, page: usize, x: f32, y: f32) -> Pos2 {
    let rect = harness.get_by_label(&format!("Viewer page {page}")).rect();
    rect.min + vec2(x, y) * (rect.width() / 612.0)
}

fn button(harness: &mut Harness<'_, App>, pos: Pos2, button: PointerButton, pressed: bool) {
    harness.event(Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    });
    harness.step();
}

/// Clicks `times` times in quick succession at `pos`.
fn click(harness: &mut Harness<'_, App>, pos: Pos2, times: usize) {
    harness.hover_at(pos);
    harness.step();
    for _ in 0..times {
        button(harness, pos, PointerButton::Primary, true);
        button(harness, pos, PointerButton::Primary, false);
    }
    harness.run_steps(2);
}

/// Presses Ctrl+C, as the window reports it, and returns what was copied.
fn copy(harness: &mut Harness<'_, App>) -> Option<String> {
    harness.event(Event::Copy);
    copied(harness)
}

fn copied(harness: &mut Harness<'_, App>) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        harness.step();
        let text = harness.output().platform_output.commands.iter().find_map(|c| match c {
            OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        });
        if text.is_some() {
            return text;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

#[test]
fn closing_a_tab_while_its_copy_waits_for_text_stops_waiting() {
    let size = PageSize {
        width: 612.0,
        height: 260.0,
    };
    // Pages below the view have no text read yet, so the copy has to wait for them.
    let mut harness = start(vec![make_text_pdf("text-close", size, &[PAGE_1; 8])]);
    wait_for(&mut harness, "Viewer page 1");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    harness.event(Event::Copy);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::W);
    harness.step();
    assert!(harness.query_by_label("Viewer page 1").is_none(), "the tab closed");
    wait_until(&mut harness, "the copy to stop waiting", |h| !h.state().is_busy());
}

#[test]
fn dragging_selects_text_across_pages() {
    let mut harness = open("text-drag");
    // From just before "Folio" to just after "Across" on page 2.
    let (from, to) = (at(&harness, 1, 70.0, 56.0), at(&harness, 2, 109.5, 56.0));
    drag(&mut harness, from, to);
    assert_eq!(
        copy(&mut harness).as_deref(),
        Some("Folio selects text the way you expect it to.\nA second paragraph here.\nAcross")
    );
}

#[test]
fn double_click_selects_a_word_and_triple_click_a_paragraph() {
    let mut harness = open("text-clicks");
    let selects = at(&harness, 1, 110.0, 56.0);
    click(&mut harness, selects, 2);
    assert_eq!(copy(&mut harness).as_deref(), Some("selects"));

    harness.run_steps(30); // Long enough that the next clicks start a new count.
    click(&mut harness, selects, 3);
    assert_eq!(
        copy(&mut harness).as_deref(),
        Some("Folio selects text the way you expect it to.")
    );

    harness.key_press(Key::Escape);
    assert_eq!(copy(&mut harness), None, "Escape cleared the selection");
}

#[test]
fn select_all_and_copy_with_original_line_breaks() {
    let mut harness = open("text-all");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    let page = at(&harness, 1, 300.0, 200.0);
    harness.hover_at(page);
    button(&mut harness, page, PointerButton::Secondary, true);
    button(&mut harness, page, PointerButton::Secondary, false);
    wait_for(&mut harness, "Copy with original line breaks");
    harness.get_by_label("Copy with original line breaks").click();
    assert_eq!(
        copied(&mut harness).as_deref(),
        Some("Folio selects text the way\nyou expect it to.\nA second paragraph here.\nAcross the page break.")
    );
}

#[test]
fn escape_closes_the_menu_before_it_clears_the_selection() {
    let mut harness = open("text-escape");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    let page = at(&harness, 1, 300.0, 200.0);
    button(&mut harness, page, PointerButton::Secondary, true);
    button(&mut harness, page, PointerButton::Secondary, false);
    wait_for(&mut harness, "Copy with original line breaks");
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert!(
        harness.query_by_label("Copy with original line breaks").is_none(),
        "the menu closed"
    );
    assert!(copy(&mut harness).is_some(), "the selection is kept");
    harness.key_press(Key::Escape);
    assert_eq!(copy(&mut harness), None, "the next Escape clears it");
}

/// The tests above see what Folio copies, but not the Windows clipboard. Without egui-winit's
/// `clipboard` feature, copied text stays inside Folio and other apps cannot paste it. A test
/// against the real clipboard would replace what the developer has copied, so this checks the
/// feature in the build of the app itself (normal dependencies only, not test ones).
#[test]
fn copied_text_goes_to_the_windows_clipboard() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = std::process::Command::new(cargo)
        .args(["tree", "--offline", "-e", "normal,features", "-i", "egui-winit"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo tree runs");
    let tree = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(
        tree.contains("egui-winit feature \"clipboard\""),
        "the app must be built with eframe's `clipboard` feature:\n{tree}"
    );
}
