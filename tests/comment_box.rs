//! End-to-end tests of the comment box next to the rest of the window: other windows, a narrow
//! window, the text menu, and the keyboard.

mod common;

use common::*;
use egui::{Key, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::{Action, App, MarkupTool};
use folio::engine::PageSize;

/// Opens a page with a line of text that is highlighted.
fn highlighted(test: &str) -> Harness<'static, App> {
    let size = PageSize {
        width: 612.0,
        height: 792.0,
    };
    let line: &[(f32, f32, f32, &str)] = &[(72.0, 100.0, 24.0, "Replace both chains")];
    let mut harness = start(vec![make_text_pdf(test, size, &[line])]);
    wait_for(&mut harness, "Viewer page 1");
    for action in [Action::ToggleMarkup, Action::SelectAllText, Action::HighlightText] {
        harness.state_mut().push_action(action);
    }
    wait_until(&mut harness, "the highlight", |h| {
        !h.state().is_busy() && h.query_by_label("Highlight on page 1").is_some()
    });
    harness
}

fn note_text(harness: &Harness<'_, App>) -> Option<String> {
    harness.query_by_label("Note text")?.value()
}

/// Types a note on the page, without adding it.
fn type_note(harness: &mut Harness<'_, App>, text: &str) {
    let tool = Action::ChooseMarkupTool(Some(MarkupTool::Note));
    harness.state_mut().push_action(tool);
    harness.run_steps(2);
    let place = at(harness, 1, 300.0, 400.0);
    harness.hover_at(place);
    harness.step();
    button(harness, place, PointerButton::Primary, true);
    button(harness, place, PointerButton::Primary, false);
    wait_for(harness, "Note text");
    harness.event(egui::Event::Text(text.into()));
    harness.run_steps(2);
}

/// Escape in Settings or in "Go to page" is not for the note under it.
#[test]
fn escape_in_another_window_keeps_the_note() {
    for (name, other) in [("Settings", Action::OpenSettings), ("Go to page", Action::OpenGoTo)] {
        let mut harness = highlighted("box-escape");
        type_note(&mut harness, "Order spares");
        harness.state_mut().push_action(other);
        harness.run_steps(3);
        harness.key_press(Key::Escape);
        harness.run_steps(1);
        assert_eq!(note_text(&harness).as_deref(), Some("Order spares"), "{name}");
    }
}

/// With the toolbar and the tabs at the sides of the narrowest window, the pages are narrower than
/// the box, and its buttons still work.
#[test]
fn the_box_works_in_the_narrowest_window() {
    let mut harness = highlighted("box-narrow");
    choose_setting(&mut harness, "Tabs on the right");
    choose_setting(&mut harness, "Toolbar on the left");
    harness.set_size(vec2(640.0, 700.0));
    harness.run_steps(5);
    type_note(&mut harness, "Order spares");
    let button_at = center(&harness, "Add note");
    button(&mut harness, button_at, PointerButton::Primary, true);
    button(&mut harness, button_at, PointerButton::Primary, false);
    wait_for(&mut harness, "Note on page 1: Order spares");
}

/// Right-clicking text that has a highlight opens the menu of the text, as elsewhere on the page.
#[test]
fn highlighted_text_has_the_text_menu() {
    let mut harness = highlighted("box-menu");
    let place = center(&harness, "Highlight on page 1");
    harness.hover_at(place);
    harness.step();
    button(&mut harness, place, PointerButton::Secondary, true);
    button(&mut harness, place, PointerButton::Secondary, false);
    wait_for(&mut harness, "Copy (Ctrl+C)");
}

/// Closing the box with the keyboard gives the keyboard back to the highlight it was opened from.
#[test]
fn the_keyboard_goes_back_to_the_markup() {
    let mut harness = highlighted("box-focus");
    for keys in [&[Key::Escape][..], &[Key::Tab, Key::Enter]] {
        harness.get_by_label("Highlight on page 1").focus();
        harness.run_steps(2);
        harness.key_press(Key::Enter);
        wait_for(&mut harness, "Comment");
        harness.run_steps(2);
        for &key in keys {
            harness.key_press(key);
            harness.run_steps(2);
        }
        assert!(harness.query_by_label("Comment").is_none(), "{keys:?} closes the box");
        assert!(harness.get_by_label("Highlight on page 1").is_focused(), "{keys:?}");
    }
}

/// Tab goes to the markups in view, so a highlight that was scrolled away is not one of them, also
/// while a part of its page still shows.
#[test]
fn a_markup_out_of_view_does_not_get_the_keyboard() {
    let mut harness = highlighted("box-scrolled");
    harness.set_size(vec2(900.0, 500.0));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, Key::Num0);
    harness.run_steps(5);
    let pointer = harness.get_by_label("Highlight on page 1").rect().center() + vec2(0.0, 80.0);
    harness.hover_at(pointer);
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -300.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    });
    wait_until(&mut harness, "the highlight to scroll away", |h| {
        h.query_by_label("Highlight on page 1").is_none()
    });
    harness.get_by_label("Viewer page 1");
}
