//! End-to-end tests for the settings file shared by Folio windows (the tab position itself is
//! covered in `app.rs`). Settings are kept in a temporary folder, never in the user's own.

mod common;

use common::*;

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
    let dir = test_folder("folio-e2e-settings", "two-windows");
    let settings = dir.join("settings.txt");
    let files = make_pdfs("two-windows", &[("c.pdf", &[100.0])]);
    let mut window_a = start_with(Vec::new(), Some(settings.clone()));
    let mut window_b = start_with(Vec::new(), Some(settings.clone()));
    wait_for(&mut window_a, "Open PDF…");
    wait_for(&mut window_b, "Open PDF…");

    choose_setting(&mut window_b, "Tabs on the right");
    settings_text_when(&settings, "the tab position", |t| t.contains("tabs=right"));
    window_a.state_mut().open(files);
    wait_for(&mut window_a, "Close c.pdf");

    let text = settings_text_when(&settings, "the recent file", |t| t.contains("c.pdf"));
    assert!(
        text.contains("tabs=right"),
        "window A undid window B's change: {text:?}"
    );
}
