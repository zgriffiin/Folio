//! End-to-end tests for printing. A fake print dialog and a fake printer stand in for the
//! Windows ones, so no dialog opens and nothing reaches a printer.

mod common;

use common::*;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::App;
use folio::doc::PageRef;
use folio::engine::Library;
use folio::print::{Choice, Dialog, NotStarted, Printer, Request, Which};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::Duration;

/// What the fake printer did: "begin", each page, "finish" or "abort".
#[derive(Default)]
struct Record {
    pages: Vec<PageRef>,
    calls: Vec<&'static str>,
    /// The thread of the "begin" call and of each page.
    begin_thread: Option<ThreadId>,
    page_threads: Vec<ThreadId>,
}

/// Answers "print all pages" to the fake dialog, or cancels it when `print` is false.
struct FakeDialog {
    asked: Arc<AtomicUsize>,
    print: bool,
    record: Arc<Mutex<Record>>,
    /// The printer prints a page only when it gets a permit, so a test can watch the job run.
    permits: Option<Receiver<()>>,
    refuse: Option<NotStarted>,
}

impl Dialog for FakeDialog {
    fn ask(&mut self, _request: &Request) -> Result<Option<Choice>, String> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        if !self.print {
            return Ok(None);
        }
        let printer = FakePrinter {
            record: self.record.clone(),
            permits: self.permits.take(),
            refuse: self.refuse.take(),
        };
        Ok(Some(Choice {
            which: Which::All,
            copies: 1,
            collate: true,
            printer: Box::new(printer),
        }))
    }
}

struct FakePrinter {
    record: Arc<Mutex<Record>>,
    permits: Option<Receiver<()>>,
    /// Why the job does not start, when it does not.
    refuse: Option<NotStarted>,
}

impl FakePrinter {
    fn call(&self, name: &'static str) {
        self.record.lock().unwrap().calls.push(name);
    }
}

impl Printer for FakePrinter {
    fn begin(&mut self, _name: &str) -> Result<(), NotStarted> {
        self.call("begin");
        self.record.lock().unwrap().begin_thread = Some(std::thread::current().id());
        self.refuse.take().map_or(Ok(()), Err)
    }

    fn prepare(&mut self, _library: &Library) {}

    fn page(&mut self, _library: &Library, page: PageRef) -> Result<(), String> {
        if let Some(permits) = &self.permits {
            permits
                .recv_timeout(Duration::from_secs(10))
                .map_err(|e| e.to_string())?;
        }
        let mut record = self.record.lock().unwrap();
        record.pages.push(page);
        record.page_threads.push(std::thread::current().id());
        Ok(())
    }

    fn finish(&mut self) -> Result<(), String> {
        self.call("finish");
        Ok(())
    }

    fn abort(&mut self) {
        self.call("abort");
    }
}

struct Fake {
    asked: Arc<AtomicUsize>,
    record: Arc<Mutex<Record>>,
    permits: Sender<()>,
}

/// Puts a fake dialog into the app. With `print`, it prints all pages, one page per permit.
fn fake(harness: &mut Harness<'_, App>, print: bool) -> Fake {
    install(harness, print, None)
}

/// Like `fake` that prints, but the printer refuses to start the job.
fn fake_refusing(harness: &mut Harness<'_, App>, why: NotStarted) -> Fake {
    install(harness, true, Some(why))
}

fn install(harness: &mut Harness<'_, App>, print: bool, refuse: Option<NotStarted>) -> Fake {
    let (permits, receiver) = channel();
    let fake = Fake {
        asked: Arc::default(),
        record: Arc::default(),
        permits,
    };
    harness.state_mut().set_print_dialog(Box::new(FakeDialog {
        asked: fake.asked.clone(),
        print,
        record: fake.record.clone(),
        permits: Some(receiver),
        refuse,
    }));
    fake
}

const PRINT: &str = "Print (Ctrl+P)";

fn print_button_enabled(harness: &Harness<'_, App>) -> bool {
    !harness.get_by_label(PRINT).accesskit_node().is_disabled()
}

