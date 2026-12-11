//! End-to-end tests of filling in form fields in the page view (issue #14): typing into a text
//! field, check boxes, radio buttons, lists of choices, and moving between fields with Tab.

mod common;

use common::form::{has_ink, write_form};
use common::*;
use egui::accesskit::Toggled;
use egui::{Key, Modifiers, Rect, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::{Action, App};
use folio::doc::PageRef;
use folio::engine::Library;
use std::path::Path;

const UNSAVED: &str = "form.pdf (unsaved changes)";

/// Opens the test form and waits until the fields of its first page are shown.
fn open(test: &str) -> (Harness<'static, App>, std::path::PathBuf) {
    let path = write_form(test);
    let mut harness = start(vec![path.clone()]);
    wait_for(&mut harness, "Field name");
    (harness, path)
}

fn is_on(harness: &Harness<'_, App>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().toggled() == Some(Toggled::True)
}

fn value(harness: &Harness<'_, App>, label: &str) -> Option<String> {
    harness.get_by_label(label).value()
}

/// Clicks the text field `name`, and waits until its editor has the keyboard.
fn edit(harness: &mut Harness<'_, App>, name: &str) {
    harness.get_by_label(&format!("Field {name}")).click();
    let editor = format!("Editing field {name}");
    wait_until(harness, &editor, |h| {
        h.query_by_label(&editor).is_some_and(|n| n.is_focused())
    });
}

fn focused(harness: &Harness<'_, App>, label: &str) -> bool {
    harness.query_by_label(label).is_some_and(|n| n.is_focused())
}

/// The value of field `name` on page 1 of the file at `path`.
fn saved_value(path: &Path, name: &str) -> String {
    let mut lib = Library::new().unwrap();
    let id = lib.open(path).unwrap().id;
    let fields = lib.fields(id, 0).unwrap();
    fields.into_iter().find(|f| f.name == name).unwrap().value
}

#[test]
fn typing_into_a_text_field_fills_it_in_and_a_save_keeps_it() {
    let (mut harness, path) = open("forms-text");
    edit(&mut harness, "name");
    harness.get_by_label("Editing field name").type_text("Ann");
    harness.key_press(Key::Enter);
    wait_for(&mut harness, UNSAVED);
    wait_until(&mut harness, "the field to show its value", |h| {
        value(h, "Field name").as_deref() == Some("Ann")
    });
    assert!(
        harness.query_by_label("Editing field name").is_none(),
        "Enter closed the editor"
    );

    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    wait_until(&mut harness, "the save", |h| h.query_by_label(UNSAVED).is_none());
    assert_eq!(saved_value(&path, "name"), "Ann");
    let mut lib = Library::new().unwrap();
    let id = lib.open(&path).unwrap().id;
    let field = Rect::from_min_max(pos2(72.0, 68.0), pos2(300.0, 92.0));
    assert!(
        has_ink(&lib, PageRef::new(id, 0), field),
        "the saved page shows the text"
    );
}

#[test]
fn a_check_box_turns_on_with_a_click_off_with_undo_and_on_with_the_keyboard() {
    let (mut harness, _) = open("forms-check");
    assert!(!is_on(&harness, "Field agree"));
    harness.get_by_label("Field agree").click();
    wait_until(&mut harness, "the check box to turn on", |h| is_on(h, "Field agree"));
    wait_for(&mut harness, UNSAVED);

    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    wait_until(&mut harness, "the check box to turn off", |h| !is_on(h, "Field agree"));

    // Tab from the editor of "name" goes to the check box, and Space turns it on.
    edit(&mut harness, "name");
    harness.key_press(Key::Tab);
    wait_until(&mut harness, "the check box to get the keyboard", |h| {
        focused(h, "Field agree")
    });
    harness.key_press(Key::Space);
    wait_until(&mut harness, "the check box to turn on", |h| is_on(h, "Field agree"));
}

/// Undo and redo go back and forth through a copy that was moved out of memory: after two
/// changes, the form as it was opened (source 1 of this app) is parked in a temporary file.
#[test]
fn undo_and_redo_reach_copies_moved_out_of_memory() {
    let (mut harness, _) = open("forms-parked");
    harness.get_by_label("Field agree").click();
    wait_until(&mut harness, "the check box to turn on", |h| is_on(h, "Field agree"));
    harness.get_by_label("Field choice 2").click();
    wait_until(&mut harness, "choice 2 to turn on", |h| is_on(h, "Field choice 2"));
    let parked = format!("folio-{}-1-", std::process::id());
    wait_until(&mut harness, "the opened form to be parked", |_| {
        std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().starts_with(&parked))
    });

    for _ in 0..2 {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        harness.run_steps(2);
    }
    wait_until(&mut harness, "the form as it was opened", |h| {
        !is_on(h, "Field agree") && is_on(h, "Field choice 1")
    });
    for _ in 0..2 {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Y);
        harness.run_steps(2);
    }
    wait_until(&mut harness, "both changes back", |h| {
        is_on(h, "Field agree") && is_on(h, "Field choice 2")
    });
}

