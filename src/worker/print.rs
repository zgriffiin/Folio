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

/// A print job that has started on the printer (`Printer::begin`).
pub(super) struct Job {
    pages: Vec<PageRef>,
    printer: Box<dyn Printer>,
    cancel: Arc<AtomicBool>,
    next: usize,
    prepared: bool,
}

impl Job {
    pub(super) fn new(pages: Vec<PageRef>, printer: Box<dyn Printer>, cancel: Arc<AtomicBool>) -> Self {
        Self {
            pages,
            printer,
            cancel,
            next: 0,
            prepared: false,
        }
    }

    /// The page the next step prints, if any.
    pub(super) fn next_page(&self) -> Option<PageRef> {
        self.pages.get(self.next).copied()
    }

    /// Prints the next page, or ends the job. `progress` gets the number of the page about to
    /// print and the page count. Returns how the job ended once it is over.
    pub(super) fn step(&mut self, library: &Library, progress: impl Fn(usize, usize)) -> Option<PrintEnd> {
        let end = self.advance(library, progress);
        if end.is_some() {
            library.end_print();
        }
        end
    }

    fn advance(&mut self, library: &Library, progress: impl Fn(usize, usize)) -> Option<PrintEnd> {
        if self.cancel.load(Ordering::Relaxed) {
            self.printer.abort();
            return Some(PrintEnd::Cancelled);
        }
        if !std::mem::replace(&mut self.prepared, true) {
            self.printer.prepare(library);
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
