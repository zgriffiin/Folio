//! End-to-end tests of copies of pages that wait for what was just drawn on them, and of what waits
//! for those copies.

mod common;

use common::form::{slow_form, summary, write_form};
use common::marking::*;
use common::*;
use egui::{Event, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::{Action, App};
use folio::doc::Edit;
use folio::engine::Library;
use std::path::{Path, PathBuf};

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

/// Drags the page of a slow PDF, just drawn on, into a form, which is shown then. The page comes
/// once the drawing is in it, at position `at`, and after a copy to a new document when `copy_first`.
fn drag_into_form(test: &str, at: usize, copy_first: bool) -> (Harness<'static, App>, PathBuf) {
    let form = write_form(test);
    let mut harness = start(vec![form.clone(), slow_form(test, false)]);
    settle(&mut harness);
    let names = |h: &Harness<'_, App>| h.state().tab().unwrap().name.clone();
    act(&mut harness, [Action::Activate(0)]);
    let to_form = usize::from(names(&harness) != "form.pdf");
    // Read the fields once, so that the editor opens at once later.
    act(&mut harness, [Action::Activate(to_form)]);
    act(&mut harness, [Action::NextField(true)]);
    wait_until(&mut harness, "the editor", |h| h.state().form_open());
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    let to = harness.state().tab().unwrap().id;
    act(&mut harness, [Action::Activate(1 - to_form)]);
    settle(&mut harness);
    let from = harness.state().tab().unwrap().id;
    act(&mut harness, [Action::ToggleMarkup]);
    if copy_first {
        harness.get_by_label("Page 1").click();
        harness.run_steps(2);
    }
    draw(&mut harness, 300.0);
    if copy_first {
        act(&mut harness, [Action::CopyToNewTab]);
    }
    let pages = vec![0];
    act(&mut harness, [Action::Drop { from, pages, to, at }]);
    assert!(harness.state().is_busy(), "the drawing is still being put in");
    (harness, form)
}

/// What the user types in a form while pages are still to come into it is kept.
#[test]
fn pages_that_come_later_leave_what_is_typed() {
    for (name, copy_first) in [("wait-typing", false), ("wait-typing-copy", true)] {
        let (mut harness, form) = drag_into_form(name, 0, copy_first);
        act(&mut harness, [Action::NextField(true)]);
        harness.run_steps(2);
        harness.event(Event::Text("Ann".into()));
        harness.run_steps(1);
        assert!(harness.state().form_open() && harness.state().is_busy(), "typed before");
        settle(&mut harness);
        if copy_first {
            assert_eq!(harness.state().tab().unwrap().name.split(' ').next(), Some("Untitled"));
            show(&mut harness, "form.pdf");
        }
        act(&mut harness, [Action::Save]);
        wait_for(&mut harness, "Saved form.pdf.");
        let mut lib = Library::new().unwrap();
        let saved = lib.open(&form).unwrap();
        assert_eq!(saved.sizes.len(), 3, "the page came");
        assert_eq!(summary(&lib, saved.id, 1)[0].2, "Ann", "{name}");
    }
}

/// Pages still to come into a document are a change to it: a save waits for them, and a close asks.
#[test]
fn a_document_waits_for_the_pages_dragged_into_it() {
    let (mut harness, form) = drag_into_form("wait-incoming", 0, false);
    ctrl(&mut harness, Key::S);
    settle(&mut harness);
    assert_eq!(pages_in(&form), 3, "the save has the page");

    let (mut harness, _) = drag_into_form("wait-incoming-close", 0, false);
    ctrl(&mut harness, Key::W);
    wait_for(&mut harness, "Save changes to form.pdf?");
}

/// The save also has every page when the document they come from is closed, and when the place they
/// go to is no longer there.
#[test]
fn every_page_dragged_comes_before_the_save() {
    let (mut harness, form) = drag_into_form("wait-both", 0, false);
    let to = harness.state().tab().unwrap().id;
    show(&mut harness, "broken.pdf");
    let from = harness.state().tab().unwrap().id;
    let pages = vec![1];
    act(&mut harness, [Action::Drop { from, pages, to, at: 0 }]);
    ctrl(&mut harness, Key::S);
    act(&mut harness, [Action::CloseTab(from)]);
    assert!(harness.state().is_busy(), "the drawing is still being put in");
    wait_for(&mut harness, "Don't save");
    harness.get_by_label("Don't save").click();
    settle(&mut harness);
    assert_eq!(pages_in(&form), 4, "both pages");

    let (mut harness, form) = drag_into_form("wait-place", 2, false);
    act(&mut harness, [Action::Edit(Edit::Delete { pages: vec![0] })]);
    ctrl(&mut harness, Key::S);
    settle(&mut harness);
    assert_eq!(pages_in(&form), 2, "one page deleted, one added");
}

/// A page that waits for an undo in the document it is dragged into comes there also when its own
/// document is closed meanwhile.
#[test]
fn a_page_of_a_closed_document_comes_after_an_undo() {
    let mut harness = start(vec![write_form("wait-closed"), slow_form("wait-closed", false)]);
    settle(&mut harness);
    show(&mut harness, "form.pdf");
    let from = harness.state().tab().unwrap().id;
    show(&mut harness, "broken.pdf");
    let to = harness.state().tab().unwrap().id;
    act(&mut harness, [Action::ToggleMarkup]);
    draw(&mut harness, 300.0);
    act(&mut harness, [Action::ChooseMarkupTool(None), Action::Undo]);
    let pages = vec![0];
    let dragged = Action::Drop { from, pages, to, at: 0 };
    act(&mut harness, [dragged, Action::CloseTab(from), Action::Save]);
    assert!(harness.state().is_busy(), "the drawing is still being put in");
    wait_for(&mut harness, "Saved broken.pdf.");
    assert_eq!(harness.state().tab().unwrap().doc.pages().len(), 6001);
}

/// Shows the tab named `name`.
fn show(harness: &mut Harness<'_, App>, name: &str) {
    let tab = (0..3).find(|&tab| {
        act(harness, [Action::Activate(tab)]);
        harness.state().tab().unwrap().name == name
    });
    assert!(tab.is_some(), "{name} is open");
}

fn pages_in(path: &Path) -> usize {
    Library::new().unwrap().open(path).unwrap().sizes.len()
}

/// Pages copied after an undo do not have what it takes back, and pages copied before it do.
#[test]
fn a_copy_and_an_undo_keep_their_order() {
    let highlight = [
        Action::Undo,
        Action::SelectAllText,
        Action::HighlightText,
        Action::CopyToNewTab,
    ];
    for (name, asked, drawings) in [
        ("wait-undo-copy", vec![Action::Undo, Action::CopyToNewTab], 0),
        ("wait-copy-undo", vec![Action::CopyToNewTab, Action::Undo], 1),
        ("wait-undo-highlight-copy", Vec::from(highlight), 0),
    ] {
        let mut harness = start(vec![slow_form(name, false)]);
        settle(&mut harness);
        act(&mut harness, [Action::ToggleMarkup]);
        harness.get_by_label("Page 1").click();
        harness.run_steps(2);
        let from = harness.state().tab().unwrap().id;
        draw(&mut harness, 300.0);
        act(&mut harness, [Action::ChooseMarkupTool(None)]);
        act(&mut harness, asked);
        assert!(harness.state().is_busy(), "the drawing is still being put in");
        settle(&mut harness);
        assert_ne!(harness.state().tab().unwrap().id, from, "the copy is shown");
        wait_count(&mut harness, "Drawing on page 1", drawings);
        act(&mut harness, [Action::Activate(0)]);
        wait_count(&mut harness, "Drawing on page 1", 0);
    }
}
