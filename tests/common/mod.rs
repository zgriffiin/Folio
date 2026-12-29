//! Helpers shared by the end-to-end tests: test PDFs, starting the app, and pointer input.
#![allow(dead_code)] // Each test file uses some of them.

pub mod fake_print;
pub mod form;
pub mod marking;
pub mod process;
pub mod raw_pdf;

use egui::{Event, Key, Modifiers, OutputCommand, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::App;
use folio::engine::{Library, PageSize};
use folio::update::{Download, Found, Setup, Updater};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A folder deleted when the test's thread ends, so tests leave nothing in the temporary
/// folder. Each test runs on its own thread.
struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

thread_local! {
    static FOLDERS: RefCell<Vec<Cleanup>> = const { RefCell::new(Vec::new()) };
}

/// A new folder in the temporary folder for the files of one test, named `prefix`, the process
/// and `test`. It is deleted when the test ends, so drop the app first.
pub fn test_folder(prefix: &str, test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    FOLDERS.with(|folders| folders.borrow_mut().push(Cleanup(dir.clone())));
    dir
}

fn test_dir(test: &str) -> PathBuf {
    test_folder("folio-e2e", test)
}

/// Writes PDFs of blank pages, one file per list of page widths.
pub fn make_pdfs(test: &str, files: &[(&str, &[f32])]) -> Vec<PathBuf> {
    let dir = test_dir(test);
    let lib = Library::new().unwrap();
    files
        .iter()
        .map(|(name, widths)| {
            let sizes: Vec<PageSize> = widths.iter().map(|&width| PageSize { width, height: 200.0 }).collect();
            let path = dir.join(name);
            std::fs::write(&path, lib.blank_pdf(&sizes).unwrap()).unwrap();
            path
        })
        .collect()
}

/// Writes one PDF whose pages have the given `(width, height)` sizes.
pub fn make_sized_pdf(test: &str, name: &str, pages: &[(f32, f32)]) -> PathBuf {
    let sizes: Vec<PageSize> = pages
        .iter()
        .map(|&(width, height)| PageSize { width, height })
        .collect();
    let path = test_dir(test).join(name);
    std::fs::write(&path, Library::new().unwrap().blank_pdf(&sizes).unwrap()).unwrap();
    path
}

/// Writes a PDF with text: one page of `size` per list of `(x, y, font size, text)` items.
pub fn make_text_pdf(test: &str, size: PageSize, pages: &[&[(f32, f32, f32, &str)]]) -> PathBuf {
    let path = test_dir(test).join("text.pdf");
    let lib = Library::new().unwrap();
    std::fs::write(&path, lib.text_pdf(size, 0, pages).unwrap()).unwrap();
    path
}

pub fn widths_on_disk(path: &Path) -> Vec<f32> {
    sizes_on_disk(path).into_iter().map(|(width, _)| width).collect()
}

/// The `(width, height)` of each page in a saved file, as PDFium shows it (turns included).
pub fn sizes_on_disk(path: &Path) -> Vec<(f32, f32)> {
    let mut lib = Library::new().unwrap();
    lib.open(path)
        .unwrap()
        .sizes
        .iter()
        .map(|s| (s.width, s.height))
        .collect()
}

pub const WIDTH: f32 = 1100.0;

/// Starts the app with settings kept in `settings`, or in memory only, never the user's own file.
pub fn start_with(files: Vec<PathBuf>, settings: Option<PathBuf>) -> Harness<'static, App> {
    // Frames 1/30 s apart, so two clicks in successive frames are a double click.
    Harness::builder()
        .with_size([WIDTH, 800.0])
        .with_step_dt(1.0 / 30.0)
        .build_eframe(move |cc| App::with_settings(cc, files, settings).unwrap())
}

