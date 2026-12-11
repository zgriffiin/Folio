//! Building the PDF that a save writes, from the page list.
//!
//! Pages copied into a new PDF lose their form: the copy has no list of fields, and a widget's
//! link to its field points at whatever has the same number in the new PDF. So when the pages
//! come from a PDF with a form, the build starts from a copy of that whole PDF and puts its
//! pages in order there. Pages from other PDFs are copied in.

use super::{Library, describe, objects, quarter_turns, rotation};
use crate::doc::{PageRef, SourceId};
use lopdf::ObjectId;
use pdfium_render::prelude::*;
use std::collections::HashSet;
use std::os::raw::{c_int, c_ulong};

/// A built PDF, and the annotations of the pages it removed, when it removed any.
type Arranged = (PdfDocument<'static>, Option<HashSet<ObjectId>>);

impl Library {
    /// Builds a new PDF from the page list and returns its bytes.
    pub fn build(&self, pages: &[PageRef]) -> Result<Vec<u8>, String> {
        let base = self.form_source(pages);
        let (out, removed) = match base {
            Some(base) => self.arranged_copy(base, pages)?,
            None => (self.imported(pages)?, None),
        };
        for (i, page) in pages.iter().enumerate().filter(|(_, p)| p.turns != 0) {
            let mut pdf_page = out.pages().get(i as PdfPageIndex).map_err(|e| describe(&e))?;
            let own = pdf_page.rotation().map_err(|e| describe(&e))?;
            pdf_page.set_rotation(rotation(quarter_turns(own) + page.turns));
        }
        let bytes = out.save_to_bytes().map_err(|e| describe(&e))?;
        let Some(removed) = removed else {
            return Ok(bytes);
        };
        // The removed pages' form fields would still be in the file; lopdf takes them out.
        objects::without_removed_pages(&bytes, pages.len(), &removed).map_err(|error| {
            format!("Could not take the removed pages' form fields out of the PDF, so it was not saved. {error}")
        })
    }

    /// The source with a form that gives the most pages, if any source has a form.
    fn form_source(&self, pages: &[PageRef]) -> Option<SourceId> {
        let mut counts: Vec<(SourceId, usize)> = Vec::new();
        for page in pages {
            match counts.iter_mut().find(|(s, _)| *s == page.source) {
                Some((_, n)) => *n += 1,
                None => counts.push((page.source, 1)),
            }
        }
        counts
            .into_iter()
            .filter(|(s, _)| self.docs.get(s).is_some_and(|d| d.form().is_some()))
            .max_by_key(|&(_, n)| n)
            .map(|(s, _)| s)
    }

    /// A new PDF with the pages copied in.
    fn imported(&self, pages: &[PageRef]) -> Result<PdfDocument<'static>, String> {
        let mut out = self.pdfium.create_new_pdf().map_err(|e| describe(&e))?;
        for run in runs(pages) {
            self.import_run(&mut out, run)?;
        }
        Ok(out)
    }

    /// Copies a run of consecutive pages of one source to the end of `out`.
    fn import_run(&self, out: &mut PdfDocument<'static>, run: &[PageRef]) -> Result<(), String> {
        let first = run[0];
        let start = PdfPageIndex::try_from(first.index).map_err(|_| "Page index is too large.")?;
        let end = start + (run.len() as PdfPageIndex - 1);
        let at = out.pages().len();
        out.pages_mut()
            .copy_page_range_from_document(self.source(first.source)?, start..=end, at)
            .map_err(|e| describe(&e))?;
        Ok(())
    }

    /// A copy of the whole source `base`, with the pages of the list in order and its other
    /// pages removed, and, when any was, the annotations those pages had. A page of `base` that
    /// shows twice, and pages of other sources, are copied in.
    fn arranged_copy(&self, base: SourceId, pages: &[PageRef]) -> Result<Arranged, String> {
        let bytes = self.source(base)?.save_to_bytes().map_err(|e| describe(&e))?;
        // Moving a page puts it straight under the top of the page list, so it would lose what
        // it takes from the page list.
        let (bytes, page_annots) = objects::arranged_base(bytes);
        let mut out = self
            .pdfium
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(|e| describe(&e))?;
        let mut used = vec![false; out.pages().len() as usize];
        let order = self.ordered(&mut out, base, pages, &mut used)?;
        let removed = used.contains(&false).then(|| {
            let unused = used.iter().zip(&page_annots).filter(|(used, _)| !**used);
            unused.flat_map(|(_, annots)| annots.iter().copied()).collect()
        });
        self.keep_in_order(&mut out, &order)
            .then_some((out, removed))
            .ok_or_else(|| "Could not put the pages in order.".to_string())
    }

    /// Where each page of the list is in `out`: a page of `base` not used yet is used in place,
    /// and marked in `used`; other pages are copied in at the end.
    fn ordered(
        &self,
        out: &mut PdfDocument<'static>,
        base: SourceId,
        pages: &[PageRef],
        used: &mut [bool],
    ) -> Result<Vec<c_int>, String> {
        let mut order: Vec<c_int> = Vec::with_capacity(pages.len());
        for run in runs(pages) {
            // A run is split where pages already used start or end, so every other page of the
            // run is still used in place and keeps its form fields.
            let free = |p: &PageRef, used: &[bool]| p.source == base && used.get(p.index as usize) == Some(&false);
            let pieces: Vec<&[PageRef]> = run.chunk_by(|a, b| free(a, used) == free(b, used)).collect();
            for piece in pieces {
                if free(&piece[0], used) {
                    for page in piece {
                        used[page.index as usize] = true;
                        order.push(page.index as c_int);
                    }
                } else {
                    let at = out.pages().len() as c_int;
                    self.import_run(out, piece)?;
                    order.extend(at..at + piece.len() as c_int);
                }
            }
        }
        Ok(order)
    }

    /// Moves the pages at `order` to the front, in that order, and removes the others.
    fn keep_in_order(&self, out: &mut PdfDocument<'static>, order: &[c_int]) -> bool {
        let bindings = self.bindings();
        let handle = bindings.get_handle_from_document(out);
        // SAFETY: `handle` is `out`'s document, alive through the call; `order` holds distinct
        // page indexes of it. PDFium runs on this (the worker) thread only.
        let moved = unsafe { bindings.FPDF_MovePages(handle, order.as_ptr(), order.len() as c_ulong, 0) };
        if moved == 0 {
            return false;
        }
        for index in (order.len()..out.pages().len() as usize).rev() {
            // SAFETY: as above; `index` is a page of `out`.
            unsafe { bindings.FPDFPage_Delete(handle, index as c_int) };
        }
        // A damaged page list can lose pages in the move.
        out.pages().len() as usize == order.len()
    }
}

/// Splits the page list into runs of consecutive pages from the same source, so each run is
/// one PDFium import.
fn runs(pages: &[PageRef]) -> Vec<&[PageRef]> {
    let mut result = Vec::new();
    let mut start = 0;
    for i in 1..=pages.len() {
        let breaks =
            i == pages.len() || pages[i].source != pages[i - 1].source || pages[i].index != pages[i - 1].index + 1;
        if breaks {
            result.push(&pages[start..i]);
            start = i;
        }
    }
    result
}
