//! End-to-end tests of what keeps the assistant's changes safe: Stop, changes the user makes
//! while Claude works, cards, and a run without the fake never reaching the real API.

mod common;

use common::fake_claude::*;
use common::*;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use serde_json::json;
use std::time::Duration;

const STALE: &str = "Not done: the pages changed since you last looked. Call get_document, then try again.";

fn three_pages(test: &str) -> Vec<std::path::PathBuf> {
    make_pdfs(test, &[("a.pdf", &[100.0, 110.0, 120.0])])
}

fn page_count_is(harness: &egui_kittest::Harness<'_, folio::app::App>, count: usize) -> bool {
    harness.query_by_label_contains(&format!("of {count}")).is_some()
}

#[test]
fn stop_during_a_blank_page_insert_adds_no_page() {
    let fake = FakeClaude::empty();
    let gate = fake.then_held(calls("t1", "insert_blank_page", json!({"page": 1, "side": "after"})));
    fake.then(200, says("Hi."));
    let mut harness = start_assistant(three_pages("ai-stop-blank"), &fake, true);
    apply_straight_away(&mut harness);
    ask(&mut harness, "add a blank page");
    wait_requests(&mut harness, &fake, 1);

    // One frame per step: the first starts the blank page, and the next, with a one-frame
    // click, stops the request before the worker's page is inserted.
    harness.ctx.options_mut(|o| o.max_passes = std::num::NonZeroUsize::MIN);
    gate.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    harness.step();
    assert!(harness.state().is_busy(), "the blank page was started");
    harness.get_by_label("Stop").click_accesskit();
    harness.step();
    std::thread::sleep(Duration::from_millis(300));
    harness.run_steps(5);
    assert!(page_count_is(&harness, 3), "no blank page was added");

    // Claude is told the truth: the insert was not done.
    ask(&mut harness, "hi");
    wait_for(&mut harness, "Hi.");
    let results = fake.tool_results(1);
    assert_eq!(results[0]["tool_use_id"], "t1");
    assert_eq!(results[0]["is_error"], json!(true));
}

#[test]
fn an_edit_is_refused_when_the_user_changed_the_pages_meanwhile() {
    let fake = FakeClaude::empty();
    let gate = fake.then_held(calls("t1", "delete_pages", json!({"pages": [1]})));
    fake.then(200, says("I will look again."));
    let mut harness = start_assistant(three_pages("ai-stale-now"), &fake, true);
    apply_straight_away(&mut harness);
    ask(&mut harness, "delete page 1");
    wait_requests(&mut harness, &fake, 1);

    // The user deletes page 3 while Claude works.
    harness.get_by_label("Page 3").click();
    harness.run_steps(2);
    harness.key_press(Key::Delete);
    wait_until(&mut harness, "page 3 to go", |h| page_count_is(h, 2));
    gate.send(()).unwrap();
    wait_for(&mut harness, "I will look again.");
    assert_eq!(fake.result_text(1), STALE);
    assert!(page_count_is(&harness, 2), "only the user's change was made");
}

#[test]
fn a_user_change_while_claude_reads_still_makes_the_next_edit_wait() {
    let fake = FakeClaude::empty();
    // Page 6 is out of view, so its text is not read yet when Claude asks for it.
    let gate = fake.then_held(calls("t1", "read_page_text", json!({"pages": [6]})));
    fake.then(200, calls("t2", "delete_pages", json!({"pages": [1]})));
    fake.then(200, says("I will look again."));
    let files = make_pdfs(
        "ai-stale-read",
        &[("a.pdf", &[100.0, 110.0, 120.0, 130.0, 140.0, 150.0])],
    );
    let mut harness = start_assistant(files, &fake, true);
    apply_straight_away(&mut harness);
    ask(&mut harness, "delete page 1");
    wait_requests(&mut harness, &fake, 1);
    harness.get_by_label("Page 2").click();
    harness.run_steps(2);

    // One frame per step: the first starts the read, and the next deletes page 2 before the
    // text arrives. The text Claude gets is from before that change.
    harness.ctx.options_mut(|o| o.max_passes = std::num::NonZeroUsize::MIN);
    gate.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    harness.step();
    harness.key_press(Key::Delete);
    harness.step();
    wait_for(&mut harness, "I will look again.");
    assert!(fake.result_text(1).contains("Page 6 "), "{}", fake.result_text(1));
    assert_eq!(fake.result_text(2), STALE);
    assert!(page_count_is(&harness, 5), "only the user's change was made");
}

#[test]
fn after_skip_a_user_change_still_makes_the_next_edit_wait() {
    let fake = FakeClaude::new(vec![
        calls("t1", "delete_pages", json!({"pages": [1]})),
        calls("t2", "delete_pages", json!({"pages": [2]})),
        says("I will look again."),
    ]);
    let mut harness = start_assistant(three_pages("ai-stale-skip"), &fake, true);
    ask(&mut harness, "delete a page");
    wait_for(&mut harness, "Delete page 1");
    harness.get_by_label("Page 2").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    wait_for(&mut harness, "a.pdf (unsaved changes)");
    harness.get_by_label("Skip").click();
    wait_for(&mut harness, "I will look again.");
    assert_eq!(fake.result_text(2), STALE);
    assert!(page_count_is(&harness, 3), "nothing was deleted");
}

