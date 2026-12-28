//! Building the PDF that a save writes, from the page list.
//!
//! Pages copied into a new PDF lose their form: the copy has no list of fields, and a widget's
//! link to its field points at whatever has the same number in the new PDF. So when the pages
//! come from a PDF with a form, the build starts from a copy of that whole PDF and puts its
//! pages in order there. Pages from other PDFs are copied in.

use super::{Library, describe, objects, quarter_turns, rotation};
use crate::doc::{PageRef, SourceId};
use pdfium_render::prelude::*;
use std::collections::HashSet;
use std::os::raw::{c_int, c_ulong};

/// A PDF whose pages were put in order in a copy of a whole form.
struct Arranged {
    pdf: PdfDocument<'static>,
    /// For each page, whether it was in the form from the start.
    in_place: Vec<bool>,
    /// What the pages taken out had, when any was.
    removed: Option<objects::Removed>,
}

impl Library {
    /// Builds a new PDF from the page list and returns its bytes.
    pub fn build(&self, pages: &[PageRef]) -> Result<Vec<u8>, String> {
        let Some(base) = self.form_source(pages) else {
            return self.turned_bytes(&self.imported(pages)?, pages);
        };
        let Arranged { pdf, in_place, removed } = self.arranged_copy(base, pages)?;
        let bytes = self.turned_bytes(&pdf, pages)?;
        drop(pdf);
        // PDFium leaves the removed pages' form fields in the file, and the fields of pages from
        // other forms out of it; lopdf puts both right.
        let copied = self.copied_forms(base, pages);
        objects::finish(bytes, &in_place, removed.as_ref(), &copied).map_err(|error| {
            format!("Could not take the removed pages' form fields out of the PDF, so it was not saved. {error}")
        })
    }

    /// The bytes of `out`, with the extra turns of `pages`, which are its pages.
    fn turned_bytes(&self, out: &PdfDocument<'static>, pages: &[PageRef]) -> Result<Vec<u8>, String> {
        for (i, page) in pages.iter().enumerate().filter(|(_, p)| p.turns != 0) {
            let mut pdf_page = out.pages().get(i as PdfPageIndex).map_err(|e| describe(&e))?;
            let own = pdf_page.rotation().map_err(|e| describe(&e))?;
            pdf_page.set_rotation(rotation(quarter_turns(own) + page.turns));
        }
        out.save_to_bytes().map_err(|e| describe(&e))
    }

    /// The other forms that `pages` come from, with the places of their pages.
    fn copied_forms(&self, base: SourceId, pages: &[PageRef]) -> Vec<objects::Copied> {
        let mut forms: Vec<(SourceId, Vec<(usize, u32)>)> = Vec::new();
        for (position, page) in pages.iter().enumerate() {
            if page.source == base || !self.has_form(page.source) {
                continue;
            }
            match forms.iter_mut().find(|(s, _)| *s == page.source) {
                Some((_, places)) => places.push((position, page.index)),
                None => forms.push((page.source, vec![(position, page.index)])),
            }
        }
        let copied = forms.into_iter().filter_map(|(source, pages)| {
            let doc = self.docs.get(&source)?;
            let bytes = doc.save_to_bytes().ok()?;
            let count = doc.pages().len() as usize;
            Some(objects::Copied { bytes, count, pages })
        });
        copied.collect()
    }

    fn has_form(&self, source: SourceId) -> bool {
        self.docs.get(&source).is_some_and(|d| d.form().is_some())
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
            .filter(|(s, _)| self.has_form(*s))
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
    /// pages removed. A page of `base` that shows twice, and pages of other sources, are copied in.
    fn arranged_copy(&self, base: SourceId, pages: &[PageRef]) -> Result<Arranged, String> {
        let bytes = self.source(base)?.save_to_bytes().map_err(|e| describe(&e))?;
        // Moving a page puts it straight under the top of the page list, so it would lose what
        // it takes from the page list.
        let kept: HashSet<u32> = pages.iter().filter(|p| p.source == base).map(|p| p.index).collect();
        let (bytes, gone) = objects::arranged_base(bytes, &kept);
        let mut pdf = self
            .pdfium
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(|e| describe(&e))?;
        let mut used = vec![false; pdf.pages().len() as usize];
        let order = self.ordered(&mut pdf, base, pages, &mut used)?;
        if !self.keep_in_order(&mut pdf, &order) {
            return Err("Could not put the pages in order.".into());
        }
        Ok(Arranged {
            pdf,
            in_place: order.iter().map(|&i| (i as usize) < used.len()).collect(),
            removed: used.contains(&false).then_some(gone),
        })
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
