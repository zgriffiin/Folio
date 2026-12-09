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

/// An answer as the API might send it: keys out of alphabetical order, and a block type Folio
/// does not know. It must go back byte for byte.
const UNSORTED: &str = r#"{"stop_reason":"tool_use","content":[{"type":"thinking","thinking":"","signature":"zz"},{"type":"fallback","z":1,"a":{"y":2,"b":3}},{"type":"tool_use","name":"delete_pages","id":"t1","input":{"pages":[2]}}]}"#;

#[test]
fn ask_first_shows_a_card_apply_deletes_the_page_and_ctrl_z_restores_it() {
    let fake = FakeClaude::empty();
    fake.then_raw(UNSORTED);
    fake.then(200, says("I deleted page 2."));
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
    let content = &UNSORTED[UNSORTED.find("[{").unwrap()..UNSORTED.len() - 1];
    assert!(
        fake.raw(1)
            .contains(&format!(r#"{{"role":"assistant","content":{content}}}"#)),
        "the answer went back changed: {}",
        fake.raw(1)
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
    apply_straight_away(&mut harness);
    ask(&mut harness, "delete the last page");
    wait_for(&mut harness, "Deleted page 3.");
    assert!(harness.query_by_label("Page 3").is_none());
    assert!(harness.query_by_label("Apply").is_none(), "no card was shown");
    assert!(
        harness
            .query_by_label("Deleted page 3. Not saved yet: Ctrl+S saves, Ctrl+Z undoes.")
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

    // The next message goes at once, without waiting for the abandoned request.
    ask(&mut harness, "hello");
    wait_for(&mut harness, "Hello again.");
    let messages = fake.body(1)["messages"].clone();
    assert_eq!(
        messages.as_array().unwrap().len(),
        1,
        "the abandoned answer is not kept"
    );
    let texts: Vec<&str> = messages[0]["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["delete page 1", "hello"]);

    // The abandoned answer arrives late and changes nothing.
    gate.send(()).unwrap();
    harness.run_steps(10);
    assert!(
        harness.query_by_label("Apply").is_none(),
        "no card from the old request"
    );
    assert!(harness.query_by_label("Page 1").is_some());
}

#[test]
fn ctrl_shift_a_closes_the_panel_from_the_message_box() {
    let fake = FakeClaude::empty();
    let mut harness = start_assistant(three_pages("ai-toggle"), &fake, true);
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::A);
    wait_for(&mut harness, MESSAGE_BOX);
    // Opening the panel puts the keyboard in the message box.
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::A);
    wait_until(&mut harness, "the panel to close", |h| {
        h.query_by_label(MESSAGE_BOX).is_none()
    });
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
fn a_blank_page_goes_next_to_the_copy_of_a_page_that_claude_named() {
    let fake = FakeClaude::new(vec![
        calls("t1", "insert_blank_page", json!({"page": 3, "side": "after"})),
        says("Added a blank page."),
    ]);
    let files = make_pdfs("ai-copies", &[("h.pdf", &[100.0, 110.0]), ("i.pdf", &[300.0])]);
    let mut harness = start_assistant(files, &fake, true);
    wait_for(&mut harness, "i.pdf");
    // Two copies of page 2 of h.pdf go into i.pdf: its pages 2 and 3 are the same page.
    for target in ["i.pdf", "i.pdf (unsaved changes)"] {
        harness.get_by_label("h.pdf").click();
        harness.run_steps(2);
        let (page, tab) = (center(&harness, "Page 2"), center(&harness, target));
        drag(&mut harness, page, tab);
        harness.run_steps(2);
    }
    harness.get_by_label("i.pdf (unsaved changes)").click();
    wait_for(&mut harness, "Page 3");
    apply_straight_away(&mut harness);
    ask(&mut harness, "add a blank page after page 3");
    wait_for(&mut harness, "Added a blank page.");
    assert_eq!(
        fake.result_text(1),
        "Done: Insert a blank page after page 3. The document now has 4 pages."
    );
}

#[test]
fn without_a_key_the_panel_offers_settings_then_sends_the_message_again() {
    let fake = FakeClaude::new(vec![says("Hello, I can help.")]);
    let key_file = test_folder("folio-e2e-key", "ai-no-key").join("api-key.bin");
    let mut harness = start_assistant_with_key_file(three_pages("ai-no-key"), &fake, key_file);
    ask(&mut harness, "hello");
    wait_until(&mut harness, "the missing key", |h| {
        h.query_by_label_contains("Get a key at console.anthropic.com")
            .is_some()
    });
    assert_eq!(fake.count(), 0);

    harness.get_by_label("Go to Settings").click();
    wait_for(&mut harness, "API key");
    harness.get_by_label("API key").click();
    harness.run_steps(2);
    harness.get_by_label("API key").type_text(TEST_KEY);
    harness.run_steps(2);
    harness.get_by_label("Save key").click();
    wait_for(&mut harness, "Key saved, ending in 1234");
    harness.get_by_label("Close").click();
    wait_for(&mut harness, "Send again");
    harness.get_by_label("Send again").click();
    wait_for(&mut harness, "Hello, I can help.");
    assert_eq!(fake.header(0, "x-api-key").as_deref(), Some(TEST_KEY));
    assert_eq!(fake.body(0)["messages"][0]["content"][0]["text"], "hello");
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
