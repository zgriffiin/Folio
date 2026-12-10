//! End-to-end tests for the update check. A fake stands in for GitHub, so no test connects to
//! the internet or starts a setup.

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
use std::sync::mpsc::Sender;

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
    assert!(harness.query_by_label(WAITING).is_some(), "downloaded, now waiting");
    assert!(harness.query_by_label(DOWNLOADING).is_none());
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

const DOWNLOADING: &str = "Downloading the update…";
const WAITING: &str = "Waiting for Folio to close…";
const APP_PROMPT: &str = "Save changes before Folio updates?";
const OTHER_WINDOWS: &str = "Close your other Folio windows, then click Update now.";

/// Starts the app with `u.pdf` open and changed, the update check on, and a fake whose
/// download is held until the returned sender sends. Returns the path of the fake setup.
fn start_with_held_download(test: &str) -> (Harness<'static, App>, Arc<FakeUpdater>, PathBuf, Sender<()>) {
    let files = make_pdfs(test, &[("u.pdf", &[100.0, 150.0])]);
    let settings = files[0].with_file_name("settings.txt");
    std::fs::write(&settings, "update_check=on\n").unwrap();
    let setup = files[0].with_file_name("Folio-setup-99.0.0.exe");
    let (release, hold) = std::sync::mpsc::channel();
    let updater = Arc::new(FakeUpdater {
        found: Some(newer_release(false)),
        download: std::sync::Mutex::new(Some(Ok(setup.clone()))),
        hold_download: std::sync::Mutex::new(Some(hold)),
        ..FakeUpdater::default()
    });
    let mut harness = start_with_updater(files, Some(settings), updater.clone());
    wait_for(&mut harness, "u.pdf");
    harness.get_by_label("Page 1").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    wait_for(&mut harness, "u.pdf (unsaved changes)");
    (harness, updater, setup, release)
}

fn request_window_close(harness: &mut Harness<'_, App>) {
    harness
        .input_mut()
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
}

