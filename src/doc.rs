//! The page list of one open document and the edits that change it.
//!
//! A document is a list of references to pages in loaded source PDFs. Edits change only this
//! list, so they are cheap and easy to undo. The real PDF is built when the document is saved.
//! Buttons, shortcuts, and drag and drop all change documents through [`Edit`].

use std::fmt;

/// Identifies a PDF file loaded by the engine.
pub type SourceId = u32;

/// One page of the document: a page of a source PDF plus extra clockwise rotation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PageRef {
    pub source: SourceId,
    /// Zero-based page index in the source PDF.
    pub index: u32,
    /// Extra clockwise quarter turns (0 to 3) on top of the page's own rotation.
    pub turns: u8,
}

impl PageRef {
    pub fn new(source: SourceId, index: u32) -> Self {
        Self {
            source,
            index,
            turns: 0,
        }
    }
}

/// A change to the page list. Positions are zero-based indexes into the current list.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// Moves the pages, in document order, so they start at insertion point `to`.
    /// `to` is a position in the list before the move (0 = before the first page,
    /// `len` = after the last page).
    Move { pages: Vec<usize>, to: usize },
    /// Removes the pages. At least one page must stay.
    Delete { pages: Vec<usize> },
    /// Rotates the pages by quarter turns; positive is clockwise.
    Rotate { pages: Vec<usize>, turns: i32 },
    /// Inserts the pages so the first one lands at position `at` (0 to `len`).
    Insert { pages: Vec<PageRef>, at: usize },
    /// Shows every page of source `from` from source `to` instead: a changed copy of `from`,
    /// such as one with a form field filled in or a signature added. Turns stay.
    Swap { from: SourceId, to: SourceId },
}

#[derive(Debug, PartialEq, Eq)]
pub enum EditError {
    NoPages,
    PageOutOfRange { page: usize, len: usize },
    PositionOutOfRange { at: usize, len: usize },
    WouldRemoveAllPages,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPages => write!(f, "No pages were selected."),
            Self::PageOutOfRange { page, len } => {
                write!(f, "Page {} does not exist; the document has {len} pages.", page + 1)
            }
            Self::PositionOutOfRange { at, len } => {
                write!(f, "Position {at} is outside the document (0 to {len}).")
            }
            Self::WouldRemoveAllPages => write!(f, "A document must keep at least one page."),
        }
    }
}

impl std::error::Error for EditError {}

/// The page list with undo and redo history.
#[derive(Clone, Debug, Default)]
pub struct Document {
    pages: Vec<PageRef>,
    saved: Vec<PageRef>,
    undo: Vec<Vec<PageRef>>,
    redo: Vec<Vec<PageRef>>,
    /// Counts the changes of the page list, so a reader can tell that it changed.
    revision: u64,
}

impl Document {
    /// A document that matches a file on disk, so it starts unmodified.
    pub fn from_file(pages: Vec<PageRef>) -> Self {
        Self {
            saved: pages.clone(),
            pages,
            ..Self::default()
        }
    }

    /// A document that exists only in memory, so it starts modified.
    pub fn unsaved(pages: Vec<PageRef>) -> Self {
        Self {
            pages,
            ..Self::default()
        }
    }

    pub fn pages(&self) -> &[PageRef] {
        &self.pages
    }

    /// A number that changes whenever the page list does: by an edit, undo, or redo.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub fn is_modified(&self) -> bool {
        self.pages != self.saved
    }

    /// Records that `pages` were written to disk. The caller passes the page list it saved,
    /// because the user may have edited the document while the save ran.
    pub fn mark_saved(&mut self, pages: Vec<PageRef>) {
        self.saved = pages;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Every source this document can reach, including through undo and redo.
    pub fn sources(&self) -> impl Iterator<Item = SourceId> + '_ {
        std::iter::once(&self.pages)
            .chain(std::iter::once(&self.saved))
            .chain(self.undo.iter())
            .chain(self.redo.iter())
            .flatten()
            .map(|p| p.source)
    }

    /// The sources of the pages shown now and of those one undo or one redo away. The app does
    /// not park these, so an undo or redo just made can be taken back without a file read.
    pub fn sources_at_hand(&self) -> impl Iterator<Item = SourceId> + '_ {
        std::iter::once(&self.pages)
            .chain(self.undo.last())
            .chain(self.redo.last())
            .flatten()
            .map(|p| p.source)
    }

    /// Applies an edit as one undoable step. Returns the positions of the affected pages
    /// after the edit (empty for a delete), so the caller can select them. An edit that
    /// leaves the pages as they were, such as dropping pages where they started, is not
    /// recorded.
    pub fn apply(&mut self, edit: &Edit) -> Result<Vec<usize>, EditError> {
        let (pages, affected) = edited(&self.pages, edit)?;
        if pages == self.pages {
            return Ok(affected);
        }
        let before = std::mem::replace(&mut self.pages, pages);
        self.undo.push(before);
        self.redo.clear();
        self.revision += 1;
        Ok(affected)
    }

    pub fn undo(&mut self) -> bool {
        let changed = step(&mut self.undo, &mut self.redo, &mut self.pages);
        self.revision += u64::from(changed);
        changed
    }

    pub fn redo(&mut self) -> bool {
        let changed = step(&mut self.redo, &mut self.undo, &mut self.pages);
        self.revision += u64::from(changed);
        changed
    }
}

