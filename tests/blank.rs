//! End-to-end tests for inserting a blank page next to a page.

mod common;

use common::*;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::App;

/// Selects the page with `label`, so shortcuts and buttons act on it.
fn select(harness: &mut Harness<'_, App>, label: &str) {
    harness.get_by_label(label).click();
    harness.run_steps(2);
    let toggled = harness.get_by_label(label).accesskit_node().toggled();
    assert_eq!(toggled, Some(egui::accesskit::Toggled::True), "{label} is selected");
}

fn save(harness: &mut Harness<'_, App>, name: &str) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    wait_for(harness, name);
}

#[test]
fn a_blank_page_gets_the_size_of_its_neighbour_and_undo_removes_it() {
    // The heights differ from the widths and from Letter, so a wrong size shows in both.
    let n = make_sized_pdf("blank", "n.pdf", &[(100.0, 150.0), (120.0, 300.0)]);
    let mut harness = start(vec![n.clone()]);
    wait_for(&mut harness, "n.pdf");

    // Ctrl+B adds a page after the selected page, with that page's width and height.
    select(&mut harness, "Page 2");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::B);
    wait_for(&mut harness, "Page 3");
    save(&mut harness, "n.pdf");
    assert_eq!(sizes_on_disk(&n), vec![(100.0, 150.0), (120.0, 300.0), (120.0, 300.0)]);

    // Undo takes the page out again.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    wait_until(&mut harness, "the blank page to go", |h| {
        h.query_by_label("Page 3").is_none()
    });

    // The toolbar menu adds one before the selected page.
    select(&mut harness, "Page 1");
    harness.get_by_label_contains("Insert a blank page (").click();
    harness.run_steps(2);
    harness.get_by_label_contains("Insert blank page before").click();
    wait_for(&mut harness, "Page 3");
    save(&mut harness, "n.pdf");
    assert_eq!(sizes_on_disk(&n), vec![(100.0, 150.0), (100.0, 150.0), (120.0, 300.0)]);
}

#[test]
fn a_blank_page_next_to_a_turned_page_has_the_turned_size() {
    let r = make_sized_pdf("blank-turned", "r.pdf", &[(100.0, 150.0), (120.0, 300.0)]);
    let mut harness = start(vec![r.clone()]);
    wait_for(&mut harness, "r.pdf");

    select(&mut harness, "Page 1");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    wait_for(&mut harness, "r.pdf (unsaved changes)");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::B);
    wait_for(&mut harness, "Page 3");
    save(&mut harness, "r.pdf");
    assert_eq!(sizes_on_disk(&r), vec![(150.0, 100.0), (150.0, 100.0), (120.0, 300.0)]);
}

#[test]
fn no_blank_page_is_added_when_its_neighbour_is_gone_by_the_time_it_is_ready() {
    let d = make_sized_pdf("blank-gone", "d.pdf", &[(100.0, 150.0), (120.0, 300.0), (130.0, 350.0)]);
    let mut harness = start(vec![d]);
    wait_for(&mut harness, "d.pdf");
    select(&mut harness, "Page 2");

    // In one frame the blank page is asked for and the page it goes next to is deleted, so the
    // worker's reply finds the page gone. The harness runs a frame for each queued event, so
    // both key presses go straight into one frame's input instead.
    let key = |key, modifiers| egui::Event::Key {
        key,
        pressed: true,
        modifiers,
        repeat: false,
        physical_key: None,
    };
    let input = harness.input_mut();
    input.events.push(key(Key::B, Modifiers::COMMAND));
    input.events.push(key(Key::Delete, Modifiers::NONE));
    harness.step();
    wait_for(
        &mut harness,
        "The page for the blank page changed meanwhile. No blank page was added.",
    );
    assert!(harness.query_by_label("Page 3").is_none(), "only two pages are left");
    assert!(harness.query_by_label("Page 2").is_some());
}