fn run_a_while(harness: &mut Harness<'_, App>) {
    for _ in 0..30 {
        harness.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A cancelled "Save as" for an untitled tab during "Save all" cancels the update too: the
/// downloaded setup is deleted and the notice offers the update again.
#[test]
fn cancelling_save_as_while_updating_cancels_the_update() {
    let files = make_pdfs("update-save-as", &[("s.pdf", &[100.0, 150.0])]);
    let settings = files[0].with_file_name("settings.txt");
    std::fs::write(&settings, "update_check=on\n").unwrap();
    let setup = files[0].with_file_name("Folio-setup-99.0.0.exe");
    let updater = fake(Some(newer_release(false)));
    *updater.download.lock().unwrap() = Some(Ok(setup.clone()));
    let mut harness = start_with_updater_and_dialog(files, Some(settings), updater.clone(), |_| None);
    wait_for(&mut harness, "s.pdf");
    harness.get_by_label("Page 1").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
    wait_for(&mut harness, "Close Untitled 2");

    wait_for(&mut harness, "Update now");
    harness.get_by_label("Update now").click();
    wait_for(&mut harness, APP_PROMPT);
    harness.get_by_label("Save all").click();
    wait_for(&mut harness, "Update now");
    assert_eq!(*updater.discarded.lock().unwrap(), vec![setup]);
    assert!(updater.installed.lock().unwrap().is_empty());
}

/// Clicking the close button during the download asks "before closing"; the notice says
/// "Folio updates" only once the setup is ready, and then that Folio waits to close.
#[test]
fn the_prompt_names_the_update_only_once_the_setup_is_ready() {
    let (mut harness, _updater, _setup, release) = start_with_held_download("update-title");
    wait_for(&mut harness, "Update now");
    harness.get_by_label("Update now").click();
    wait_for(&mut harness, DOWNLOADING);
    request_window_close(&mut harness);
    wait_for(&mut harness, "Don't save");
    assert!(harness.query_by_label("Save changes before closing?").is_some());
    assert!(harness.query_by_label(APP_PROMPT).is_none());

    release.send(()).unwrap();
    wait_for(&mut harness, APP_PROMPT);
    assert!(harness.query_by_label(WAITING).is_some());
    assert!(harness.query_by_label(DOWNLOADING).is_none());
}

/// "Cancel" in the notice stops a slow download: the result is ignored, its file is deleted,
/// and nothing installs.
#[test]
fn cancel_stops_a_download_that_is_still_running() {
    let files = make_pdfs("update-cancel", &[("c.pdf", &[100.0])]);
    let settings = files[0].with_file_name("settings.txt");
    std::fs::write(&settings, "update_check=on\n").unwrap();
    let setup = files[0].with_file_name("Folio-setup-99.0.0.exe");
    let (release, hold) = std::sync::mpsc::channel();
    let updater = Arc::new(FakeUpdater {
        found: Some(newer_release(false)),
        download: std::sync::Mutex::new(Some(Ok(setup.clone()))),
        hold_download: std::sync::Mutex::new(Some(hold)),
        ..FakeUpdater::default()
    });
    let mut harness = start_with_updater(files, Some(settings), updater.clone());
    wait_for(&mut harness, "Update now");
    harness.get_by_label("Update now").click();
    wait_for(&mut harness, DOWNLOADING);
    harness.get_by_label("Cancel download").click();
    wait_for(&mut harness, "Update now");
    assert!(harness.query_by_label(DOWNLOADING).is_none());

    release.send(()).unwrap();
    wait_until(&mut harness, "the late download to be deleted", |_| {
        !updater.discarded.lock().unwrap().is_empty()
    });
    run_a_while(&mut harness);
    assert_eq!(*updater.discarded.lock().unwrap(), vec![setup]);
    assert!(updater.installed.lock().unwrap().is_empty());
    assert!(harness.query_by_label("Update now").is_some());
}

/// A download that ends while "Save changes to <tab>?" is open waits: the question stays, and
/// the update's question follows once it is answered.
#[test]
fn a_finished_download_waits_for_an_open_tab_prompt() {
    let (mut harness, updater, setup, release) = start_with_held_download("update-tab-prompt");
    wait_for(&mut harness, "Update now");
    harness.get_by_label("Update now").click();
    wait_for(&mut harness, DOWNLOADING);
    harness.get_by_label("Close u.pdf").click();
    wait_for(&mut harness, "Save changes to u.pdf?");

    release.send(()).unwrap();
    run_a_while(&mut harness);
    assert!(harness.query_by_label("Save changes to u.pdf?").is_some());
    assert!(harness.query_by_label(APP_PROMPT).is_none());

    harness.get_by_label("Cancel").click();
    wait_for(&mut harness, APP_PROMPT);
    harness.get_by_label("Cancel").click();
    wait_for(&mut harness, "Update now");
    assert_eq!(*updater.discarded.lock().unwrap(), vec![setup]);
    assert!(updater.installed.lock().unwrap().is_empty());
}

/// Another Folio window would be closed by the setup, so nothing is downloaded until it is
/// closed; then "Update now" works again.
#[test]
fn other_folio_windows_must_be_closed_before_the_update() {
    let setup = std::env::temp_dir().join("Folio-setup-99.0.0.exe");
    let updater = fake(Some(newer_release(false)));
    *updater.download.lock().unwrap() = Some(Ok(setup.clone()));
    updater.other_windows.store(true, Ordering::SeqCst);
    let mut harness = start_with_updater(Vec::new(), Some(checking_on("other-windows")), updater.clone());
    wait_for(&mut harness, "Update now");
    harness.get_by_label("Update now").click();
    wait_for(&mut harness, OTHER_WINDOWS);
    assert!(harness.query_by_label("Update now").is_some());
    assert_eq!(updater.downloads.load(Ordering::SeqCst), 0);

    updater.other_windows.store(false, Ordering::SeqCst);
    harness.get_by_label("Update now").click();
    wait_until(&mut harness, "the setup to start", |_| {
        !updater.installed.lock().unwrap().is_empty()
    });
    assert_eq!(updater.downloads.load(Ordering::SeqCst), 1);
    assert_eq!(*updater.installed.lock().unwrap(), vec![(setup, true)]);
}

/// A window opened while the save question is up is found before the setup starts: the setup
/// would close it, unsaved changes and all.
#[test]
fn a_window_opened_during_the_save_question_stops_the_setup() {
    let files = make_pdfs("update-late-window", &[("u.pdf", &[100.0, 150.0])]);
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
    wait_for(&mut harness, "Don't save");

    updater.other_windows.store(true, Ordering::SeqCst);
    harness.get_by_label("Don't save").click();
    wait_for(&mut harness, OTHER_WINDOWS);
    assert!(updater.installed.lock().unwrap().is_empty());
    assert_eq!(*updater.discarded.lock().unwrap(), vec![setup]);
    assert!(harness.query_by_label("Update now").is_some());
}

/// Folio makes no network connection unless the user turned on the update check, and the
/// default is off: start-up asks for no check, and no notice appears.
#[test]
fn with_default_settings_start_up_asks_for_no_update_check() {
    let updater = fake(Some(newer_release(false)));
    let files = make_pdfs("no-update-check", &[("n.pdf", &[100.0])]);
    // No settings file there yet: the defaults.
    let settings = files[0].with_file_name("settings.txt");
    let mut harness = start_with_updater(files, Some(settings), updater.clone());
    wait_for(&mut harness, "n.pdf");
    run_a_while(&mut harness);
    assert_eq!(updater.checks.load(Ordering::SeqCst), 0);
    assert!(harness.query_by_label_contains("is available").is_none());
}