fn step(from: &mut Vec<Vec<PageRef>>, to: &mut Vec<Vec<PageRef>>, pages: &mut Vec<PageRef>) -> bool {
    let Some(previous) = from.pop() else {
        return false;
    };
    to.push(std::mem::replace(pages, previous));
    true
}

/// Sorted, de-duplicated, range-checked page positions.
fn checked(positions: &[usize], len: usize) -> Result<Vec<usize>, EditError> {
    if positions.is_empty() {
        return Err(EditError::NoPages);
    }
    let mut sorted = positions.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    match sorted.iter().find(|&&p| p >= len) {
        Some(&page) => Err(EditError::PageOutOfRange { page, len }),
        None => Ok(sorted),
    }
}

fn check_position(at: usize, len: usize) -> Result<(), EditError> {
    if at > len {
        return Err(EditError::PositionOutOfRange { at, len });
    }
    Ok(())
}

fn edited(pages: &[PageRef], edit: &Edit) -> Result<(Vec<PageRef>, Vec<usize>), EditError> {
    let len = pages.len();
    match edit {
        Edit::Move { pages: moved, to } => {
            let moved = checked(moved, len)?;
            check_position(*to, len)?;
            Ok(move_pages(pages, &moved, *to))
        }
        Edit::Delete { pages: deleted } => {
            let deleted = checked(deleted, len)?;
            if deleted.len() == len {
                return Err(EditError::WouldRemoveAllPages);
            }
            let kept = (0..len).filter(|i| deleted.binary_search(i).is_err());
            Ok((kept.map(|i| pages[i]).collect(), Vec::new()))
        }
        Edit::Rotate { pages: rotated, turns } => {
            let rotated = checked(rotated, len)?;
            let mut result = pages.to_vec();
            for &i in &rotated {
                let page = &mut result[i];
                page.turns = (i32::from(page.turns) + turns.rem_euclid(4)).rem_euclid(4) as u8;
            }
            Ok((result, rotated))
        }
        Edit::Insert { pages: inserted, at } => {
            if inserted.is_empty() {
                return Err(EditError::NoPages);
            }
            check_position(*at, len)?;
            let mut result = pages.to_vec();
            result.splice(*at..*at, inserted.iter().copied());
            Ok((result, (*at..*at + inserted.len()).collect()))
        }
        Edit::Swap { from, to } => swap(pages, *from, *to),
    }
}

fn swap(pages: &[PageRef], from: SourceId, to: SourceId) -> Result<(Vec<PageRef>, Vec<usize>), EditError> {
    let affected: Vec<usize> = (0..pages.len()).filter(|&i| pages[i].source == from).collect();
    if affected.is_empty() {
        return Err(EditError::NoPages);
    }
    let mut result = pages.to_vec();
    for &i in &affected {
        result[i].source = to;
    }
    Ok((result, affected))
}

fn move_pages(pages: &[PageRef], moved: &[usize], to: usize) -> (Vec<PageRef>, Vec<usize>) {
    let block: Vec<PageRef> = moved.iter().map(|&i| pages[i]).collect();
    let mut rest: Vec<PageRef> = (0..pages.len())
        .filter(|i| moved.binary_search(i).is_err())
        .map(|i| pages[i])
        .collect();
    let at = to - moved.iter().filter(|&&i| i < to).count();
    rest.splice(at..at, block);
    (rest, (at..at + moved.len()).collect())
}

#[cfg(test)]
mod tests;
