//! The pages that printing draws. PDFium's printing leaves out form fields, which the screen
//! shows. So a page with form fields prints from a copy of its whole PDF, which keeps the PDF's
//! form and layer settings, with its fields and annotations drawn into the page as they print.
//! The source PDF is not changed.

use super::{Library, describe, objects};
use crate::doc::PageRef;
use pdfium_render::prelude::*;
use std::collections::hash_map::Entry;

/// PDFium's value from fpdf_flatten.h: flatten for printing.
const FLAT_PRINT: i32 = 1;

impl Library {
    /// Calls `print` with the page to print: the page itself, or, when it has form fields, the
    /// same page of the print copy of its PDF, flattened.
    pub(crate) fn with_print_page<R>(&self, page: PageRef, print: impl FnOnce(&PdfPage<'_>) -> R) -> Result<R, String> {
        let pdf_page = self.pdf_page(page)?;
        if !has_form_fields(&pdf_page) {
            return Ok(print(&pdf_page));
        }
        drop(pdf_page);
        let mut copies = self.print_copies.borrow_mut();
        let copy = match copies.entry(page.source) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(self.print_copy(page)?),
        };
        let index = PdfPageIndex::try_from(page.index).map_err(|_| "Page index is too large.")?;
        self.flatten_for_print(copy.pages().get(index).map_err(|e| describe(&e))?)?;
        // The page is loaded again to see its new content.
        let flat = copy.pages().get(index).map_err(|e| describe(&e))?;
        Ok(print(&flat))
    }

    /// Lets go of the print copies, when a print job ends.
    pub(crate) fn end_print(&self) {
        self.print_copies.borrow_mut().clear();
    }

    /// A copy of the whole source PDF of `page`, kept until the print job ends. Flattening edits
    /// a page's entries in place, so in the copy each page gets its own entries first. If lopdf
    /// cannot read the PDF, the copy is made without that step.
    fn print_copy(&self, page: PageRef) -> Result<PdfDocument<'static>, String> {
        let bytes = self.source(page.source)?.save_to_bytes().map_err(|e| describe(&e))?;
        let bytes = objects::own_page_entries(&bytes).unwrap_or(bytes);
        self.pdfium
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(|e| describe(&e))
    }

    /// Draws the form fields and annotations of `page` into its content, as they print. A page
    /// flattened already stays as it is.
    fn flatten_for_print(&self, mut page: PdfPage<'_>) -> Result<(), String> {
        // Flattening draws only looks that exist.
        draw_looks(&page)?;
        // Flattening makes the page as big as its crop box, and reads both boxes from the page
        // alone (not from the page list), guessing letter size when they are not there. So the
        // page gets the part that is shown as both boxes first.
        let shown = page.boundaries().bounding().map_err(|e| describe(&e))?.bounds;
        let boxes = page.boundaries_mut();
        boxes.set_media(shown).map_err(|e| describe(&e))?;
        boxes.set_crop(shown).map_err(|e| describe(&e))?;
        let handle = self.bindings().get_handle_from_page(&page);
        // SAFETY: `handle` is the page `page` holds, alive through the call. PDFium runs on this
        // (the worker) thread only. pdfium-render's own `flatten` reloads the page in place,
        // which crashes PDFium once the form fields were drawn; the caller loads it again.
        unsafe { self.bindings().FPDFPage_Flatten(handle, FLAT_PRINT) };
        Ok(())
    }
}

/// Draws the page once, as the screen does, which makes PDFium make the looks of fields and
/// annotations that the PDF leaves to the viewer. PDFium keeps them in the PDF.
pub(super) fn draw_looks(page: &PdfPage<'_>) -> Result<(), String> {
    let config = PdfRenderConfig::new()
        .set_target_size(1, 1)
        .render_form_data(true)
        .render_annotations(true);
    page.render_with_config(&config).map_err(|e| describe(&e))?;
    Ok(())
}

fn has_form_fields(page: &PdfPage<'_>) -> bool {
    page.annotations()
        .iter()
        .any(|a| a.annotation_type() == PdfPageAnnotationType::Widget)
}
