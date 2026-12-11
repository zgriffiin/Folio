//! Printing the active tab: asking with the print dialog, and following the job on the worker.
//! Printing never changes the document, the file, or the undo history.

use super::App;
use crate::doc::SourceId;
use crate::print::{self, Dialog, NotStarted, Printer, Request};
use crate::worker::{Command, PrintEnd};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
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

/// Folio's own window (an `HWND`) as the print dialog's owner; 0 when it has none, as in tests.
pub(super) fn owner_window(cc: &eframe::CreationContext<'_>) -> isize {
    match cc.window_handle().map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
        _ => 0,
    }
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
        // A field or signature still being put in prints too: the print waits for it.
        self.finish_editing(true);
        if let Some(id) = self.tab().map(|t| t.id)
            && self.changes.has(id)
        {
            self.print_after_changes = Some(id);
            return;
        }
        let Some(tab) = self.tab() else { return };
        let request = Request {
            pages: tab.doc.len(),
            has_selection: !tab.selection.is_empty(),
            owner: self.owner_window,
        };
        let mut choice = match self.print_dialog.ask(&request) {
            Ok(Some(choice)) => choice,
            Ok(None) => return,
            Err(error) => return self.tell(error, true),
        };
        // The page list as the tab shows it now, edits not saved included. Later edits do not
        // change what prints.
        let Some(tab) = self.tab() else { return };
        let positions = match print::positions(&choice.which, tab.doc.len(), &tab.selected()) {
            Ok(positions) => positions,
            Err(error) => return self.tell(error, false),
        };
        let pages = print::job_pages(tab.doc.pages(), &positions, choice.copies, choice.collate);
        let name = tab.name.clone();
        if !self.begin_job(&mut *choice.printer, &name) {
            return;
        }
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
            pages,
            printer: choice.printer,
            cancel,
        });
    }

    /// Starts the printer's job here, on the window's thread: the driver may open a box of its
    /// own, such as "Save Print Output As", which must not block the worker that draws pages.
    /// Returns false, after telling the user, when the job did not start.
    fn begin_job(&mut self, printer: &mut dyn Printer, name: &str) -> bool {
        match printer.begin(name) {
            Ok(()) => return true,
            Err(NotStarted::Cancelled) => self.tell("Printing was cancelled.", false),
            Err(NotStarted::Failed(error)) => self.tell(format!("Could not print {name}. {error}"), true),
        }
        false
    }

    pub(crate) fn cancel_print(&mut self) {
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
            PrintEnd::Failed(error) => {
                // The window stays open, so the user can read why the print failed. A close for
                // an update is over too: its setup is deleted, as after a failed save.
                if self.quit_after_saves.take().is_some() {
                    self.cancel_update();
                }
                self.tell(format!("Could not print {}. {error}", printing.name), true);
            }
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
