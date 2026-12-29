//! End-to-end tests of marking up pages while something else goes on: a highlight whose text is
//! still being read, undo and redo while a line is drawn, a save and a print.

mod common;

use common::form::{slow_form, write_form};
use common::marking::*;
use common::*;
use egui::{Event, Key, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::{Action, App, MarkupTool};
use folio::doc::Edit;
use folio::engine::Library;
use std::path::Path;

fn highlights_in(path: &Path, pages: u32) -> usize {
    let mut lib = Library::new().unwrap();
    let id = lib.open(path).unwrap().id;
    (0..pages).map(|i| lib.markups(id, i).unwrap().len()).sum()
}

/// A highlight over many pages takes a moment. A save waits for it, also from another tab, and a
/// close asks first.
#[test]
fn a_highlight_that_waits_for_text_is_a_change_already() {
    for close in [false, true] {
        let (mut harness, path) = open(if close { "wait-close" } else { "wait-save" }, 300);
        let tab = harness.state().tab().unwrap().id;
        act(&mut harness, [Action::SelectAllText, Action::HighlightText]);
        assert!(harness.state().is_busy(), "the text is still being read");
        if close {
            act(&mut harness, [Action::CloseTab(tab)]);
            wait_for(&mut harness, "Save");
            assert!(harness.state().tab().is_some(), "the tab is still open");
            harness.get_by_label("Save").click();
            wait_until(&mut harness, "the tab to close", |h| h.state().tab().is_none());
        } else {
            act(&mut harness, [Action::Save, Action::OpenSettings]);
            settle(&mut harness);
            act(&mut harness, [Action::Activate(0)]);
            let tab = harness.state().tab().unwrap();
            assert!(!tab.doc.is_modified(), "the save has the highlight");
        }
        assert_eq!(highlights_in(&path, 300), 300, "close: {close}");
    }
}

/// Redo with a line just drawn keeps the line: a new change ends redo.
#[test]
fn redo_keeps_a_line_that_was_just_drawn() {
    let (mut harness, _) = open("wait-redo", 1);
    act(
        &mut harness,
        [Action::ToggleMarkup, Action::SelectAllText, Action::HighlightText],
    );
    wait_count(&mut harness, "Highlight on page 1", 1);
    ctrl(&mut harness, Key::Z);
    wait_count(&mut harness, "Highlight on page 1", 0);
    draw(&mut harness, 300.0);
    ctrl(&mut harness, Key::Y);
    wait_count(&mut harness, "Drawing on page 1", 1);
    assert_eq!(count(&harness, "Highlight on page 1"), 0);
}

/// Undo of a drawing that is still being put in a large PDF takes back that one, not the line
/// drawn meanwhile. Redo right after takes the undo back.
#[test]
fn an_undo_that_waits_leaves_the_next_line() {
    for redo in [false, true] {
        let path = slow_form(if redo { "wait-undo-redo" } else { "wait-undo" }, false);
        let mut harness = start(vec![path]);
        wait_for(&mut harness, "Viewer page 1");
        settle(&mut harness);
        act(&mut harness, [Action::ToggleMarkup]);
        draw(&mut harness, 300.0);
        act(&mut harness, [Action::ChooseMarkupTool(None), Action::Undo]);
        assert!(harness.state().is_busy(), "the first drawing is still being put in");
        if redo {
            act(&mut harness, [Action::Redo]);
        }
        draw(&mut harness, 400.0);
        settle(&mut harness);
        act(&mut harness, [Action::ChooseMarkupTool(None)]);
        wait_count(&mut harness, "Drawing on page 1", if redo { 2 } else { 1 });
        assert!(harness.query_by_label_contains("Could not").is_none());
    }
}

/// An undo that waits in one tab leaves what is typed in a field of another tab.
#[test]
fn an_undo_that_waits_leaves_another_tabs_editor() {
    let slow = slow_form("wait-other-tab", false);
    let mut harness = start(vec![write_form("wait-other-form"), slow]);
    settle(&mut harness);
    act(&mut harness, [Action::Activate(1)]);
    let form = usize::from(harness.state().tab().unwrap().name == "form.pdf");
    // Read the fields once, so the editor opens at once later.
    let editing = |h: &Harness<'_, App>| h.state().form_open();
    act(&mut harness, [Action::Activate(form)]);
    act(&mut harness, [Action::NextField(true)]);
    wait_until(&mut harness, "the editor", editing);
    harness.key_press(Key::Escape);
    harness.run_steps(2);

    act(&mut harness, [Action::Activate(1 - form)]);
    settle(&mut harness);
    act(&mut harness, [Action::ToggleMarkup]);
    draw(&mut harness, 300.0);
    act(&mut harness, [Action::ChooseMarkupTool(None), Action::Undo]);
    act(&mut harness, [Action::Activate(form)]);
    act(&mut harness, [Action::NextField(true)]);
    harness.run_steps(2);
    harness.event(Event::Text("Ann".into()));
    harness.run_steps(1);
    assert!(editing(&harness) && harness.state().is_busy(), "typed before the undo");
    settle(&mut harness);
    assert!(editing(&harness), "the editor is still open");
    harness.key_press(Key::Tab);
    settle(&mut harness);
    assert!(
        harness.state().tab().unwrap().doc.is_modified(),
        "the name is filled in"
    );
}

/// Two long files can both have a highlight that waits for text. Neither takes the other's place,
/// so the save of the first one ends and has its highlight.
#[test]
fn highlights_that_wait_in_two_tabs_are_both_made() {
    let line: &[(f32, f32, f32, &str)] = &[(72.0, 100.0, 24.0, "Replace both chains")];
    let paths = ["wait-two-a", "wait-two-b"].map(|name| make_text_pdf(name, LETTER, &[line; 200]));
    let mut harness = start(paths.to_vec());
    settle(&mut harness);
    for tab in [0, 1] {
        act(&mut harness, [Action::Activate(tab)]);
        act(&mut harness, [Action::SelectAllText, Action::HighlightText]);
        ctrl(&mut harness, Key::S);
    }
    settle(&mut harness);
    for path in &paths {
        assert_eq!(highlights_in(path, 200), 200, "{}", path.display());
    }
}

/// An undo takes back what was there when it was asked for, not a line drawn and finished since.
#[test]
fn an_undo_that_waits_leaves_a_drawing_finished_after_it() {
    let mut harness = start(vec![slow_form("wait-undo-order", false)]);
    settle(&mut harness);
    act(&mut harness, [Action::ToggleMarkup]);
    draw(&mut harness, 300.0);
    act(&mut harness, [Action::ChooseMarkupTool(None), Action::Undo]);
    draw(&mut harness, 400.0);
    act(&mut harness, [Action::ChooseMarkupTool(None)]);
    assert!(harness.state().is_busy(), "the first drawing is still being put in");
    wait_count(&mut harness, "Drawing on page 1", 1);
    let left = harness.get_by_label("Drawing on page 1").rect().center().y;
    assert!(
        (left - at(&harness, 1, 0.0, 400.0).y).abs() < 5.0,
        "the second one is left"
    );
}

/// A print right after a highlight waits for it.
#[test]
fn a_print_waits_for_a_highlight() {
    let (mut harness, _) = open("wait-print", 200);
    let fake = common::fake_print::fake(&mut harness, true);
    for _ in 0..200 {
        fake.permits.send(()).unwrap();
    }
    let before = harness.state().tab().unwrap().doc.pages().to_vec();
    act(&mut harness, [Action::SelectAllText, Action::HighlightText]);
    ctrl(&mut harness, Key::P);
    wait_for(&mut harness, "Sent text.pdf to the printer.");
    let after = harness.state().tab().unwrap().doc.pages().to_vec();
    assert_ne!(before, after, "highlighted");
    assert_eq!(fake.record.lock().unwrap().pages, after, "the highlighted pages print");
}

/// A page edit made while an undo waits would be what that undo takes back. It is not made, and the
/// user is told to try again.
#[test]
fn a_page_edit_waits_for_the_undo_before_it() {
    let mut harness = start(vec![slow_form("wait-undo-edit", false)]);
    settle(&mut harness);
    harness.get_by_label("Page 1").click();
    harness.run_steps(2);
    let turn = |page| {
        Action::Edit(Edit::Rotate {
            pages: vec![page],
            turns: 1,
        })
    };
    act(&mut harness, [turn(0), Action::ToggleMarkup]);
    draw(&mut harness, 300.0);
    act(
        &mut harness,
        [Action::ChooseMarkupTool(None), Action::Undo, Action::Undo],
    );
    act(&mut harness, [turn(1), Action::InsertBlank(true)]);
    assert!(harness.state().is_busy(), "the drawing is still being put in");
    wait_for(
        &mut harness,
        "The last undo is not finished yet. Try again in a moment.",
    );
    settle(&mut harness);
    act(&mut harness, [turn(1)]);
    assert_eq!(harness.state().tab().unwrap().doc.pages().len(), 6000, "no blank page");
    let turns: Vec<u8> = harness.state().tab().unwrap().doc.pages()[..2]
        .iter()
        .map(|p| p.turns)
        .collect();
    assert_eq!(turns, [0, 1], "both changes before are undone");
}

/// Undo can bring back a note, after which the other notes of the page have new places in its list.
/// So none can be opened, and get another one's text, until the undo is done.
#[test]
fn notes_wait_for_an_undo_that_brings_one_back() {
    let mut harness = start(vec![slow_form("wait-undo-notes", false)]);
    settle(&mut harness);
    act(&mut harness, [Action::ToggleMarkup]);
    let go_to = |harness: &mut Harness<'_, App>, page: usize| {
        harness.get_by_label(&format!("Page {page}")).click();
        wait_for(harness, &format!("Viewer page {page}"));
        harness.run_steps(3);
    };
    go_to(&mut harness, 2);
    for (y, text) in [(150.0, "First"), (300.0, "Second")] {
        act(&mut harness, [Action::ChooseMarkupTool(Some(MarkupTool::Note))]);
        let place = at(&harness, 2, 300.0, y);
        harness.hover_at(place);
        harness.step();
        button(&mut harness, place, PointerButton::Primary, true);
        button(&mut harness, place, PointerButton::Primary, false);
        wait_for(&mut harness, "Note text");
        harness.event(Event::Text(text.into()));
        harness.run_steps(2);
        harness.get_by_label("Add note").click();
        wait_count(&mut harness, &format!("Note on page 2: {text}"), 1);
    }
    harness.get_by_label("Note on page 2: First").click();
    wait_for(&mut harness, "Delete note");
    harness.get_by_label("Delete note").click();
    wait_count(&mut harness, "Note on page 2", 1);

    go_to(&mut harness, 1);
    draw(&mut harness, 300.0);
    let undo_both = [Action::ChooseMarkupTool(None), Action::Undo, Action::Undo];
    act(&mut harness, undo_both);
    go_to(&mut harness, 2);
    assert!(harness.state().is_busy(), "the drawing is still being put in");
    assert_eq!(count(&harness, "Note on page 2"), 0, "no note can be opened");
    wait_count(&mut harness, "Note on page 2", 2);
}
