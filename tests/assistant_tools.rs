//! End-to-end tests of the assistant's tool loop: Claude reads pages, looks at them, and changes
//! them over several requests. Claude is played by a fake; no test calls the real API.

mod common;

use base64::Engine;
use common::fake_claude::*;
use common::*;
use egui_kittest::kittest::Queryable;
use folio::engine::PageSize;
use serde_json::json;

const PAGE: PageSize = PageSize {
    width: 612.0,
    height: 300.0,
};

#[test]
fn a_blank_page_goes_next_to_the_copy_of_a_page_that_claude_named() {
    let fake = FakeClaude::new(vec![
        calls("t1", "insert_blank_page", json!({"page": 3, "side": "after"})),
        calls("t2", "read_page_text", json!({"pages": [3, 4]})),
        says("Added a blank page."),
    ]);
    let alpha: &[(f32, f32, f32, &str)] = &[(72.0, 60.0, 14.0, "Alpha chapter")];
    let beta: &[(f32, f32, f32, &str)] = &[(72.0, 60.0, 14.0, "Beta chapter")];
    let text = make_text_pdf("ai-copies", PAGE, &[alpha, beta]);
    let blank = make_pdfs("ai-copies", &[("i.pdf", &[300.0])]);
    let mut harness = start_assistant(vec![text, blank[0].clone()], &fake, true);
    wait_for(&mut harness, "i.pdf");
    // Two copies of the Beta page go into i.pdf: its pages 2 and 3 are the same page.
    for target in ["i.pdf", "i.pdf (unsaved changes)"] {
        harness.get_by_label("text.pdf").click();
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
    // The blank page is page 4, after the second copy, not between the two copies.
    let read = fake.result_text(2);
    assert!(read.contains("Page 3:\nBeta chapter"), "{read}");
    assert!(read.contains("Page 4 has no text"), "{read}");
}

#[test]
fn claude_reads_the_text_then_moves_a_page_then_reads_again() {
    let alpha: &[(f32, f32, f32, &str)] = &[(72.0, 60.0, 14.0, "Alpha chapter")];
    let beta: &[(f32, f32, f32, &str)] = &[(72.0, 60.0, 14.0, "Beta chapter")];
    let file = make_text_pdf("ai-loop", PAGE, &[alpha, beta, &[]]);
    let fake = FakeClaude::new(vec![
        calls("t1", "read_page_text", json!({"pages": [1, 2, 3]})),
        calls("t2", "move_pages", json!({"pages": [2], "before": 1})),
        calls("t3", "read_page_text", json!({"pages": [1]})),
        says("Beta is first now."),
    ]);
    let mut harness = start_assistant(vec![file], &fake, true);
    harness.get_by_label("AI assistant (Ctrl+Shift+A)").click();
    wait_for(&mut harness, "Apply straight away");
    harness.get_by_label("Apply straight away").click();
    ask(&mut harness, "put the Beta chapter first");
    wait_for(&mut harness, "Beta is first now.");

    let read = fake.result_text(1);
    assert!(read.contains("Page 1:\nAlpha chapter"), "{read}");
    assert!(read.contains("Page 2:\nBeta chapter"), "{read}");
    assert!(read.contains("Page 3 has no text"), "{read}");
    assert!(fake.result_text(2).starts_with("Done: Move page 2 before page 1."));
    assert!(
        fake.result_text(3).starts_with("Page 1:\nBeta chapter"),
        "{}",
        fake.result_text(3)
    );

    answers_went_back_unchanged(&fake);
}

/// Every answer went back unchanged, and every request had the same tools and system text.
fn answers_went_back_unchanged(fake: &FakeClaude) {
    let last = fake.body(3);
    let messages = last["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 7, "user, then three rounds of answer and results");
    for (n, id) in [(1, "t1"), (3, "t2"), (5, "t3")] {
        assert_eq!(messages[n]["content"][0]["signature"], format!("sig-{id}"));
    }
    for n in 0..3 {
        assert_eq!(fake.body(n)["tools"], last["tools"]);
        assert_eq!(fake.body(n)["system"], last["system"]);
    }
}

#[test]
fn view_pages_sends_png_images_of_the_pages() {
    let files = make_pdfs("ai-view", &[("v.pdf", &[300.0, 200.0])]);
    let fake = FakeClaude::new(vec![
        calls("t1", "view_pages", json!({"pages": [2, 1]})),
        says("Both pages are blank."),
    ]);
    let mut harness = start_assistant(files, &fake, true);
    ask(&mut harness, "what is on the pages?");
    wait_for(&mut harness, "Both pages are blank.");

    let results = fake.tool_results(1);
    let content = results[0]["content"].as_array().unwrap();
    let labels: Vec<&str> = content.iter().filter_map(|b| b["text"].as_str()).collect();
    assert_eq!(labels, ["Page 1:", "Page 2:"]);
    let images: Vec<_> = content.iter().filter(|b| b["type"] == "image").collect();
    assert_eq!(images.len(), 2);
    for image in images {
        assert_eq!(image["source"]["type"], "base64");
        assert_eq!(image["source"]["media_type"], "image/png");
        let data = image["source"]["data"].as_str().unwrap();
        let png = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }
}

#[test]
fn bad_page_numbers_go_back_to_claude_as_errors() {
    let files = make_pdfs("ai-bad-page", &[("p.pdf", &[100.0, 110.0])]);
    let fake = FakeClaude::new(vec![
        calls("t1", "delete_pages", json!({"pages": [5]})),
        says("That page does not exist."),
    ]);
    let mut harness = start_assistant(files, &fake, true);
    ask(&mut harness, "delete page 5");
    wait_for(&mut harness, "That page does not exist.");
    let result = &fake.tool_results(1)[0];
    assert_eq!(result["is_error"], json!(true));
    assert!(fake.result_text(1).contains("no page 5"), "{}", fake.result_text(1));
    assert!(harness.query_by_label("Apply").is_none(), "no card for a bad call");
}

#[test]
fn get_document_and_copy_to_clipboard() {
    let files = make_pdfs("ai-doc", &[("d.pdf", &[100.0, 100.0, 300.0])]);
    let fake = FakeClaude::new(vec![calls("t1", "get_document", json!({}))]);
    // The copy waits, so the test is looking when it happens.
    let gate = fake.then_held(calls("t2", "copy_to_clipboard", json!({"text": "copied by Claude"})));
    fake.then(200, says("Done."));
    let mut harness = start_assistant(files, &fake, true);
    // "Ask first" shows a copy as a card; this mode copies at once.
    apply_straight_away(&mut harness);
    ask(&mut harness, "describe it and copy something");
    wait_requests(&mut harness, &fake, 2);
    gate.send(()).unwrap();
    let copied = copied(&mut harness);
    assert_eq!(copied.as_deref(), Some("copied by Claude"));
    wait_for(&mut harness, "Done.");
    let summary = fake.result_text(1);
    assert!(summary.contains("File: d.pdf\nPages: 3"), "{summary}");
    assert!(
        summary.contains("Pages 1 and 2: 100 × 200 points, portrait"),
        "{summary}"
    );
    assert!(summary.contains("Page 3: 300 × 200 points, landscape"), "{summary}");
}