/// A tick that is still being put in when the tab closes is an unsaved change: closing asks,
/// and "Save" waits for the tick, so the file keeps it.
#[test]
fn closing_right_after_a_tick_asks_to_save_and_the_save_keeps_the_tick() {
    let (mut harness, path) = open("forms-close-early");
    // Both in one frame: the worker cannot have put the tick in yet.
    harness.get_by_label("Field agree").click();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::W);
    wait_for(&mut harness, "Save changes to form.pdf?");
    harness.get_by_label("Save").click();
    wait_until(&mut harness, "the tab to close", |h| {
        h.query_by_label("Close form.pdf").is_none()
    });
    let mut lib = Library::new().unwrap();
    let id = lib.open(&path).unwrap().id;
    let agree = lib
        .fields(id, 0)
        .unwrap()
        .into_iter()
        .find(|f| f.name == "agree")
        .unwrap();
    assert!(agree.on, "the saved file has the tick");
}

/// A field shows its new value at once, before the change is made, so a quick second click
/// takes a tick off again, and an editor opened again starts from the new text.
#[test]
fn a_field_acts_on_its_new_value_before_the_change_is_made() {
    let (mut harness, path) = open("forms-quick");
    // Two frames: the fields of the changed copy are not read before the second.
    harness.get_by_label("Field agree").click();
    harness.run_steps(2);
    assert!(is_on(&harness, "Field agree"), "the tick shows at once");
    harness.get_by_label("Field agree").click();
    harness.run_steps(2);
    assert!(!is_on(&harness, "Field agree"), "a second click takes it off");
    harness.get_by_label("Field choice 2").click();
    harness.run_steps(2);
    assert!(is_on(&harness, "Field choice 2") && !is_on(&harness, "Field choice 1"));

    edit(&mut harness, "name");
    harness.get_by_label("Editing field name").type_text("Ann");
    harness.key_press(Key::Enter);
    harness.run_steps(2);
    assert_eq!(value(&harness, "Field name").as_deref(), Some("Ann"));

    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    wait_until(&mut harness, "the save", |h| {
        !h.state().is_busy() && h.query_by_label(UNSAVED).is_none()
    });
    let mut lib = Library::new().unwrap();
    let id = lib.open(&path).unwrap().id;
    let fields = lib.fields(id, 0).unwrap();
    let on = |name: &str| {
        fields
            .iter()
            .filter(|f| f.name == name)
            .map(|f| f.on)
            .collect::<Vec<_>>()
    };
    assert_eq!((on("agree"), on("choice")), (vec![false], vec![false, true]));
    assert_eq!(saved_value(&path, "name"), "Ann");
}

/// Text typed into a field whose editor is still open is a change too: closing the window asks
/// to save it, and a file opened in a new tab leaves it filled in.
#[test]
fn text_still_in_the_editor_is_kept_when_the_window_closes_or_another_file_opens() {
    let (mut harness, _) = open("forms-typed");
    edit(&mut harness, "name");
    harness.get_by_label("Editing field name").type_text("Ann");
    harness.run_steps(2);
    request_window_close(&mut harness);
    wait_for(&mut harness, "Save changes before closing?");
    harness.key_press(Key::Escape);
    wait_until(&mut harness, "the name to be filled in", |h| {
        value(h, "Field name").as_deref() == Some("Ann")
    });

    edit(&mut harness, "city");
    harness.get_by_label("Editing field city").type_text("Oslo");
    harness.run_steps(2);
    let other = make_pdfs("forms-typed-other", &[("other.pdf", &[300.0])]);
    harness.state_mut().push_action(Action::Open(other));
    wait_for(&mut harness, "Close other.pdf");
    harness.get_by_label(UNSAVED).click();
    wait_until(&mut harness, "the city to be filled in", |h| {
        let city = h.query_all_by_label("Field city").next();
        city.and_then(|c| c.value()).as_deref() == Some("Oslo")
    });
}