/// Opens Settings, chooses where the tabs go (`"Tabs on top"` or `"Tabs on the right"`), and
/// closes Settings again.
pub fn choose_setting(harness: &mut Harness<'_, App>, choice: &str) {
    harness.get_by_label("Open settings").click();
    wait_for(harness, choice);
    harness.get_by_label(choice).click();
    harness.run_steps(3);
    harness.get_by_label("Close").click();
    wait_until(harness, "Settings to close", |h| h.query_by_label(choice).is_none());
}

pub fn start(files: Vec<PathBuf>) -> Harness<'static, App> {
    start_with(files, None)
}

/// Asks to close the window, as its close button does.
pub fn request_window_close(harness: &mut Harness<'_, App>) {
    harness
        .input_mut()
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
}

/// True when the last frame told the window to close.
pub fn close_sent(harness: &Harness<'_, App>) -> bool {
    harness.output().viewport_output[&egui::ViewportId::ROOT]
        .commands
        .iter()
        .any(|command| matches!(command, egui::ViewportCommand::Close))
}

/// Stands in for GitHub in the update check: it never connects, finds `found`, and records
/// what Folio asked of it.
#[derive(Default)]
pub struct FakeUpdater {
    pub found: Option<Found>,
    /// Checks are held here until the test sends on this channel, when it is set.
    pub hold: Mutex<Option<Receiver<()>>>,
    /// What `download` returns.
    pub download: Mutex<Option<Result<PathBuf, String>>>,
    /// A download is held here until the test sends on this channel, when it is set.
    pub hold_download: Mutex<Option<Receiver<()>>>,
    /// Whether another Folio window is open.
    pub other_windows: AtomicBool,
    pub checks: AtomicUsize,
    pub downloads: AtomicUsize,
    pub opened: Mutex<Vec<String>>,
    /// The setups started, and whether for all users.
    pub installed: Mutex<Vec<(PathBuf, bool)>>,
    pub discarded: Mutex<Vec<PathBuf>>,
}

impl Updater for FakeUpdater {
    fn check(&self) -> Option<Found> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        if let Some(hold) = self.hold.lock().unwrap().take() {
            let _ = hold.recv();
        }
        self.found.clone()
    }

    fn other_windows(&self) -> bool {
        self.other_windows.load(Ordering::SeqCst)
    }

    fn download(&self, _: &Setup) -> Result<Download, String> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        if let Some(hold) = self.hold_download.lock().unwrap().take() {
            let _ = hold.recv();
        }
        let result = self
            .download
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| Err("no network in tests".into()));
        result.map(|path| Download { path, sha256: [0; 32] })
    }

    fn install(&self, setup: &Setup, download: &Download) -> Result<(), String> {
        self.installed
            .lock()
            .unwrap()
            .push((download.path.clone(), setup.all_users));
        Ok(())
    }

    fn discard(&self, path: &Path) {
        self.discarded.lock().unwrap().push(path.to_path_buf());
    }

    fn open_page(&self, url: &str) {
        self.opened.lock().unwrap().push(url.to_owned());
    }
}

/// A release newer than any build, with a setup unless `zip`.
pub fn newer_release(zip: bool) -> Found {
    let download = "https://github.com/zgriffiin/Folio/releases/download/v99.0.0/";
    Found {
        version: "99.0.0".into(),
        page: "https://github.com/zgriffiin/Folio/releases/tag/v99.0.0".into(),
        setup: (!zip).then(|| Setup {
            name: "Folio-setup-99.0.0.exe".into(),
            url: format!("{download}Folio-setup-99.0.0.exe"),
            sums_url: format!("{download}SHA256SUMS.txt"),
            sig_url: format!("{download}SHA256SUMS.txt.minisig"),
            all_users: true,
        }),
    }
}

/// Starts the app with `updater` for the update check.
pub fn start_with_updater(
    files: Vec<PathBuf>,
    settings: Option<PathBuf>,
    updater: Arc<FakeUpdater>,
) -> Harness<'static, App> {
    start_with_updater_and_dialog(files, settings, updater, |_| None)
}

