//! Printing: the print dialog, which pages to print, and how each page fits the paper.
//!
//! The dialog runs on the UI thread, like the open and save dialogs. The job runs on the worker
//! thread, one page per turn (see `worker/print.rs`), because PDFium draws the pages. PDFium
//! draws each page straight onto the printer as vectors, so text and lines stay sharp.

mod fit;
#[cfg(test)]
mod tests;
mod win;

pub use fit::{Fit, Paper, fit, landscape};
pub use win::{GdiPrinter, WindowsDialog};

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
}

/// The user's choices when they confirmed the dialog.
pub struct Choice {
    pub which: Which,
    /// The copies that Folio prints itself, because the printer driver does not make them.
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

/// Where a print job goes. It is used on the worker thread only.
pub trait Printer: Send {
    /// Starts the job, named `name` in the printer queue.
    fn start(&mut self, library: &Library, name: &str) -> Result<(), String>;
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
