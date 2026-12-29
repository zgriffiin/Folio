//! Making a changed copy of a source PDF with other markups.
//!
//! Reading and writing a long PDF takes seconds, and pages must keep being drawn meanwhile. That
//! part needs no PDFium, so it is a job of its own, which the worker gives to another thread
//! (`worker/change.rs`). Only loading the finished copy, which is quick, is left for PDFium.

use super::{MarkupChange, NewMarkup, draw};
use crate::doc::{PageRef, SourceId};
use crate::engine::text::ToShown;
use crate::engine::{Library, Opened, PageSize, describe, objects};
use eframe::egui::{Vec2, vec2};
use std::sync::Arc;

/// How a changed copy is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// By adding the change to the end of the PDF.
    Append,
    /// By writing the whole PDF again, for a PDF too damaged to add to. PDFium repairs it first, and
    /// no pages are drawn meanwhile.
    Rewrite,
}

/// A change to markups, to make without PDFium.
pub struct MarkupJob {
    bytes: Arc<Vec<u8>>,
    edit: objects::MarkupEdit,
    sizes: Vec<PageSize>,
    way: Way,
    /// The "downloaded from the internet" mark of the source.
    mark: Option<Vec<u8>>,
}

/// The PDF a `MarkupJob` made.
pub struct MadeMarkup {
    bytes: Vec<u8>,
    sizes: Vec<PageSize>,
    mark: Option<Vec<u8>>,
}

impl MarkupJob {
    pub fn run(self) -> Result<MadeMarkup, String> {
        let make = match self.way {
            Way::Append => objects::append_markups,
            Way::Rewrite => objects::change_markups,
        };
        Ok(MadeMarkup {
            bytes: make(&self.bytes, self.edit, self.sizes.len())?,
            sizes: self.sizes,
            mark: self.mark,
        })
    }
}

impl Library {
    /// Gets a change to the markups of source `source` ready to run.
    pub fn markup_job(&self, source: SourceId, change: &MarkupChange, way: Way) -> Result<MarkupJob, String> {
        let edit = match change.clone() {
            MarkupChange::Add(list) => objects::MarkupEdit::Add(self.drawn(source, &list)?),
            MarkupChange::SetText { index, annot, text } => objects::MarkupEdit::SetText {
                page: index,
                annot,
                text,
            },
            MarkupChange::Delete { index, annot } => objects::MarkupEdit::Delete { page: index, annot },
        };
        let bytes = match way {
            Way::Append => self.current_bytes(source)?,
            // PDFium repairs what it writes.
            Way::Rewrite => Arc::new(self.source(source)?.save_to_bytes().map_err(|e| describe(&e))?),
        };
        Ok(MarkupJob {
            bytes,
            edit,
            sizes: self.sizes(source)?,
            way,
            mark: self.marks.get(&source).cloned(),
        })
    }

    /// Loads the PDF that a job made as a new source.
    pub fn open_made(&mut self, made: MadeMarkup) -> Result<Opened, String> {
        let opened = self.open_bytes(made.bytes)?;
        // The change moves no page, so another size means that the PDF was read in another way.
        let same = |a: &PageSize, b: &PageSize| (a.width - b.width).abs() + (a.height - b.height).abs() < 0.1;
        let sizes = opened.sizes.iter().zip(&made.sizes);
        if opened.sizes.len() != made.sizes.len() || !sizes.into_iter().all(|(a, b)| same(a, b)) {
            self.close(opened.id);
            return Err("The PDF's list of pages is damaged, so the page cannot be changed.".into());
        }
        if let Some(mark) = made.mark {
            self.marks.insert(opened.id, mark);
        }
        self.copies.insert(opened.id);
        Ok(opened)
    }

    /// A copy of source `source` with the markups changed, loaded as a new source.
    pub(in crate::engine) fn change_markups(
        &mut self,
        source: SourceId,
        change: &MarkupChange,
    ) -> Result<Opened, String> {
        let mut make = |way| {
            let made = self.markup_job(source, change, way)?.run()?;
            self.open_made(made)
        };
        make(Way::Append).or_else(|_| make(Way::Rewrite))
    }

    /// The annotations for `list`, in the space of their pages.
    fn drawn(&self, source: SourceId, list: &[NewMarkup]) -> Result<Vec<objects::NewAnnotation>, String> {
        list.iter()
            .map(|new| {
                let page = self.pdf_page(PageRef::new(source, new.index))?;
                let size: Vec2 = vec2(page.width().value, page.height().value);
                Ok(draw::annotation(new, &ToShown::of(&page)?, size))
            })
            .collect()
    }
}