/// Like `start_with_updater`, with `dialog` in place of the Save As window.
pub fn start_with_updater_and_dialog(
    files: Vec<PathBuf>,
    settings: Option<PathBuf>,
    updater: Arc<FakeUpdater>,
    dialog: fn(&folio::app::Tab) -> Option<PathBuf>,
) -> Harness<'static, App> {
    Harness::builder()
        .with_size([WIDTH, 800.0])
        .with_step_dt(1.0 / 30.0)
        .build_eframe(move |cc| {
            App::with_updater(cc, files, settings, updater)
                .unwrap()
                .with_save_dialog(dialog)
        })
}

/// Steps the app until `done` is true; the PDF worker runs on its own thread.
pub fn wait_until(harness: &mut Harness<'_, App>, what: &str, done: impl Fn(&Harness<'_, App>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(harness) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; on screen: {:?}",
            labels(harness)
        );
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    harness.run_steps(2);
}

/// The labels on screen, so a test that times out shows what it saw instead.
fn labels(harness: &Harness<'_, App>) -> Vec<String> {
    harness
        .root()
        .children_recursive()
        .filter_map(|node| node.accesskit_node().label())
        .filter(|label| !label.is_empty())
        .collect()
}

pub fn wait_for(harness: &mut Harness<'_, App>, label: &str) {
    wait_until(harness, label, |h| h.query_by_label(label).is_some());
}

pub fn center(harness: &Harness<'_, App>, label: &str) -> Pos2 {
    harness.get_by_label(label).rect().center()
}

/// Presses on `from`, moves in steps to `to`, and releases there.
pub fn drag(harness: &mut Harness<'_, App>, from: Pos2, to: Pos2) {
    harness.hover_at(from);
    harness.step();
    harness.drag_at(from);
    harness.step();
    for i in 1..=10 {
        harness.hover_at(from + (to - from) * (i as f32 / 10.0));
        harness.step();
    }
    harness.drop_at(to);
    harness.run_steps(3);
}

/// The screen position of a point on page `page`, in points from its top-left corner.
pub fn at(harness: &Harness<'_, App>, page: usize, x: f32, y: f32) -> Pos2 {
    let rect = harness.get_by_label(&format!("Viewer page {page}")).rect();
    rect.min + vec2(x, y) * (rect.width() / 612.0)
}

/// Presses or releases a pointer button at `pos`, with the keys in `modifiers` held, and steps.
pub fn button_with(harness: &mut Harness<'_, App>, pos: Pos2, button: PointerButton, pressed: bool, keys: Modifiers) {
    harness.event_modifiers(
        Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: keys,
        },
        keys,
    );
    harness.step();
}

pub fn button(harness: &mut Harness<'_, App>, pos: Pos2, button: PointerButton, pressed: bool) {
    button_with(harness, pos, button, pressed, Modifiers::NONE);
}

/// Presses Ctrl+C, as the window reports it, and returns what was copied.
pub fn copy(harness: &mut Harness<'_, App>) -> Option<String> {
    harness.event(Event::Copy);
    copied(harness)
}

/// Steps until Folio copies text, and returns it; `None` when it copies nothing for 5 seconds.
pub fn copied(harness: &mut Harness<'_, App>) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        harness.step();
        let text = harness.output().platform_output.commands.iter().find_map(|c| match c {
            OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        });
        if text.is_some() {
            return text;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

/// Opens the search box if it is closed, and replaces what is in it with `phrase`.
pub fn search_for(harness: &mut Harness<'_, App>, phrase: &str) {
    if harness.query_by_label("Search").is_none() {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::F);
        harness.run_steps(2);
    }
    harness.get_by_label("Search").click();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.get_by_label("Search").type_text(phrase);
    harness.run_steps(2);
}

/// Presses Enter, or Shift+Enter, in the search box.
pub fn enter(harness: &mut Harness<'_, App>, shift: bool) {
    let modifiers = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
    harness.key_press_modifiers(modifiers, Key::Enter);
    harness.run_steps(2);
}
