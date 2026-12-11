//! A fake print dialog and a fake printer, so no dialog opens and nothing reaches a printer.

use egui_kittest::Harness;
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
pub struct Record {
    pub pages: Vec<PageRef>,
    pub calls: Vec<&'static str>,
    /// The thread of the "begin" call and of each page.
    pub begin_thread: Option<ThreadId>,
    pub page_threads: Vec<ThreadId>,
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

pub struct Fake {
    pub asked: Arc<AtomicUsize>,
    pub record: Arc<Mutex<Record>>,
    pub permits: Sender<()>,
}

/// Puts a fake dialog into the app. With `print`, it prints all pages, one page per permit.
pub fn fake(harness: &mut Harness<'_, App>, print: bool) -> Fake {
    install(harness, print, None)
}

/// Like `fake` that prints, but the printer refuses to start the job.
pub fn fake_refusing(harness: &mut Harness<'_, App>, why: NotStarted) -> Fake {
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
