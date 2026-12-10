//! A print job on the worker thread. It prints one page per worker turn, so the pages the user
//! looks at are still drawn between printed pages, and a cancel is seen between pages.

use crate::doc::PageRef;
use crate::engine::Library;
use crate::print::Printer;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// How a print job ended.
#[derive(Debug, PartialEq, Eq)]
pub enum PrintEnd {
    Done,
    Cancelled,
    Failed(String),
}

pub(super) struct Job {
    name: String,
    pages: Vec<PageRef>,
    printer: Box<dyn Printer>,
    cancel: Arc<AtomicBool>,
    next: usize,
    started: bool,
}

impl Job {
    pub(super) fn new(name: String, pages: Vec<PageRef>, printer: Box<dyn Printer>, cancel: Arc<AtomicBool>) -> Self {
        Self {
            name,
            pages,
            printer,
            cancel,
            next: 0,
            started: false,
        }
    }

    /// Starts the job and prints its next page, or ends the job. `progress` gets the number of
    /// the page about to print and the page count. Returns how the job ended once it is over.
    pub(super) fn step(&mut self, library: &Library, progress: impl Fn(usize, usize)) -> Option<PrintEnd> {
        if self.cancel.load(Ordering::Relaxed) {
            self.printer.abort();
            return Some(PrintEnd::Cancelled);
        }
        if !std::mem::replace(&mut self.started, true)
            && let Err(error) = self.printer.start(library, &self.name)
        {
            return Some(PrintEnd::Failed(error));
        }
        let Some(&page) = self.pages.get(self.next) else {
            return Some(match self.printer.finish() {
                Ok(()) => PrintEnd::Done,
                Err(error) => PrintEnd::Failed(error),
            });
        };
        self.next += 1;
        progress(self.next, self.pages.len());
        if let Err(error) = self.printer.page(library, page) {
            self.printer.abort();
            return Some(PrintEnd::Failed(error));
        }
        None
    }
}
