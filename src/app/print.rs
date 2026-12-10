//! Printing the active tab: asking with the print dialog, and following the job on the worker.
//! Printing never changes the document, the file, or the undo history.

use super::App;
use crate::doc::SourceId;
use crate::print::{self, Dialog, Request};
use crate::worker::{Command, PrintEnd};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The print job that runs now.
pub struct Printing {
    /// The page about to print, from 1, and the number of pages in the job.
    pub page: usize,
    pub of: usize,
    /// True once the user asked to stop; the job stops before its next page.
    pub cancelling: bool,
    name: String,
    cancel: Arc<AtomicBool>,
    /// The sources of the printed pages, kept loaded until the job ends even if their tab closes.
    pub(super) sources: HashSet<SourceId>,
}

impl App {
    /// Replaces the print dialog, so tests never open a real dialog or reach a printer.
    pub fn set_print_dialog(&mut self, dialog: Box<dyn Dialog>) {
        self.print_dialog = dialog;
    }

    /// True when the active tab can be printed now: there is one, and no other job runs.
    pub fn can_print(&self) -> bool {
        self.tab().is_some() && self.printing.is_none()
    }

    pub(super) fn print(&mut self) {
        if !self.can_print() {
            return;
        }
        let Some(tab) = self.tab() else { return };
        let request = Request {
            pages: tab.doc.len(),
            has_selection: !tab.selection.is_empty(),
        };
        let choice = match self.print_dialog.ask(&request) {
            Ok(Some(choice)) => choice,
            Ok(None) => return,
            Err(error) => return self.tell(error, true),
        };
        // The page list as the tab shows it now, edits not saved included. Later edits do not
        // change what prints.
        let Some(tab) = self.tab() else { return };
        let positions = match print::positions(&choice.which, tab.doc.len(), &tab.selected()) {
            Ok(positions) => positions,
            Err(error) => return self.tell(error, true),
        };
        let pages = print::job_pages(tab.doc.pages(), &positions, choice.copies, choice.collate);
        let name = tab.name.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.printing = Some(Printing {
            page: 1,
            of: pages.len(),
            cancelling: false,
            name: name.clone(),
            cancel: cancel.clone(),
            sources: pages.iter().map(|p| p.source).collect(),
        });
        self.worker.send(Command::Print {
            name,
            pages,
            printer: choice.printer,
            cancel,
        });
    }

    pub(super) fn cancel_print(&mut self) {
        if let Some(printing) = &mut self.printing {
            printing.cancelling = true;
            printing.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn print_progress(&mut self, page: usize, of: usize) {
        if let Some(printing) = &mut self.printing {
            (printing.page, printing.of) = (page, of);
        }
    }

    pub(super) fn printed(&mut self, end: PrintEnd) {
        let Some(printing) = self.printing.take() else { return };
        match end {
            PrintEnd::Done => self.tell(format!("Sent {} to the printer.", printing.name), false),
            PrintEnd::Cancelled => self.tell("Printing was cancelled.", false),
            PrintEnd::Failed(error) => self.tell(format!("Could not print {}. {error}", printing.name), true),
        }
        self.release_unused_sources();
        // The window was asked to close while this job ran.
        if let Some(discard) = self.quit_after_saves
            && !self.work_running()
        {
            self.quit(&self.egui_ctx.clone(), discard);
        }
    }
}