#[test]
fn ctrl_p_and_the_print_button_open_the_print_dialog_only_with_a_document() {
    let mut harness = start(vec![]);
    let start_screen = fake(&mut harness, false);
    harness.run_steps(3);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::P);
    harness.run_steps(3);
    assert!(
        harness.query_by_label(PRINT).is_none(),
        "no print button on the start screen"
    );
    assert_eq!(start_screen.asked.load(Ordering::Relaxed), 0, "Ctrl+P did nothing");

    let files = make_pdfs("print-ask", &[("p.pdf", &[100.0, 110.0])]);
    let mut harness = start(files);
    let fake = fake(&mut harness, false);
    wait_for(&mut harness, "p.pdf");
    assert!(print_button_enabled(&harness));
    harness.key_press_modifiers(Modifiers::COMMAND, Key::P);
    harness.run_steps(2);
    assert_eq!(fake.asked.load(Ordering::Relaxed), 1, "Ctrl+P asks");
    harness.get_by_label(PRINT).click();
    harness.run_steps(2);
    assert_eq!(fake.asked.load(Ordering::Relaxed), 2, "the button asks");
    assert!(
        fake.record.lock().unwrap().calls.is_empty(),
        "a cancelled dialog prints nothing"
    );
}

#[test]
fn a_running_print_shows_progress_and_cancel_stops_it() {
    let files = make_pdfs("print-cancel", &[("q.pdf", &[100.0, 110.0, 120.0])]);
    let mut harness = start(files);
    let fake = fake(&mut harness, true);
    wait_for(&mut harness, "q.pdf");

    harness.key_press_modifiers(Modifiers::COMMAND, Key::P);
    wait_for(&mut harness, "Printing page 1 of 3");
    assert!(!print_button_enabled(&harness), "one print at a time");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::P);
    harness.run_steps(2);
    assert_eq!(
        fake.asked.load(Ordering::Relaxed),
        1,
        "Ctrl+P waits for the running print"
    );

    fake.permits.send(()).unwrap();
    wait_for(&mut harness, "Printing page 2 of 3");
    harness.get_by_label("Cancel printing").click();
    harness.run_steps(2);
    fake.permits.send(()).unwrap();
    wait_for(&mut harness, "Printing was cancelled.");

    let record = fake.record.lock().unwrap();
    assert_eq!(record.pages.len(), 2, "no page after the cancel");
    assert_eq!(record.calls, ["begin", "abort"]);
    drop(record);
    assert!(print_button_enabled(&harness));
}

/// Some drivers open a "Save Print Output As" box when the job starts. That box must not block
/// the worker, which draws the pages: the job starts on the window's thread and only the
/// pages are printed on the worker.
#[test]
fn the_job_starts_on_the_window_thread_and_its_pages_print_on_the_worker() {
    let files = make_pdfs("print-thread", &[("w.pdf", &[100.0, 110.0])]);
    let mut harness = start(files);
    let fake = fake(&mut harness, true);
    wait_for(&mut harness, "w.pdf");
    harness.get_by_label(PRINT).click();
    wait_for(&mut harness, "Printing page 1 of 2");
    for _ in 0..2 {
        fake.permits.send(()).unwrap();
    }
    wait_for(&mut harness, "Sent w.pdf to the printer.");

    let record = fake.record.lock().unwrap();
    let ui = std::thread::current().id();
    assert_eq!(record.begin_thread, Some(ui), "the job starts on the window's thread");
    assert_eq!(record.page_threads.len(), 2);
    assert!(
        record.page_threads.iter().all(|&t| t != ui),
        "the pages print on the worker"
    );
}

/// A driver's "Save Print Output As" box that the user cancels is no error; a printer that
/// does not take the job is. Either way nothing prints and the print button works again.
#[test]
fn a_job_that_does_not_start_prints_nothing_and_says_why() {
    let files = make_pdfs("print-refused", &[("r.pdf", &[100.0])]);
    let mut harness = start(files);
    wait_for(&mut harness, "r.pdf");
    let cases = [
        (NotStarted::Cancelled, "Printing was cancelled."),
        (
            NotStarted::Failed("The printer did not accept the job.".into()),
            "Could not print r.pdf. The printer did not accept the job.",
        ),
    ];
    for (why, message) in cases {
        let fake = fake_refusing(&mut harness, why);
        harness.get_by_label(PRINT).click();
        wait_for(&mut harness, message);
        assert_eq!(fake.record.lock().unwrap().calls, ["begin"], "{message}");
        assert!(harness.query_by_label_contains("Printing page").is_none(), "{message}");
        assert!(print_button_enabled(&harness), "{message}");
    }
}

