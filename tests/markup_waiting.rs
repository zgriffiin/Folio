//! End-to-end tests of marking up pages while something else goes on: a highlight whose text is
//! still being read, undo and redo while a line is drawn, and copies of pages just drawn on.

mod common;

use common::form::slow_form;
use common::*;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::{Action, App, MarkupTool};
use folio::engine::{Library, PageSize};
use std::path::{Path, PathBuf};

const LETTER: PageSize = PageSize {
    width: 612.0,
    height: 792.0,
};

/// Opens a PDF of `pages` pages with a line of text each.
fn open(test: &str, pages: usize) -> (Harness<'static, App>, PathBuf) {
    let line: &[(f32, f32, f32, &str)] = &[(72.0, 100.0, 24.0, "Replace both chains")];
    let path = make_text_pdf(test, LETTER, &vec![line; pages]);
    let mut harness = start(vec![path.clone()]);
    wait_for(&mut harness, "Viewer page 1");
    harness.run_steps(3);
    (harness, path)
}

fn ctrl(harness: &mut Harness<'_, App>, key: Key) {
    harness.key_press_modifiers(Modifiers::COMMAND, key);
    harness.run_steps(1);
}

fn act(harness: &mut Harness<'_, App>, actions: impl IntoIterator<Item = Action>) {
    for action in actions {
        harness.state_mut().push_action(action);
    }
    harness.run_steps(1);
}

fn count(harness: &Harness<'_, App>, start: &str) -> usize {
    let found = harness.query_all_by(|n| n.label().is_some_and(|l| l.starts_with(start)));
    found.count()
}

fn settle(harness: &mut Harness<'_, App>) {
    wait_until(harness, "the work to end", |h| !h.state().is_busy());
    harness.run_steps(3);
}

fn wait_count(harness: &mut Harness<'_, App>, start: &str, n: usize) {
    wait_until(harness, &format!("{n} of {start}"), |h| {
        !h.state().is_busy() && count(h, start) == n
    });
}

/// Draws a line on page 1 without waiting for anything.
fn draw(harness: &mut Harness<'_, App>, y: f32) {
    act(harness, [Action::ChooseMarkupTool(Some(MarkupTool::Draw))]);
    let (from, to) = (at(harness, 1, 100.0, y), at(harness, 1, 250.0, y));
    harness.event(Event::PointerMoved(from));
    button(harness, from, PointerButton::Primary, true);
    harness.event(Event::PointerMoved(to));
    button(harness, to, PointerButton::Primary, false);
}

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
    let mut harness = start(vec![form::write_form("wait-other-form"), slow]);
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

/// Pages copied to a new document, or into another tab, right after drawing on them have the
/// drawing.
#[test]
fn copied_pages_have_what_was_just_drawn_on_them() {
    for new_tab in [true, false] {
        let (mut harness, _) = open(if new_tab { "wait-copy" } else { "wait-drop" }, 1);
        act(&mut harness, [Action::ToggleMarkup]);
        let from = harness.state().tab().unwrap().id;
        harness.get_by_label("Page 1").click();
        harness.run_steps(2);
        if !new_tab {
            act(&mut harness, [Action::CopyToNewTab]);
        }
        let to = harness.state().tab().unwrap().id;
        act(&mut harness, [Action::Activate(0)]);
        draw(&mut harness, 300.0);
        if new_tab {
            ctrl(&mut harness, Key::N);
        } else {
            let pages = vec![0];
            act(&mut harness, [Action::Drop { from, pages, to, at: 0 }]);
        }
        settle(&mut harness);
        assert_eq!(
            harness.state().tab().map(|t| t.id == from),
            Some(false),
            "the copy is shown"
        );
        wait_count(&mut harness, "Drawing on page 1", 1);
    }
}
