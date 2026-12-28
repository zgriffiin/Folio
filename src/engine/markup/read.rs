//! Reading the markups of a page.

use super::super::Library;
use super::super::text::ToShown;
use super::{Markup, MarkupKind};
use crate::doc::{PageRef, SourceId};
use eframe::egui::{Pos2, pos2};
use pdfium_render::prelude::*;

/// More lines or points than this in one markup are not read: a small damaged PDF could
/// otherwise ask for more memory than there is.
const MOST: usize = 100_000;

impl Library {
    /// The highlights, notes and ink on a page, in the order of the page's annotations. Hidden
    /// ones and replies to a comment are left out.
    pub fn markups(&self, source: SourceId, index: u32) -> Result<Vec<Markup>, String> {
        let page = self.pdf_page(PageRef::new(source, index))?;
        let annotations = page.annotations();
        let mut markups = Vec::new();
        let mut to_shown = None;
        for annot in 0..annotations.len() {
            let Some((annotation, kind)) = annotations.get(annot).ok().and_then(markup) else {
                continue;
            };
            let (reply, lines) = self.raw(&page, annot, kind);
            let Ok(bounds) = annotation.bounds() else { continue };
            if reply {
                continue;
            }
            // Most pages have no markups, so the page is measured only for one that has.
            let to_shown = match &mut to_shown {
                Some(to_shown) => to_shown,
                none => none.insert(ToShown::of(&page)?),
            };
            let parts = if kind == MarkupKind::Highlight {
                boxes(&annotation)
            } else {
                lines
            };
            markups.push(Markup {
                annot: u32::try_from(annot).map_err(|e| e.to_string())?,
                kind,
                rect: to_shown.rect(bounds),
                parts: parts
                    .into_iter()
                    .map(|part| part.into_iter().map(|p| to_shown.at(p.x, p.y)).collect())
                    .collect(),
                text: annotation
                    .contents()
                    .unwrap_or_default()
                    .replace("\r\n", "\n")
                    .replace('\r', "\n"),
            });
        }
        Ok(markups)
    }

    /// What pdfium-render has no function for: whether annotation `annot` is a reply to a comment,
    /// and the lines of ink.
    fn raw(&self, page: &PdfPage<'_>, annot: PdfPageAnnotationIndex, kind: MarkupKind) -> (bool, Vec<Vec<Pos2>>) {
        let bindings = self.bindings();
        // SAFETY: the page is alive to the end of this function, and the annotation until it is
        // closed, below. Each buffer is as long as the length given with it. PDFium runs on this
        // (the worker) thread only.
        unsafe {
            let handle = bindings.FPDFPage_GetAnnot(bindings.get_handle_from_page(page), annot as _);
            if handle.is_null() {
                return (false, Vec::new());
            }
            let reply = bindings.is_true(bindings.FPDFAnnot_HasKey(handle, "IRT"));
            let count = match kind {
                MarkupKind::Ink => bindings.FPDFAnnot_GetInkListCount(handle) as usize,
                _ => 0,
            };
            let (mut lines, mut left) = (Vec::new(), MOST);
            for i in 0..count.min(MOST) {
                let length = bindings.FPDFAnnot_GetInkListPath(handle, i as _, std::ptr::null_mut(), 0) as usize;
                if length == 0 || length > left {
                    continue;
                }
                left -= length;
                let mut points = Vec::new();
                points.resize(length, std::mem::zeroed());
                bindings.FPDFAnnot_GetInkListPath(handle, i as _, points.as_mut_ptr(), length as _);
                lines.push(points.iter().map(|p| pos2(p.x, p.y)).collect());
            }
            bindings.FPDFPage_CloseAnnot(handle);
            (reply, lines)
        }
    }
}

/// The annotation and what kind of markup it is, or `None` for another kind or a hidden one.
fn markup(annotation: PdfPageAnnotation<'_>) -> Option<(PdfPageAnnotation<'_>, MarkupKind)> {
    if annotation.is_hidden() || annotation.is_printable_but_not_viewable() {
        return None;
    }
    let kind = match annotation.annotation_type() {
        PdfPageAnnotationType::Highlight => MarkupKind::Highlight,
        PdfPageAnnotationType::Text => MarkupKind::Note,
        PdfPageAnnotationType::Ink => MarkupKind::Ink,
        _ => return None,
    };
    Some((annotation, kind))
}

/// The corners of each box of a highlight.
fn boxes(annotation: &PdfPageAnnotation<'_>) -> Vec<Vec<Pos2>> {
    let quads = annotation.attachment_points();
    (0..quads.len().min(MOST))
        .filter_map(|i| quads.get(i).ok())
        .map(|q| {
            [(q.x1(), q.y1()), (q.x2(), q.y2()), (q.x3(), q.y3()), (q.x4(), q.y4())]
                .map(|(x, y)| pos2(x.value, y.value))
                .to_vec()
        })
        .collect()
}
