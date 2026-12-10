//! End-to-end tests for the update check. A fake stands in for GitHub, so no test connects to
//! the internet or starts a setup. That start-up with the default settings asks for no check
//! is in `app.rs`.

mod common;

use common::*;
use egui::accesskit::Toggled;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::App;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

const SETTING: &str = "Check for updates when Folio starts";
const HEADING: &str = "Folio 99.0.0 is available";

/// A settings file with the update check on.
fn checking_on(test: &str) -> PathBuf {
    let settings = test_folder("folio-e2e-update", test).join("settings.txt");
    std::fs::write(&settings, "update_check=on\n").unwrap();
    settings
}

fn fake(found: Option<folio::update::Found>) -> Arc<FakeUpdater> {
    Arc::new(FakeUpdater {
        found,
        ..FakeUpdater::default()
    })
}

fn wait_for_file(path: &std::path::Path, text: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !std::fs::read_to_string(path).unwrap_or_default().contains(text) {
        assert!(std::time::Instant::now() < deadline, "the settings never held {text}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn setting_on(harness: &Harness<'_, App>) -> bool {
    harness.get_by_label(SETTING).accesskit_node().toggled() == Some(Toggled::True)
}

#[test]
fn the_update_check_is_off_until_turned_on_and_stays_on() {
    let settings = test_folder("folio-e2e-update", "toggle").join("settings.txt");
    let updater = fake(Some(newer_release(false)));
    let mut harness = start_with_updater(Vec::new(), Some(settings.clone()), updater.clone());
    harness.get_by_label("Open settings").click();
    wait_for(&mut harness, SETTING);
    assert!(!setting_on(&harness), "off by default");
    harness.get_by_label(SETTING).click();
    harness.run_steps(3);
    assert!(setting_on(&harness));
    wait_for_file(&settings, "update_check=on");
    assert_eq!(
        updater.checks.load(Ordering::SeqCst),
        0,
        "the check waits for the next start"
    );

    // The next start checks, and the setting can be turned off again.
    drop(harness);
    let updater = fake(Some(newer_release(false)));
    let mut harness = start_with_updater(Vec::new(), Some(settings.clone()), updater.clone());
    wait_for(&mut harness, HEADING);
    assert_eq!(updater.checks.load(Ordering::SeqCst), 1);
    harness.get_by_label("Open settings").click();
    wait_for(&mut harness, SETTING);
    assert!(setting_on(&harness), "still on");
    harness.get_by_label(SETTING).click();
    harness.run_steps(3);
    wait_for_file(&settings, "update_check=off");
}

#[test]
fn a_newer_version_shows_a_notice_that_can_be_dismissed() {
    let updater = fake(Some(newer_release(false)));
    let mut harness = start_with_updater(Vec::new(), Some(checking_on("notice")), updater.clone());
    wait_for(&mut harness, HEADING);
    assert!(harness.query_by_label("Update now").is_some());

    harness.get_by_label("What's new").click();
    harness.run_steps(2);
    assert_eq!(*updater.opened.lock().unwrap(), vec![newer_release(false).page]);

    harness.get_by_label("Not now").click();
    wait_until(&mut harness, "the notice to close", |h| {
        h.query_by_label(HEADING).is_none()
    });
    assert!(updater.installed.lock().unwrap().is_empty());
}

#[test]
fn a_copy_from_the_zip_links_to_the_release_page() {
    let updater = fake(Some(newer_release(true)));
    let mut harness = start_with_updater(Vec::new(), Some(checking_on("zip")), updater.clone());
    wait_for(&mut harness, HEADING);
    assert!(
        harness.query_by_label("Update now").is_none(),
        "no setup can update a zip copy"
    );
    harness.get_by_label("Download it from the release page").click();
    harness.run_steps(2);
    assert_eq!(*updater.opened.lock().unwrap(), vec![newer_release(true).page]);
}

/// Turning the check off stops network use; a check already running may finish, but what it
/// found is not shown.
#[test]
fn a_check_that_ends_after_the_setting_is_turned_off_is_ignored() {
    let (release, hold) = std::sync::mpsc::channel();
    let updater = Arc::new(FakeUpdater {
        found: Some(newer_release(false)),
        hold: std::sync::Mutex::new(Some(hold)),
        ..FakeUpdater::default()
    });
    let mut harness = start_with_updater(Vec::new(), Some(checking_on("late")), updater.clone());
    wait_until(&mut harness, "the check to start", |_| {
        updater.checks.load(Ordering::SeqCst) == 1
    });
    harness.get_by_label("Open settings").click();
    wait_for(&mut harness, SETTING);
    harness.get_by_label(SETTING).click();
    harness.run_steps(3);
    release.send(()).unwrap();
    for _ in 0..30 {
        harness.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(harness.query_by_label(HEADING).is_none());
}

/// "Update now" closes Folio as its close button does: unsaved changes are asked about first,
/// and cancelling keeps Folio open and the setup unstarted.
#[test]
fn update_now_asks_about_unsaved_changes_before_starting_the_setup() {
    let files = make_pdfs("update-now", &[("u.pdf", &[100.0, 150.0])]);
    let settings = files[0].with_file_name("settings.txt");
    std::fs::write(&settings, "update_check=on\n").unwrap();
    let setup = files[0].with_file_name("Folio-setup-99.0.0.exe");
    let updater = fake(Some(newer_release(false)));
    *updater.download.lock().unwrap() = Some(Ok(setup.clone()));
    let mut harness = start_with_updater(files, Some(settings), updater.clone());
    wait_for(&mut harness, "u.pdf");
    harness.get_by_label("Page 1").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    wait_for(&mut harness, "u.pdf (unsaved changes)");

    wait_for(&mut harness, "Update now");
    harness.get_by_label("Update now").click();
    wait_for(&mut harness, "Save changes before Folio updates?");
    harness.get_by_label("Cancel").click();
    wait_for(&mut harness, "Update now");
    assert!(updater.installed.lock().unwrap().is_empty());
    assert_eq!(*updater.discarded.lock().unwrap(), vec![setup.clone()]);

    harness.get_by_label("Update now").click();
    wait_for(&mut harness, "Don't save");
    harness.get_by_label("Don't save").click();
    wait_until(&mut harness, "the setup to start", |_| {
        !updater.installed.lock().unwrap().is_empty()
    });
    assert_eq!(*updater.installed.lock().unwrap(), vec![(setup, true)]);
}