#[test]
fn reading_a_page_after_a_user_change_does_not_let_the_next_edit_through() {
    for tool in ["read_page_text", "view_pages"] {
        let fake = FakeClaude::new(vec![
            says("Hello."),
            calls("t1", tool, json!({"pages": [1]})),
            calls("t2", "delete_pages", json!({"pages": [1]})),
            says("I will look again."),
        ]);
        let mut harness = start_assistant(three_pages(&format!("ai-stale-{tool}")), &fake, true);
        apply_straight_away(&mut harness);
        ask(&mut harness, "hello");
        wait_for(&mut harness, "Hello.");
        // The user deletes page 2; one page does not show Claude the new page list.
        harness.get_by_label("Page 2").click();
        harness.run_steps(2);
        harness.key_press(Key::Delete);
        wait_for(&mut harness, "a.pdf (unsaved changes)");
        ask(&mut harness, "delete page 1");
        wait_for(&mut harness, "I will look again.");
        assert_eq!(fake.result_text(3), STALE, "after {tool}");
        assert!(
            page_count_is(&harness, 2),
            "only the user's change was made, after {tool}"
        );
    }
}

#[test]
fn claudes_own_edit_lets_its_next_edit_through() {
    let fake = FakeClaude::new(vec![
        calls("t1", "delete_pages", json!({"pages": [3]})),
        calls("t2", "delete_pages", json!({"pages": [1]})),
        says("Deleted both."),
    ]);
    let mut harness = start_assistant(three_pages("ai-own-edits"), &fake, true);
    apply_straight_away(&mut harness);
    ask(&mut harness, "delete pages 3 and 1, one at a time");
    wait_for(&mut harness, "Deleted both.");
    assert!(fake.result_text(1).starts_with("Done"), "{}", fake.result_text(1));
    assert!(fake.result_text(2).starts_with("Done"), "{}", fake.result_text(2));
    assert!(page_count_is(&harness, 1));
}

#[test]
fn a_card_is_refused_when_the_pages_changed_before_apply() {
    let fake = FakeClaude::new(vec![
        calls("t1", "delete_pages", json!({"pages": [1]})),
        says("I will look again."),
    ]);
    let mut harness = start_assistant(three_pages("ai-stale-card"), &fake, true);
    ask(&mut harness, "delete page 1");
    wait_for(&mut harness, "Delete page 1");
    harness.get_by_label("Page 2").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    wait_for(&mut harness, "a.pdf (unsaved changes)");
    harness.get_by_label("Apply").click();
    wait_for(&mut harness, "I will look again.");
    assert_eq!(fake.result_text(1), STALE);
    assert!(page_count_is(&harness, 3), "nothing was deleted");
}

#[test]
fn while_a_card_waits_stop_is_hidden_and_new_conversation_ends_it() {
    let fake = FakeClaude::new(vec![calls("t1", "delete_pages", json!({"pages": [1]})), says("Hi.")]);
    let mut harness = start_assistant(three_pages("ai-card-new"), &fake, true);
    ask(&mut harness, "delete page 1");
    wait_for(&mut harness, "Delete page 1");
    assert!(harness.query_by_label("Stop").is_none(), "Skip ends a waiting card");

    harness.get_by_label("New conversation").click();
    wait_until(&mut harness, "the card to go", |h| h.query_by_label("Apply").is_none());
    assert!(
        harness.query_by_label("delete page 1").is_none(),
        "the conversation is cleared"
    );
    ask(&mut harness, "hi");
    wait_for(&mut harness, "Hi.");
    assert_eq!(fake.body(1)["messages"].as_array().unwrap().len(), 1, "a fresh history");
    assert!(page_count_is(&harness, 3));
}

#[test]
fn ask_first_shows_a_copy_as_a_card() {
    let fake = FakeClaude::new(vec![
        calls("t1", "copy_to_clipboard", json!({"text": "Total: 42"})),
        says("Copied."),
    ]);
    let mut harness = start_assistant(three_pages("ai-copy-card"), &fake, true);
    ask(&mut harness, "copy the total");
    wait_until(&mut harness, "the copy card", |h| {
        h.query_by_label_contains("Copy this text to the clipboard").is_some()
    });
    assert!(
        harness.query_by_label_contains("Total: 42").is_some(),
        "the card shows the text"
    );
    harness.get_by_label("Apply").click();
    assert_eq!(copied(&mut harness).as_deref(), Some("Total: 42"));
    wait_for(&mut harness, "Copied.");
}

#[test]
fn an_edit_that_changes_nothing_says_so() {
    let fake = FakeClaude::new(vec![
        calls("t1", "move_pages", json!({"pages": [2], "before": 3})),
        says("It was already there."),
    ]);
    let mut harness = start_assistant(three_pages("ai-no-change"), &fake, true);
    apply_straight_away(&mut harness);
    ask(&mut harness, "move page 2 before page 3");
    wait_for(&mut harness, "It was already there.");
    assert!(
        fake.result_text(1).starts_with("Nothing changed"),
        "{}",
        fake.result_text(1)
    );
    assert!(harness.query_by_label_contains("undoes").is_none(), "no undo to offer");
    assert!(harness.query_by_label("a.pdf (unsaved changes)").is_none());
}

#[test]
fn without_the_fake_a_test_run_never_reaches_the_api() {
    let mut harness = start(three_pages("ai-closed"));
    wait_for(&mut harness, "Close a.pdf");
    ask(&mut harness, "hello");
    wait_until(&mut harness, "the refusal to send", |h| {
        h.query_by_label_contains("not available in this run").is_some()
    });
}
