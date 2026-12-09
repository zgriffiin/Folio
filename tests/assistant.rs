//! End-to-end tests of the assistant panel: asking for page changes, the "Ask first" cards, and
//! what the panel says when there is no key or Claude declines. Claude is played by a fake that
//! sends scripted answers; no test calls the real API.

mod common;

use common::fake_claude::*;
use common::*;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use serde_json::json;

fn three_pages(test: &str) -> Vec<std::path::PathBuf> {
    make_pdfs(test, &[("a.pdf", &[100.0, 110.0, 120.0])])
}

#[test]
fn ask_first_shows_a_card_apply_deletes_the_page_and_ctrl_z_restores_it() {
    let fake = FakeClaude::new(vec![
        calls("t1", "delete_pages", json!({"pages": [2]})),
        says("I deleted page 2."),
    ]);
    let mut harness = start_assistant(three_pages("ai-apply"), &fake, true);
    ask(&mut harness, "delete page 2");
    wait_for(&mut harness, "Delete page 2");
    assert!(
        harness.query_by_label("Page 3").is_some(),
        "nothing changes before Apply"
    );
    assert_eq!(fake.count(), 1, "the loop waits for the user");

    harness.get_by_label("Apply").click();
    wait_for(&mut harness, "I deleted page 2.");
    assert!(harness.query_by_label("Page 3").is_none(), "the page is gone");
    assert!(
        fake.result_text(1).starts_with("Done: Delete page 2."),
        "{}",
        fake.result_text(1)
    );

    // The message box still has the keyboard, and it is empty: Ctrl+Z undoes the change.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    wait_for(&mut harness, "Page 3");

    // The request carried the key, the model and the answer as it came.
    assert_eq!(fake.header(0, "x-api-key").as_deref(), Some(TEST_KEY));
    assert_eq!(fake.body(1)["model"], "claude-opus-5-5");
    assert_eq!(
        fake.body(1)["messages"][1]["content"],
        calls("t1", "delete_pages", json!({"pages": [2]}))["content"]
    );
}

#[test]
fn skip_tells_claude_the_user_declined_and_changes_nothing() {
    let fake = FakeClaude::new(vec![
        calls("t1", "rotate_pages", json!({"pages": [1, 3], "degrees": 90})),
        says("OK, I left the pages as they are."),
    ]);
    let mut harness = start_assistant(three_pages("ai-skip"), &fake, true);
    ask(&mut harness, "rotate pages 1 and 3");
    wait_for(&mut harness, "Rotate pages 1 and 3 right (90° clockwise)");
    harness.get_by_label("Skip").click();
    wait_for(&mut harness, "OK, I left the pages as they are.");
    let result = &fake.tool_results(1)[0];
    assert!(result.get("is_error").is_none());
    assert!(fake.result_text(1).contains("declined"), "{}", fake.result_text(1));
    assert!(
        harness.query_by_label("a.pdf (unsaved changes)").is_none(),
        "the document is unchanged"
    );
}

#[test]
fn apply_straight_away_changes_the_pages_without_a_card() {
    let fake = FakeClaude::new(vec![
        calls("t1", "delete_pages", json!({"pages": [3]})),
        says("Deleted page 3."),
    ]);
    let mut harness = start_assistant(three_pages("ai-now"), &fake, true);
    harness.get_by_label("AI assistant (Ctrl+Shift+A)").click();
    wait_for(&mut harness, "Apply straight away");
    harness.get_by_label("Apply straight away").click();
    harness.run_steps(2);
    ask(&mut harness, "delete the last page");
    wait_for(&mut harness, "Deleted page 3.");
    assert!(harness.query_by_label("Page 3").is_none());
    assert!(harness.query_by_label("Apply").is_none(), "no card was shown");
    assert!(
        harness
            .query_by_label("Delete page 3: done. Ctrl+Z undoes it.")
            .is_some()
    );

    // The keyboard is still in the empty message box; Ctrl+Z undoes the change there too.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    wait_for(&mut harness, "Page 3");
    // Typed text keeps Ctrl+Z for itself.
    harness.get_by_label(MESSAGE_BOX).type_text("x");
    harness.run_steps(1);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    harness.run_steps(3);
    assert!(
        harness.query_by_label("Page 3").is_some(),
        "Ctrl+Y did not redo the delete"
    );
}

