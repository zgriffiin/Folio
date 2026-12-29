//! End-to-end tests of marking up pages: highlights, notes and drawings, as a user makes them.

mod common;

use common::*;
use egui::{Id, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::{Action, App};
use folio::doc::PageRef;
use folio::engine::{Library, Markup, MarkupKind, PageSize};
use std::path::{Path, PathBuf};

const LETTER: PageSize = PageSize {
    width: 612.0,
    height: 792.0,
};

/// Opens a PDF of two pages, each with one line of text, 100 points down, and shows the bar.
fn open(test: &str) -> (Harness<'static, App>, PathBuf) {
    let line: &[(f32, f32, f32, &str)] = &[(72.0, 100.0, 24.0, "Replace both chains")];
    let path = make_text_pdf(test, LETTER, &[line, line]);
    let mut harness = start(vec![path.clone()]);
    wait_for(&mut harness, "Viewer page 1");
    // The text of the page is read after the page is drawn.
    harness.run_steps(20);
    harness.get_by_label("Mark up").click();
    wait_for(&mut harness, "Close Mark up");
    (harness, path)
}

fn markups_in(path: &Path, index: u32) -> Vec<Markup> {
    let mut lib = Library::new().unwrap();
    let id = lib.open(path).unwrap().id;
    lib.markups(id, index).unwrap()
}

fn save(harness: &mut Harness<'_, App>) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    wait_until(harness, "the save", |h| h.query_by_label_contains("Saved ").is_some());
}

fn undo(harness: &mut Harness<'_, App>) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run_steps(2);
}

fn count(harness: &Harness<'_, App>, start: &str) -> usize {
    let found = harness.query_all_by(|n| n.label().is_some_and(|l| l.starts_with(start)));
    found.count()
}

/// Waits until `n` markups whose label starts with `start` are on the pages in view.
fn wait_count(harness: &mut Harness<'_, App>, start: &str, n: usize) {
    wait_until(harness, &format!("{n} of {start}"), |h| {
        !h.state().is_busy() && count(h, start) == n
    });
}

/// Drags over the text of page `page`.
fn drag_over_text(harness: &mut Harness<'_, App>, page: usize) {
    let (from, to) = (at(harness, page, 70.0, 92.0), at(harness, page, 330.0, 92.0));
    drag(harness, from, to);
}

fn click_at(harness: &mut Harness<'_, App>, pos: Pos2) {
    button(harness, pos, PointerButton::Primary, true);
    button(harness, pos, PointerButton::Primary, false);
    harness.run_steps(2);
}

#[test]
fn dragging_over_text_highlights_it_and_undo_takes_it_back() {
    let (mut harness, path) = open("markup-highlight");
    harness.get_by_label("Highlight").click();
    wait_for(&mut harness, "Drag over the text to highlight.");
    drag_over_text(&mut harness, 1);
    wait_count(&mut harness, "Highlight on page 1", 1);
    wait_for(&mut harness, "text.pdf (unsaved changes)");
    let tab = harness.state().tab().unwrap();
    assert!(tab.text_selection.is_none(), "the highlight replaces the selection");

    undo(&mut harness);
    wait_count(&mut harness, "Highlight on page 1", 0);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    wait_count(&mut harness, "Highlight on page 1", 1);
    save(&mut harness);
    let saved = markups_in(&path, 0);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].kind, MarkupKind::Highlight);
    let text = saved[0].rect;
    assert!(
        text.left() < 80.0 && text.width() > 150.0,
        "it covers the words: {text:?}"
    );
    assert!(
        text.top() < 90.0 && text.bottom() > 98.0,
        "it covers the line: {text:?}"
    );
}

/// Text selected before the tool is chosen is highlighted at once, on every page it is on, also
/// where a page is turned, and one undo takes all of it back.
#[test]
fn selected_text_on_two_pages_is_highlighted_in_one_step() {
    let (mut harness, path) = open("markup-pages");
    harness.get_by_label("Page 2").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    wait_for(&mut harness, "text.pdf (unsaved changes)");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    harness.get_by_label("Highlight").click();
    save(&mut harness);
    for index in 0..2 {
        let saved = markups_in(&path, index);
        assert_eq!(saved.len(), 1, "page {}", index + 1);
        let size = saved[0].rect.size();
        let long = if index == 0 { size.x / size.y } else { size.y / size.x };
        assert!(long > 4.0, "page {}: along the text: {size:?}", index + 1);
    }
    undo(&mut harness);
    undo(&mut harness);
    let tab = harness.state().tab().unwrap();
    assert!(!tab.doc.can_undo(), "one step for the turn and one for the highlights");
}