/// What a test does to the app.
type Act = dyn Fn(&mut Harness<'static, App>);

/// A tick that cannot be put in, here in a PDF whose list of pages is damaged, is reported, and
/// the close, save or print that waited for it does not happen: the tab and the window stay
/// open, without the question whether to save, the file and the printer get nothing, and the
/// report stays on screen, so the user sees what is not in the file.
#[test]
fn a_tick_that_fails_stops_the_close_save_or_print_that_waited_for_it() {
    let key = |key| move |h: &mut Harness<'static, App>| h.key_press_modifiers(Modifiers::COMMAND, key);
    let cases: [(&str, &Act); 4] = [
        ("close", &key(Key::W)),
        ("save", &key(Key::S)),
        ("print", &key(Key::P)),
        // The window then closes without saving, so the failed save leaves the edits nowhere.
        ("save, then close the window", &|h| {
            h.key_press_modifiers(Modifiers::COMMAND, Key::S);
            h.step();
            request_window_close(h);
            // Frames without a pause, so the tick is still being put in when the answer is given.
            for _ in 0..20 {
                if h.query_by_label("Don't save").is_some() {
                    break;
                }
                h.step();
            }
            h.get_by_label("Don't save").click();
        }),
    ];
    for (i, (name, act)) in cases.into_iter().enumerate() {
        let path = common::form::slow_form(&format!("tick-fails-{i}"), true);
        let before = std::fs::read(&path).unwrap();
        let mut harness = start(vec![path.clone()]);
        let fake = common::fake_print::fake(&mut harness, true);
        fake.permits.send(()).unwrap();
        wait_for(&mut harness, "Field agree");
        // In one frame: the tick is still being put in when the key is handled.
        harness.get_by_label("Field agree").click();
        act(&mut harness);
        // Each frame's commands are read, as the one that fails the tick may close the window.
        let closed = std::cell::Cell::new(false);
        wait_until(&mut harness, "the tick to fail", |h| {
            closed.set(closed.get() || close_sent(h));
            h.query_by_label_contains("Could not change the page").is_some()
        });
        wait_until(&mut harness, "the work to end", |h| !h.state().is_busy());
        harness.run_steps(5);
        let stays = |label: &str| harness.query_by_label_contains(label).is_some();
        assert!(!closed.get(), "{name}: the window stays open");
        assert!(stays("Close broken.pdf"), "{name}: the tab stays open");
        assert!(stays("Could not change the page"), "{name}: the report stays");
        assert!(!stays("Save changes"), "{name}: no question");
        assert_eq!(std::fs::read(&path).unwrap(), before, "{name}: nothing is saved");
        let asked = fake.asked.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(asked, 0, "{name}: no print");
    }
}

/// A change made from a page that undo has since put back does not go in. The save that waited
/// for it does not run, and the report stays on screen.
#[test]
fn a_change_that_undo_overtook_stops_the_save_that_waited_for_it() {
    let path = common::form::slow_form("tick-undone", false);
    let mut harness = start(vec![path.clone()]);
    wait_for(&mut harness, "Field agree");
    harness.get_by_label("Field agree").click();
    wait_until(&mut harness, "the tick", |h| is_on(h, "Field agree"));
    wait_until(&mut harness, "the work to end", |h| !h.state().is_busy());
    // The worker is still at the untick, made from the ticked page, when undo takes the tick out.
    harness.get_by_label("Field agree").click();
    harness.run_steps(1);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    wait_until(&mut harness, "the untick to fail", |h| {
        h.query_by_label_contains("so the file was not saved").is_some()
    });
    wait_until(&mut harness, "the work to end", |h| !h.state().is_busy());
    harness.run_steps(5);
    assert!(harness.query_by_label_contains("so the file was not saved").is_some());
    assert!(harness.query_by_label_contains("Saved").is_none());
}

/// Printing right after a tick prints the page with the tick: the print waits for it.
#[test]
fn printing_right_after_a_tick_prints_the_tick() {
    let (mut harness, _) = open("forms-print");
    let fake = common::fake_print::fake(&mut harness, true);
    for _ in 0..2 {
        fake.permits.send(()).unwrap();
    }
    // Both in one frame: the worker cannot have put the tick in yet.
    harness.get_by_label("Field agree").click();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::P);
    wait_for(&mut harness, "Sent form.pdf to the printer.");
    let ticked = harness.state().tab().unwrap().doc.pages().to_vec();
    assert_eq!(
        fake.record.lock().unwrap().pages,
        ticked,
        "the pages with the tick print"
    );
}