/// Asks the window to close, as the close button does.
fn request_close(harness: &mut Harness<'_, App>) {
    harness
        .input_mut()
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
}

/// True when the last frame told the window to close.
fn close_sent(harness: &Harness<'_, App>) -> bool {
    harness.output().viewport_output[&egui::ViewportId::ROOT]
        .commands
        .iter()
        .any(|command| matches!(command, egui::ViewportCommand::Close))
}

#[test]
fn closing_the_window_waits_for_a_running_print() {
    let files = make_pdfs("print-close", &[("c.pdf", &[100.0, 110.0])]);
    let mut harness = start(files);
    let fake = fake(&mut harness, true);
    wait_for(&mut harness, "c.pdf");
    harness.get_by_label(PRINT).click();
    wait_for(&mut harness, "Printing page 1 of 2");

    request_close(&mut harness);
    wait_for(&mut harness, "Finishing printing before closing…");
    for _ in 0..5 {
        harness.step();
        assert!(!close_sent(&harness), "the window closed in the middle of the print");
    }

    for _ in 0..2 {
        fake.permits.send(()).unwrap();
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !close_sent(&harness) {
        assert!(std::time::Instant::now() < deadline, "the window did not close");
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    let record = fake.record.lock().unwrap();
    assert_eq!(record.pages.len(), 2, "the whole job was printed");
    assert_eq!(record.calls, ["begin", "finish"]);
}

fn pages(harness: &Harness<'_, App>) -> Vec<PageRef> {
    harness.state().tab().unwrap().doc.pages().to_vec()
}

fn select(harness: &mut Harness<'_, App>, label: &str) {
    harness.get_by_label(label).click();
    harness.run_steps(2);
}

/// Turns page 1 and deletes page 3 of a three-page document, without saving.
fn turn_and_delete(harness: &mut Harness<'_, App>) -> Vec<PageRef> {
    select(harness, "Page 1");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    wait_for(harness, "t.pdf (unsaved changes)");
    select(harness, "Page 3");
    harness.key_press(Key::Delete);
    wait_until(harness, "the delete", |h| h.query_by_label("Page 3").is_none());
    let edited = pages(harness);
    assert_eq!(edited.len(), 2);
    assert_eq!(edited[0].turns, 1);
    edited
}

/// Undoes `count` edits.
fn undo(harness: &mut Harness<'_, App>, count: usize) {
    for _ in 0..count {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        harness.run_steps(2);
    }
}

#[test]
fn printing_unsaved_edits_prints_them_and_changes_nothing() {
    let files = make_pdfs("print-edits", &[("t.pdf", &[100.0, 110.0, 120.0])]);
    let path = files[0].clone();
    let mut harness = start(files);
    let fake = fake(&mut harness, true);
    wait_for(&mut harness, "t.pdf");
    let original = pages(&harness);
    let edited = turn_and_delete(&mut harness);

    harness.get_by_label(PRINT).click();
    wait_for(&mut harness, "Printing page 1 of 2");
    // An edit while the job runs does not change what prints.
    select(&mut harness, "Page 2");
    harness.key_press(Key::Delete);
    wait_until(&mut harness, "the second delete", |h| {
        h.query_by_label("Page 2").is_none()
    });
    for _ in 0..2 {
        fake.permits.send(()).unwrap();
    }
    wait_for(&mut harness, "Sent t.pdf to the printer.");
    assert_eq!(fake.record.lock().unwrap().pages, edited);
    assert_eq!(fake.record.lock().unwrap().calls, ["begin", "finish"]);

    // The file and the undo history are as they were: three undos lead back to the file.
    assert_eq!(widths_on_disk(&path), vec![100.0, 110.0, 120.0]);
    assert!(harness.query_by_label("t.pdf (unsaved changes)").is_some());
    undo(&mut harness, 1);
    assert_eq!(pages(&harness), edited);
    undo(&mut harness, 2);
    assert_eq!(pages(&harness), original);
    assert!(!harness.state().tab().unwrap().doc.can_undo());
}