/// An undo right after a highlight takes back that highlight, not the change before it, though
/// the highlight is still being put in.
#[test]
fn undo_right_after_a_highlight_takes_back_the_highlight() {
    let (mut harness, _) = open("markup-quick-undo");
    harness.get_by_label("Highlight").click();
    harness.run_steps(2);
    drag_over_text(&mut harness, 1);
    wait_count(&mut harness, "Highlight on page 1", 1);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    harness.state_mut().push_action(Action::HighlightText);
    harness.state_mut().push_action(Action::Undo);
    harness.run_steps(1);
    wait_count(&mut harness, "Highlight on page 1", 1);
    assert!(
        harness
            .state()
            .tab()
            .is_some_and(|t| t.doc.can_undo() && t.doc.can_redo())
    );
    assert_eq!(count(&harness, "Dismiss message"), 0, "nothing went wrong");
}

/// A note is typed where it was put, can be read, changed and deleted, and is not added without
/// text or after Escape.
#[test]
fn a_note_can_be_added_changed_and_deleted() {
    let (mut harness, path) = open("markup-note");
    let place = |harness: &mut Harness<'static, App>, y: f32| {
        harness.get_by_label("Note").click();
        wait_for(harness, "Click where the note goes.");
        let pos = at(harness, 1, 400.0, y);
        click_at(harness, pos);
        wait_for(harness, "New note");
    };
    // Escape, and a click elsewhere without any text.
    place(&mut harness, 300.0);
    harness.get_by_label("Note text").type_text("Dropped");
    harness.run_steps(2);
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    place(&mut harness, 300.0);
    let elsewhere = at(&harness, 1, 100.0, 300.0);
    click_at(&mut harness, elsewhere);
    assert!(!harness.state().is_busy());
    assert!(harness.query_by_label("New note").is_none());

    place(&mut harness, 200.0);
    harness.get_by_label("Note text").type_text("Ask the harbour master");
    harness.run_steps(2);
    harness.get_by_label("Add note").click();
    wait_count(&mut harness, "Note on page 1: Ask the harbour master", 1);
    save(&mut harness);
    let saved = markups_in(&path, 0);
    assert_eq!(saved.len(), 1, "only the note with text");
    assert_eq!(
        (saved[0].kind, saved[0].text.as_str()),
        (MarkupKind::Note, "Ask the harbour master")
    );
    let middle = saved[0].rect.center();
    assert!(
        (middle - egui::pos2(400.0, 200.0)).length() < 2.0,
        "where it was put: {middle:?}"
    );

    // Reading and changing it. A click elsewhere keeps the text.
    harness.get_by_label_contains("Note on page 1").click();
    wait_for(&mut harness, "Delete note");
    harness.get_by_label("Note text").type_text(" today");
    harness.run_steps(2);
    click_at(&mut harness, elsewhere);
    wait_until(&mut harness, "the new text", |h| {
        h.query_by_label_contains("today").is_some() && !h.state().is_busy()
    });
    harness.get_by_label_contains("Note on page 1").click();
    wait_for(&mut harness, "Delete note");
    harness.get_by_label("Delete note").click();
    wait_count(&mut harness, "Note on page 1", 0);
    save_again(&mut harness, &path, 0);
}

/// Saves over a file saved before, and waits until it has `n` markups on page 1.
fn save_again(harness: &mut Harness<'_, App>, path: &Path, n: usize) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    wait_until(harness, "the file to change", |h| {
        !h.state().is_busy() && markups_in(path, 0).len() == n
    });
}

/// Lines drawn one after another are one drawing. Undo takes back the last line while the
/// drawing is being made, and a save puts the drawing in the file without another click.
#[test]
fn lines_drawn_on_a_page_are_one_drawing_and_a_save_keeps_it() {
    let (mut harness, path) = open("markup-draw");
    harness.get_by_label("Draw").click();
    harness.run_steps(2);
    for y in [300.0, 340.0, 380.0] {
        let (from, to) = (at(&harness, 1, 100.0, y), at(&harness, 1, 250.0, y));
        drag(&mut harness, from, to);
    }
    undo(&mut harness);
    assert!(
        harness.state().tab().is_some_and(|t| !t.doc.can_undo()),
        "not in the PDF yet"
    );
    save(&mut harness);
    let saved = markups_in(&path, 0);
    assert_eq!(saved.len(), 1, "one drawing");
    assert_eq!((saved[0].kind, saved[0].parts.len()), (MarkupKind::Ink, 2));
    let line = &saved[0].parts[1];
    assert!(line.len() >= 2, "{line:?}");
    assert!(
        (line[0] - egui::pos2(100.0, 340.0)).length() < 2.0,
        "where it was drawn: {line:?}"
    );
    assert!(
        (line.last().unwrap().x - 250.0).abs() < 2.0,
        "to where the pen went: {line:?}"
    );
}

