//! End-to-end tests of a form field that is still being filled in when the user closes, saves or
//! prints: what waits for it, and what happens when it cannot be put in.

mod common;

use common::form::{is_on, open};
use common::*;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::App;
use folio::engine::Library;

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

/// Issue #45: closing a tab while a save waits for a tick keeps that save. The tab closes once
/// the save is written, which holds the tick, so there is nothing left to ask about.
#[test]
fn closing_a_tab_while_a_save_waits_for_a_tick_keeps_the_save() {
    let path = common::form::slow_form("close-waiting-save", false);
    let mut harness = start(vec![path.clone()]);
    wait_for(&mut harness, "Field agree");
    // In one frame: the save waits for the tick, and the tab is asked to close.
    harness.get_by_label("Field agree").click();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::W);
    let asked = std::cell::Cell::new(false);
    wait_until(&mut harness, "the tab to close", |h| {
        asked.set(asked.get() || h.query_by_label_contains("Save changes").is_some());
        h.query_by_label("Close broken.pdf").is_none()
    });
    assert!(!asked.get(), "no question");
    let mut lib = Library::new().unwrap();
    let id = lib.open(&path).unwrap().id;
    let agree = common::form::summary(&lib, id, 0).into_iter().find(|f| f.0 == "agree");
    assert!(agree.is_some_and(|f| f.3), "the saved file has the tick");
}

/// Issue #41: a tick that fails while "Save all" saves another tab is still reported after that
/// save's "Saved" message, until the user dismisses the report.
#[test]
fn a_failed_tick_stays_reported_after_another_tab_is_saved() {
    let broken = common::form::slow_form("tick-fails-save-all", true);
    let other = make_pdfs("tick-fails-save-all", &[("a.pdf", &[100.0, 110.0])]).remove(0);
    let mut harness = start(vec![other, broken]);
    // Both files open first: a file that finishes opening becomes the active tab, so the large
    // form opening late would take the rotation below meant for a.pdf.
    wait_for(&mut harness, "broken.pdf");
    wait_for(&mut harness, "a.pdf");
    harness.get_by_label("a.pdf").click();
    harness.run_steps(2);
    harness.get_by_label("Page 1").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    wait_for(&mut harness, "a.pdf (unsaved changes)");

    harness.get_by_label("broken.pdf").click();
    wait_for(&mut harness, "Field agree");
    harness.get_by_label("Field agree").click();
    request_window_close(&mut harness);
    wait_for(&mut harness, "Save all");
    harness.get_by_label("Save all").click();
    wait_for(&mut harness, "Saved a.pdf.");
    wait_until(&mut harness, "the work to end", |h| !h.state().is_busy());
    let report = "Could not change the page";
    assert!(harness.query_by_label_contains(report).is_some(), "the report stays");

    harness.get_by_label("Dismiss message").click();
    harness.run_steps(2);
    assert!(harness.query_by_label_contains(report).is_none(), "dismissed");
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
