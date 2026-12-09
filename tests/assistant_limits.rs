//! End-to-end tests of the assistant's limits: page images that fit a box, the cap on requests
//! per message, cut-off answers, and requests the API refuses.

mod common;

use base64::Engine;
use common::fake_claude::*;
use common::*;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

/// Width, height and PNG colour type of an image block.
fn png_header(block: &Value) -> (u32, u32, u8) {
    let data = block["source"]["data"].as_str().unwrap();
    let png = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
    let number = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    (number(16), number(20), png[25])
}

#[test]
fn page_images_fit_a_box_and_blank_pages_are_gray() {
    let file = make_sized_pdf("ai-box", "box.pdf", &[(100.0, 1600.0), (1600.0, 100.0)]);
    let fake = FakeClaude::new(vec![
        calls("t1", "view_pages", json!({"pages": [1, 2]})),
        says("One tall page, one wide page."),
    ]);
    let mut harness = start_assistant(vec![file], &fake, true);
    ask(&mut harness, "look at the pages");
    wait_for(&mut harness, "One tall page, one wide page.");
    let results = fake.tool_results(1);
    let images: Vec<(u32, u32, u8)> = results[0]["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["type"] == "image")
        .map(png_header)
        .collect();
    // Colour type 0 is grayscale.
    assert_eq!(images, [(98, 1568, 0), (1568, 98, 0)]);
}

#[test]
fn a_message_leads_to_at_most_thirty_requests() {
    let fake = FakeClaude::new(
        (0..31)
            .map(|n| calls(&format!("t{n}"), "get_document", json!({})))
            .collect(),
    );
    let mut harness = start_assistant(
        vec![make_pdfs("ai-steps", &[("s.pdf", &[100.0])]).remove(0)],
        &fake,
        true,
    );
    ask(&mut harness, "loop forever");
    wait_until(&mut harness, "the step limit", |h| {
        h.query_by_label_contains("stopped after many steps").is_some()
    });
    assert_eq!(fake.count(), 30);
}

#[test]
fn a_cut_off_tool_call_gets_a_result_and_the_next_message_works() {
    let mut cut = calls("t1", "delete_pages", json!({"pages": [1]}));
    cut["stop_reason"] = json!("max_tokens");
    let fake = FakeClaude::new(vec![cut, says("Carrying on.")]);
    let mut harness = start_assistant(make_pdfs("ai-cut", &[("c.pdf", &[100.0, 110.0])]), &fake, true);
    ask(&mut harness, "delete page 1");
    wait_until(&mut harness, "the cut-off message", |h| {
        h.query_by_label_contains("cut off").is_some()
    });
    assert!(
        harness.query_by_label("Apply").is_none(),
        "the cut-off call does not run"
    );
    ask(&mut harness, "go on");
    wait_for(&mut harness, "Carrying on.");
    let results = fake.tool_results(1);
    assert_eq!(results[0]["tool_use_id"], "t1");
    assert!(fake.result_text(1).starts_with("Not run"), "{}", fake.result_text(1));
    let last = fake.body(1)["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["content"].as_array().unwrap().last().unwrap()["text"], "go on");
}

#[test]
fn a_tool_use_stop_without_a_tool_call_ends_the_answer() {
    let odd = json!({"content": [{"type": "text", "text": "Let me think."}], "stop_reason": "tool_use"});
    let fake = FakeClaude::new(vec![odd, says("Done.")]);
    let mut harness = start_assistant(make_pdfs("ai-odd", &[("o.pdf", &[100.0])]), &fake, true);
    ask(&mut harness, "hi");
    wait_for(&mut harness, "Let me think.");
    harness.run_steps(5);
    assert_eq!(fake.count(), 1, "nothing is sent without a tool result");
    ask(&mut harness, "and?");
    wait_for(&mut harness, "Done.");
    for message in fake.body(1)["messages"].as_array().unwrap() {
        assert!(!message["content"].as_array().unwrap().is_empty(), "{message}");
    }
}

#[test]
fn a_request_the_api_refuses_suggests_a_new_conversation() {
    let fake = FakeClaude::empty();
    fake.then(
        413,
        json!({"type": "error", "error": {"type": "request_too_large", "message": "Request too large"}}),
    );
    let mut harness = start_assistant(make_pdfs("ai-413", &[("r.pdf", &[100.0])]), &fake, true);
    ask(&mut harness, "hi");
    wait_until(&mut harness, "the refusal", |h| {
        h.query_by_label_contains("Request too large").is_some()
    });
    assert!(harness.query_by_label_contains("start a New conversation").is_some());
    assert!(
        harness.query_by_label("New conversation").is_some(),
        "the button is there"
    );
}