/// The user reads the marked text while writing about it, also in a narrow window.
#[test]
fn the_comment_box_leaves_the_marked_text_in_view() {
    let (mut harness, _) = open("markup-beside");
    harness.set_size(vec2(760.0, 800.0));
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Num0);
    harness.run_steps(5);
    harness.get_by_label("Highlight").click();
    harness.run_steps(2);
    drag_over_text(&mut harness, 1);
    wait_count(&mut harness, "Highlight on page 1", 1);
    harness.get_by_label("Highlight").click();
    harness.run_steps(2);
    harness.get_by_label("Highlight on page 1").click();
    harness.run_steps(5);
    let marked = harness.get_by_label("Highlight on page 1").rect();
    harness.get_by_label("Comment");
    let id = Id::unique("comment-box");
    let area = harness.ctx.memory(|m| m.area_rect(id)).expect("the comment box");
    assert!(!area.intersects(marked), "{area:?} covers {marked:?}");
}

/// Closing the tab right after drawing asks to save: the drawing is a change.
#[test]
fn closing_a_tab_with_a_new_drawing_asks_to_save() {
    let (mut harness, _) = open("markup-close");
    harness.get_by_label("Draw").click();
    harness.run_steps(2);
    let (from, to) = (at(&harness, 1, 100.0, 300.0), at(&harness, 1, 250.0, 320.0));
    drag(&mut harness, from, to);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::W);
    wait_for(&mut harness, "Save changes to text.pdf?");
}

/// Escape puts the tool away, with what was drawn kept. The pointer then selects text again, and
/// a click inside a drawn circle, but not on its line, does not open the drawing.
#[test]
fn escape_puts_the_tool_away_and_keeps_the_drawing() {
    let (mut harness, _) = open("markup-escape");
    harness.get_by_label("Draw").click();
    harness.run_steps(2);
    let corners = [
        (100.0, 300.0),
        (300.0, 300.0),
        (300.0, 400.0),
        (100.0, 400.0),
        (100.0, 300.0),
    ];
    let points: Vec<Pos2> = corners.iter().map(|&(x, y)| at(&harness, 1, x, y)).collect();
    button(&mut harness, points[0], PointerButton::Primary, true);
    for &point in &points[1..] {
        harness.event(egui::Event::PointerMoved(point));
        harness.step();
    }
    button(&mut harness, points[4], PointerButton::Primary, false);
    harness.key_press(Key::Escape);
    wait_count(&mut harness, "Drawing on page 1", 1);
    wait_until(&mut harness, "no tool", |h| {
        h.query_by_label_contains("Click a highlight, note or drawing")
            .is_some()
    });

    let inside = points[0] + (points[2] - points[0]) / 2.0;
    harness.hover_at(inside);
    harness.run_steps(2);
    click_at(&mut harness, inside);
    assert!(
        harness.query_by_label("Delete drawing").is_none(),
        "the click was not on the line"
    );
    let on_line = points[0] + vec2(40.0, 0.0);
    harness.hover_at(on_line);
    harness.run_steps(2);
    click_at(&mut harness, on_line);
    wait_for(&mut harness, "Delete drawing");
    // Delete is for the box, not for the selected pages.
    let pages = |h: &Harness<'_, App>| -> Vec<PageRef> { h.state().tab().unwrap().doc.pages().to_vec() };
    assert_eq!(pages(&harness).len(), 2);
    harness.get_by_label("Comment").type_text("Loose");
    harness.run_steps(2);
    harness.get_by_label("Done").click();
    wait_count(&mut harness, "Drawing on page 1: Loose", 1);
}

/// Only one of the two bars shows, so the pages keep their room.
#[test]
fn mark_up_and_fill_and_sign_take_turns() {
    let (mut harness, _) = open("markup-bars");
    harness.get_by_label("Fill & Sign").click();
    wait_for(&mut harness, "Close Fill & Sign");
    assert!(harness.query_by_label("Close Mark up").is_none());
    harness.get_by_label("Mark up").click();
    wait_for(&mut harness, "Close Mark up");
    assert!(harness.query_by_label("Close Fill & Sign").is_none());
}

/// A click on text selects none of it. Highlight then asks for a selection, and does not say that the
/// page has no text.
#[test]
fn highlighting_after_a_click_asks_for_a_selection() {
    let (mut harness, _) = open("markup-click");
    let place = at(&harness, 1, 100.0, 110.0);
    harness.hover_at(place);
    harness.run_steps(2);
    click_at(&mut harness, place);
    wait_until(&mut harness, "the click", |h| {
        h.state().tab().unwrap().text_selection.is_some()
    });
    harness.state_mut().push_action(Action::HighlightText);
    wait_for(&mut harness, "The highlight was not made. Select the text again.");
}

/// A page without text says why nothing was highlighted.
#[test]
fn highlighting_a_page_without_text_says_what_to_do() {
    let mut harness = start(make_pdfs("markup-scan", &[("s.pdf", &[612.0])]));
    wait_for(&mut harness, "Viewer page 1");
    harness.run_steps(20);
    harness.get_by_label("Mark up").click();
    wait_for(&mut harness, "Highlight");
    harness.get_by_label("Highlight").click();
    harness.run_steps(2);
    drag_over_text(&mut harness, 1);
    wait_for(
        &mut harness,
        "There is no text to highlight here. Draw on the page instead.",
    );
}