#[test]
fn stop_ends_a_request_and_the_next_message_still_works() {
    let fake = FakeClaude::empty();
    let gate = fake.then_held(calls("t1", "delete_pages", json!({"pages": [1]})));
    fake.then(200, says("Hello again."));
    let mut harness = start_assistant(three_pages("ai-stop"), &fake, true);
    ask(&mut harness, "delete page 1");
    wait_requests(&mut harness, &fake, 1);
    harness.get_by_label("Stop").click();
    wait_for(&mut harness, "Stopped.");
    gate.send(()).unwrap();
    harness.run_steps(5);
    assert!(
        harness.query_by_label("Apply").is_none(),
        "the stopped request shows no card"
    );

    ask(&mut harness, "hello");
    wait_for(&mut harness, "Hello again.");
    // The stopped tool call got a result, so the conversation is still valid.
    let results = fake.tool_results(1);
    assert_eq!(results[0]["tool_use_id"], "t1");
    assert_eq!(results[0]["is_error"], json!(true));
    let last = fake.body(1)["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["content"].as_array().unwrap().last().unwrap()["text"], "hello");
}

#[test]
fn the_panel_works_with_tabs_on_the_right_and_inserts_a_blank_page() {
    let fake = FakeClaude::new(vec![
        calls("t1", "insert_blank_page", json!({"page": 1, "side": "after"})),
        says("Added a blank page."),
    ]);
    let mut harness = start_assistant(three_pages("ai-right"), &fake, true);
    choose_tabs(&mut harness, "Tabs on the right");
    ask(&mut harness, "add a blank page after page 1");
    wait_for(&mut harness, "Insert a blank page after page 1");
    assert!(harness.query_by_label("Open files").is_some(), "the tab list stays");
    harness.get_by_label("Apply").click();
    wait_for(&mut harness, "Added a blank page.");
    // Page 4 is below the fold of the thumbnail list, so the count comes from the result.
    assert_eq!(
        fake.result_text(1),
        "Done: Insert a blank page after page 1. The document now has 4 pages."
    );
    assert!(
        harness.query_by_label_contains("of 4").is_some(),
        "the status bar counts 4 pages"
    );
}

#[test]
fn without_a_key_the_panel_offers_settings_and_sends_nothing() {
    let fake = FakeClaude::new(vec![says("never sent")]);
    let mut harness = start_assistant(three_pages("ai-no-key"), &fake, false);
    ask(&mut harness, "hello");
    wait_for(
        &mut harness,
        "Add your Claude API key in Settings to use the assistant.",
    );
    harness.get_by_label("Go to Settings").click();
    wait_for(&mut harness, "API key");
    assert_eq!(fake.count(), 0);
}

#[test]
fn a_refusal_says_claude_declined() {
    let fake = FakeClaude::new(vec![json!({
        "content": [],
        "stop_reason": "refusal",
        "stop_details": {"category": "cyber"},
    })]);
    let mut harness = start_assistant(three_pages("ai-refusal"), &fake, true);
    ask(&mut harness, "something odd");
    wait_until(&mut harness, "the refusal", |h| {
        h.query_by_label_contains("Claude declined this request.").is_some()
    });
    // The panel is ready for the next message.
    assert!(harness.query_by_label("Stop").is_none());
}

#[test]
fn a_busy_server_offers_retry_which_sends_again() {
    let fake = FakeClaude::empty();
    fake.then(
        529,
        json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
    );
    fake.then(200, says("Here I am."));
    let mut harness = start_assistant(three_pages("ai-retry"), &fake, true);
    ask(&mut harness, "hello");
    wait_for(&mut harness, "Retry");
    assert!(harness.query_by_label_contains("Overloaded").is_some());
    assert_eq!(fake.count(), 1, "no retry happens on its own");
    harness.get_by_label("Retry").click();
    wait_for(&mut harness, "Here I am.");
    assert_eq!(
        fake.body(1)["messages"],
        fake.body(0)["messages"],
        "the same conversation is sent"
    );
}

#[test]
fn closing_the_tab_during_a_request_stops_the_conversation() {
    let fake = FakeClaude::empty();
    let gate = fake.then_held(calls("t1", "delete_pages", json!({"pages": [1]})));
    let files = make_pdfs(
        "ai-close",
        &[("a.pdf", &[100.0, 110.0]), ("b.pdf", &[100.0, 110.0, 120.0])],
    );
    let mut harness = start_assistant(files, &fake, true);
    harness.get_by_label("a.pdf").click();
    harness.run_steps(2);
    harness.get_by_label("AI assistant (Ctrl+Shift+A)").click();
    wait_for(&mut harness, "Apply straight away");
    harness.get_by_label("Apply straight away").click();
    ask(&mut harness, "delete page 1");
    wait_requests(&mut harness, &fake, 1);

    harness.get_by_label("Close a.pdf").click();
    wait_until(&mut harness, "a.pdf to close", |h| {
        h.query_by_label("Close a.pdf").is_none()
    });
    gate.send(()).unwrap();
    // The thread lets go of the client when it ends; the test and the app hold the rest.
    wait_until(&mut harness, "the conversation's thread to end", |_| {
        std::sync::Arc::strong_count(&fake) == 2
    });
    harness.run_steps(5);
    assert_eq!(fake.count(), 1, "no tool ran and nothing more was sent");
    assert!(harness.query_by_label("Page 3").is_some(), "b.pdf keeps its pages");
}

#[test]
fn edits_go_to_the_conversations_tab_when_another_tab_is_active() {
    let fake = FakeClaude::empty();
    let gate = fake.then_held(calls("t1", "delete_pages", json!({"pages": [1, 2]})));
    fake.then(200, says("Deleted pages 1 and 2."));
    let files = make_pdfs(
        "ai-other-tab",
        &[("a.pdf", &[100.0, 110.0, 120.0]), ("b.pdf", &[100.0, 110.0, 120.0])],
    );
    let mut harness = start_assistant(files, &fake, true);
    harness.get_by_label("a.pdf").click();
    harness.run_steps(2);
    harness.get_by_label("AI assistant (Ctrl+Shift+A)").click();
    wait_for(&mut harness, "Apply straight away");
    harness.get_by_label("Apply straight away").click();
    ask(&mut harness, "delete pages 1 and 2");
    wait_requests(&mut harness, &fake, 1);

    harness.get_by_label("b.pdf").click();
    harness.run_steps(2);
    gate.send(()).unwrap();
    wait_requests(&mut harness, &fake, 2);
    harness.run_steps(3);
    assert!(harness.query_by_label("Page 3").is_some(), "b.pdf keeps its pages");
    harness.get_by_label("a.pdf (unsaved changes)").click();
    wait_until(&mut harness, "a.pdf to show", |h| h.query_by_label("Page 2").is_none());
    assert!(harness.query_by_label("Page 1").is_some());
}
