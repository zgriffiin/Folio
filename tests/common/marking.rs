//! Marking up pages in end-to-end tests, without waiting for the markups.

use super::{at, button, make_text_pdf, start, wait_for, wait_until};
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::{Action, App, MarkupTool};
use folio::engine::PageSize;
use std::path::PathBuf;

pub const LETTER: PageSize = PageSize {
    width: 612.0,
    height: 792.0,
};

/// Opens a PDF of `pages` pages with a line of text each.
pub fn open(test: &str, pages: usize) -> (Harness<'static, App>, PathBuf) {
    let line: &[(f32, f32, f32, &str)] = &[(72.0, 100.0, 24.0, "Replace both chains")];
    let path = make_text_pdf(test, LETTER, &vec![line; pages]);
    let mut harness = start(vec![path.clone()]);
    wait_for(&mut harness, "Viewer page 1");
    harness.run_steps(3);
    (harness, path)
}

pub fn ctrl(harness: &mut Harness<'_, App>, key: Key) {
    harness.key_press_modifiers(Modifiers::COMMAND, key);
    harness.run_steps(1);
}

pub fn act(harness: &mut Harness<'_, App>, actions: impl IntoIterator<Item = Action>) {
    for action in actions {
        harness.state_mut().push_action(action);
    }
    harness.run_steps(1);
}

pub fn count(harness: &Harness<'_, App>, start: &str) -> usize {
    let found = harness.query_all_by(|n| n.label().is_some_and(|l| l.starts_with(start)));
    found.count()
}

pub fn settle(harness: &mut Harness<'_, App>) {
    wait_until(harness, "the work to end", |h| !h.state().is_busy());
    harness.run_steps(3);
}

pub fn wait_count(harness: &mut Harness<'_, App>, start: &str, n: usize) {
    wait_until(harness, &format!("{n} of {start}"), |h| {
        !h.state().is_busy() && count(h, start) == n
    });
}

/// Draws a line on page 1 without waiting for anything.
pub fn draw(harness: &mut Harness<'_, App>, y: f32) {
    act(harness, [Action::ChooseMarkupTool(Some(MarkupTool::Draw))]);
    let (from, to) = (at(harness, 1, 100.0, y), at(harness, 1, 250.0, y));
    harness.event(Event::PointerMoved(from));
    button(harness, from, PointerButton::Primary, true);
    harness.event(Event::PointerMoved(to));
    button(harness, to, PointerButton::Primary, false);
}
