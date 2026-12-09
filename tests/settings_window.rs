//! End-to-end tests for the Settings window: the Claude API key (the tab position is covered
//! in `app.rs`). Keys are kept in a temporary folder, never in the user's own.

mod common;

use common::*;
use egui_kittest::kittest::Queryable;
use folio::api_key::ApiKey;
use std::path::PathBuf;

const KEY: &str = "sk-ant-test-0000wxyz";

fn key_folder(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("folio-e2e-key-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn the_api_key_is_saved_encrypted_shown_by_its_last_four_characters_and_removed() {
    let dir = key_folder("save");
    let (key_file, settings) = (dir.join("api-key.bin"), dir.join("settings.txt"));
    // Settings opens from the start screen too, before any file is open.
    let mut harness = start_with_key(Vec::new(), Some(settings.clone()), key_file.clone());
    harness.get_by_label("Open settings").click();
    wait_for(&mut harness, "API key");

    // Saving with nothing typed says what to do.
    harness.get_by_label("Save key").click();
    wait_for(&mut harness, "Paste your API key first.");

    // Typing goes to the focused box, so click it first.
    harness.get_by_label("API key").click();
    harness.run_steps(2);
    harness.get_by_label("API key").type_text(KEY);
    harness.run_steps(2);
    harness.get_by_label("Save key").click();
    wait_for(&mut harness, "Key saved, ending in wxyz");
    assert!(harness.query_by_label("Save key").is_none(), "the box is gone");
    assert!(
        harness.query_by_label_contains("sk-ant").is_none(),
        "the key is not shown"
    );
    assert!(
        harness.query_by_label_contains("0000").is_none(),
        "only the last four show"
    );

    // The key file holds no readable key; the settings file never sees it.
    let on_disk = std::fs::read(&key_file).unwrap();
    assert!(!contains(&on_disk, "0000wxyz") && !contains(&on_disk, "sk-ant"));
    if let Ok(text) = std::fs::read(&settings) {
        assert!(!contains(&text, "wxyz"));
    }
    // Code that calls the API can load the key.
    let loaded = harness.state().load_api_key().unwrap();
    assert_eq!(loaded, Some(ApiKey::new(KEY).unwrap()));

    // A new run shows the saved key's ending when Settings opens.
    drop(harness);
    let mut harness = start_with_key(Vec::new(), Some(settings), key_file.clone());
    harness.get_by_label("Open settings").click();
    wait_for(&mut harness, "Key saved, ending in wxyz");

    // Remove deletes the file and brings the box back.
    harness.get_by_label("Remove").click();
    wait_for(&mut harness, "Save key");
    assert!(!key_file.exists());
    assert!(harness.state().load_api_key().unwrap().is_none());
}

/// Reads the settings file until `done` accepts it; the app writes it on a background thread.
fn settings_text_when(path: &std::path::Path, what: &str, done: impl Fn(&str) -> bool) -> String {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        if done(&text) {
            return text;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}: {text:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Two Folio windows share one settings file; a change in one must not undo a change in the
/// other, even though each read the file when it started.
#[test]
fn two_windows_keep_each_others_settings() {
    let dir = key_folder("two-windows");
    let settings = dir.join("settings.txt");
    let files = make_pdfs("two-windows", &[("c.pdf", &[100.0])]);
    let mut window_a = start_with(Vec::new(), Some(settings.clone()));
    let mut window_b = start_with(Vec::new(), Some(settings.clone()));
    wait_for(&mut window_a, "Open PDF…");
    wait_for(&mut window_b, "Open PDF…");

    choose_tabs(&mut window_b, "Tabs on the right");
    settings_text_when(&settings, "the tab position", |t| t.contains("tabs=right"));
    window_a.state_mut().open(files);
    wait_for(&mut window_a, "Close c.pdf");

    let text = settings_text_when(&settings, "the recent file", |t| t.contains("c.pdf"));
    assert!(
        text.contains("tabs=right"),
        "window A undid window B's change: {text:?}"
    );
}