#[test]
fn clicking_a_radio_button_turns_it_on_and_the_other_of_its_group_off() {
    let (mut harness, _) = open("forms-radio");
    assert!(is_on(&harness, "Field choice 1") && !is_on(&harness, "Field choice 2"));
    harness.get_by_label("Field choice 2").click();
    wait_until(&mut harness, "radio button 2 to turn on", |h| {
        is_on(h, "Field choice 2")
    });
    assert!(!is_on(&harness, "Field choice 1"));
    wait_for(&mut harness, UNSAVED);
}

#[test]
fn tab_walks_the_fields_in_order_and_escape_closes_the_editor_without_a_change() {
    let (mut harness, _) = open("forms-tab");
    // A selected page must not be deleted by the keys typed into an editor.
    harness.get_by_label("Page 1").click();
    harness.run_steps(2);
    edit(&mut harness, "name");
    harness.key_press(Key::Delete);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    assert!(harness.query_by_label("Page 2").is_some(), "the page was not deleted");

    // Top to bottom: the check box, the two radio buttons, then the text field "city".
    for label in ["Field agree", "Field choice 1", "Field choice 2"] {
        harness.key_press(Key::Tab);
        wait_until(&mut harness, label, |h| focused(h, label));
    }
    harness.key_press(Key::Tab);
    wait_until(&mut harness, "the editor of city", |h| focused(h, "Editing field city"));
    // Shift+Tab goes back to the radio button.
    harness.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    wait_until(&mut harness, "radio button 2", |h| focused(h, "Field choice 2"));
    assert!(harness.query_by_label("Editing field city").is_none());

    edit(&mut harness, "city");
    harness.get_by_label("Editing field city").type_text("Oslo");
    harness.key_press(Key::Escape);
    harness.run_steps(3);
    assert!(
        harness.query_by_label("Editing field city").is_none(),
        "Escape closed the editor"
    );
    settle_a_while(&mut harness);
    assert!(harness.query_by_label(UNSAVED).is_none(), "nothing changed");
    assert_eq!(value(&harness, "Field city").as_deref(), Some(""));
}

/// Steps the app for a while, so a change that was wrongly made would show.
fn settle_a_while(harness: &mut Harness<'_, App>) {
    for _ in 0..30 {
        harness.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn picking_from_the_list_of_a_choice_field_fills_it_in() {
    let (mut harness, _) = open("forms-choice");
    assert_eq!(value(&harness, "Field color").as_deref(), Some("Red"));
    harness.get_by_label("Field color").click();
    wait_for(&mut harness, "Choices for color");
    harness.get_by_label("Green").click();
    wait_until(&mut harness, "the field to show Green", |h| {
        value(h, "Field color").as_deref() == Some("Green")
    });
    assert!(harness.query_by_label("Choices for color").is_none(), "the list closed");
    wait_for(&mut harness, UNSAVED);
}

#[test]
fn tab_goes_on_to_a_field_on_another_page_and_wraps_round_at_the_end() {
    let (mut harness, _) = open("forms-pages");
    edit(&mut harness, "city");
    harness.key_press(Key::Tab);
    wait_until(&mut harness, "the list of colors", |h| focused(h, "Field color"));
    // The signature is left out, so the next field is the one on page 2, which scrolls into view.
    harness.key_press(Key::Tab);
    wait_until(&mut harness, "the editor of city on page 2", |h| {
        focused(h, "Editing field city") && h.query_by_label("Field name").is_none()
    });
    harness.key_press(Key::Tab);
    wait_until(&mut harness, "the editor of name on page 1", |h| {
        focused(h, "Editing field name")
    });
    harness.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    wait_until(&mut harness, "the editor of city on page 2", |h| {
        focused(h, "Editing field city")
    });
}
