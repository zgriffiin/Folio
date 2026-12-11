//! End-to-end tests for the Signatures window. Signers are kept in a temporary folder, never in
//! the user's own.

mod common;

use common::*;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::{Action, App};
use folio::signers::Mark;

/// Opens the pad for the signature, draws one line across it, and uses it.
fn draw_signature(harness: &mut Harness<'_, App>) {
    harness.get_by_label("Draw signature").click();
    wait_for(harness, "Signature pad");
    wait_for(harness, "Draw Ann Lee's signature");
    assert!(
        harness.get_by_label("Use this").accesskit_node().is_disabled(),
        "nothing to use while the pad is empty"
    );
    let pad = harness.get_by_label("Signature pad").rect();
    drag(
        harness,
        pad.left_center() + vec2(40.0, 10.0),
        pad.right_center() + vec2(-60.0, -30.0),
    );
    harness.get_by_label("Use this").click();
    wait_until(harness, "the pad to close", |h| {
        h.query_by_label("Signature pad").is_none()
    });
}

#[test]
fn a_drawn_signature_is_kept_for_the_next_start() {
    let dir = test_folder("folio-e2e-signers", "drawn");
    let settings = dir.join("settings.txt");
    let mut harness = start_with(Vec::new(), Some(settings.clone()));
    wait_until(&mut harness, "the signers to load", |h| h.state().signers().is_some());
    harness.state_mut().push_action(Action::OpenSigners);
    wait_for(&mut harness, "Add signer");
    assert!(
        harness.state().dialog_open(),
        "the window blocks the shortcuts behind it"
    );

    harness.get_by_label("Add signer").click();
    wait_for(&mut harness, "Signer name");
    harness.get_by_label("Signer name").type_text("Ann Lee");
    harness.run_steps(2);

    draw_signature(&mut harness);

    harness.get_by_label("Close").click();
    wait_until(&mut harness, "the window to close", |h| {
        h.query_by_label("Add signer").is_none()
    });
    assert!(!harness.state().dialog_open());
    // Closing Folio writes what is not written yet.
    drop(harness);

    let mut harness = start_with(Vec::new(), Some(settings));
    wait_until(&mut harness, "the signers to load", |h| h.state().signers().is_some());
    let signers = harness.state().signers().unwrap().clone();
    assert_eq!(signers.list.len(), 1);
    let signer = signers.default_signer().unwrap();
    assert_eq!(signer.name, "Ann Lee");
    assert!(signer.initials.is_none());
    let Some(Mark::Strokes(strokes)) = &signer.signature else {
        panic!("the drawn signature is kept: {:?}", signer.signature);
    };
    assert_eq!(strokes.lines.len(), 1, "one line was drawn");
    assert!(strokes.lines[0].len() >= 2);
    // The line runs about 340 points across and 40 down.
    assert!((4.0..12.0).contains(&strokes.aspect), "aspect {}", strokes.aspect);

    // Escape closes the window too.
    harness.state_mut().push_action(Action::OpenSigners);
    wait_for(&mut harness, "Signer name");
    harness.key_press(Key::Escape);
    wait_until(&mut harness, "the window to close", |h| {
        h.query_by_label("Signer name").is_none()
    });
}

#[test]
fn a_damaged_file_is_reported_and_kept() {
    let dir = test_folder("folio-e2e-signers", "damaged");
    let settings = dir.join("settings.txt");
    let file = dir.join("signers.json");
    std::fs::write(&file, b"{\"version\":1,\"default\":0,\"signers\":[{\"na").unwrap();
    let mut harness = start_with(Vec::new(), Some(settings));
    wait_until(&mut harness, "the signers to load", |h| h.state().signers().is_some());
    wait_until(&mut harness, "the problem to show", |h| {
        h.query_by_label_contains("Couldn't read your saved signatures.")
            .is_some()
    });
    assert!(harness.state().signers().unwrap().list.is_empty());
    drop(harness);
    let text = std::fs::read(&file).unwrap();
    assert!(text.ends_with(b"{\"na"), "the damaged file is left as it was");

    // A change keeps the file that could not be read under another name, as the problem
    // may have been brief and the file whole.
    let mut harness = start_with(Vec::new(), Some(dir.join("settings.txt")));
    wait_until(&mut harness, "the signers to load", |h| h.state().signers().is_some());
    harness.state_mut().push_action(Action::OpenSigners);
    wait_for(&mut harness, "Add signer");
    harness.get_by_label("Add signer").click();
    wait_for(&mut harness, "Signer name");
    drop(harness);
    let new = folio::signers::load(&file).unwrap().unwrap();
    assert_eq!(new.list.len(), 1, "the new list is written");
    let kept: Vec<Vec<u8>> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("signers-unreadable-"))
        .map(|entry| std::fs::read(entry.path()).unwrap())
        .collect();
    assert_eq!(kept, [text], "the file that could not be read is kept");
}

#[test]
fn deleting_a_signer_asks_first_and_keep_leaves_the_signer_as_it_was() {
    let dir = test_folder("folio-e2e-signers", "delete");
    let mut harness = start_with(Vec::new(), Some(dir.join("settings.txt")));
    wait_until(&mut harness, "the signers to load", |h| h.state().signers().is_some());
    harness.state_mut().push_action(Action::OpenSigners);
    wait_for(&mut harness, "Add signer");
    harness.get_by_label("Add signer").click();
    wait_for(&mut harness, "Signer name");
    harness.get_by_label("Signer name").type_text("Ann Lee");
    harness.run_steps(2);

    let question = "Delete Ann Lee? Their signature and initials will be gone.";
    harness.get_by_label("Delete signer").click();
    wait_for(&mut harness, question);
    assert_eq!(
        harness.state().signers().unwrap().list.len(),
        1,
        "nothing is deleted yet"
    );
    harness.get_by_label("Keep").click();
    wait_for(&mut harness, "Delete signer");
    assert!(harness.query_by_label(question).is_none());
    assert_eq!(
        harness.state().signers().unwrap().list.len(),
        1,
        "Keep leaves the signer"
    );

    harness.get_by_label("Delete signer").click();
    wait_for(&mut harness, question);
    harness.get_by_label("Delete").click();
    wait_until(&mut harness, "the signer to go", |h| {
        h.state().signers().unwrap().list.is_empty()
    });
    wait_for(&mut harness, "No signers yet");
}
