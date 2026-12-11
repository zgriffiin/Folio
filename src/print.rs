//! Printing: the print dialog, which pages to print, and how each page fits the paper.
//!
//! The dialog runs on the UI thread, like the open and save dialogs, and so does the start of
//! the job: some drivers ask where to save the output, which must not block the worker. The
//! pages print on the worker thread, one page per turn (see `worker/print.rs`), because PDFium
//! draws them. PDFium draws each page straight onto the printer as vectors, so text and lines
//! stay sharp.

mod devmode;
mod fit;
mod gdi;
#[cfg(test)]
mod tests;
mod win;

pub use fit::{Fit, Paper, fit, landscape};
pub use gdi::GdiPrinter;
pub use win::WindowsDialog;

use crate::doc::PageRef;
use crate::engine::Library;

/// Which pages the user chose in the dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Which {
    All,
    /// The pages selected in the thumbnails.
    Selection,
    /// Ranges of the page numbers that Folio shows, from 1. A range may run backwards.
    Ranges(Vec<(u32, u32)>),
}

/// What the dialog needs to know about the document.
pub struct Request {
    pub pages: usize,
    pub has_selection: bool,
    /// Folio's window, which owns the dialog (an `HWND`); 0 when the window is not known.
    pub owner: isize,
}

/// The user's choices when they confirmed the dialog.
pub struct Choice {
    pub which: Which,
    /// The copies that Folio prints itself: all of them, unless the printer driver makes them.
    pub copies: u32,
    /// Print each copy whole before the next (`true`), or each page several times in a row.
    pub collate: bool,
    pub printer: Box<dyn Printer>,
}

/// Shows the print dialog. The app uses [`WindowsDialog`]; tests put a fake in its place, so
/// they never open a dialog or reach a printer.
pub trait Dialog {
    /// `Ok(None)` means the user cancelled.
    fn ask(&mut self, request: &Request) -> Result<Option<Choice>, String>;
}

/// Why a print job did not start.
#[derive(Debug, PartialEq, Eq)]
pub enum NotStarted {
    /// The user cancelled a box that the driver opened, such as "Save Print Output As".
    Cancelled,
    Failed(String),
}

/// Where a print job goes. It moves to the worker thread once the job has started.
pub trait Printer: Send {
    /// Starts the job, named `name` in the printer queue. It runs on the window's thread, right
    /// after the print dialog: a driver may open a box of its own here, such as "Save Print
    /// Output As", and that box must not block the worker thread that draws pages.
    fn begin(&mut self, name: &str) -> Result<(), NotStarted>;
    /// Gets PDFium ready for this printer. It runs on the worker thread, before the first page.
    fn prepare(&mut self, library: &Library);
    /// Prints one page on a sheet of its own.
    fn page(&mut self, library: &Library, page: PageRef) -> Result<(), String>;
    /// Ends the job, so the printer prints it.
    fn finish(&mut self) -> Result<(), String>;
    /// Stops the job; the printer drops what it got.
    fn abort(&mut self);
}

/// The positions (from 0) of the pages to print, in print order. `selection` holds the
/// positions of the selected pages.
pub fn positions(which: &Which, len: usize, selection: &[usize]) -> Result<Vec<usize>, String> {
    let chosen: Vec<usize> = match which {
        Which::All => (0..len).collect(),
        Which::Selection => selection.iter().copied().filter(|&p| p < len).collect(),
        Which::Ranges(ranges) => {
            let mut chosen = Vec::new();
            for &(from, to) in ranges {
                for n in [from, to] {
                    if n == 0 || n as usize > len {
                        return Err(format!("Page {n} does not exist; the document has {len} pages."));
                    }
                }
                let (from, to) = (from as usize - 1, to as usize - 1);
                if from <= to {
                    chosen.extend(from..=to);
                } else {
                    chosen.extend((to..=from).rev());
                }
            }
            chosen
        }
    };
    if chosen.is_empty() {
        return Err("No pages were chosen to print.".into());
    }
    Ok(chosen)
}

/// The pages to send to the printer: the chosen pages, repeated for the copies Folio makes.
pub fn job_pages(pages: &[PageRef], positions: &[usize], copies: u32, collate: bool) -> Vec<PageRef> {
    let copies = copies.max(1) as usize;
    let chosen = positions.iter().map(|&p| pages[p]);
    if collate {
        chosen.collect::<Vec<_>>().repeat(copies)
    } else {
        chosen.flat_map(|page| std::iter::repeat_n(page, copies)).collect()
    }
}
