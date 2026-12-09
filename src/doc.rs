//! The page list of one open document and the edits that change it.
//!
//! A document is a list of references to pages in loaded source PDFs. Edits change only this
//! list, so they are cheap and easy to undo. The real PDF is built when the document is saved.
//! Buttons, drag and drop, and the AI assistant all change documents through [`Edit`].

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
        Ok(affected)
    }

    pub fn undo(&mut self) -> bool {
        step(&mut self.undo, &mut self.redo, &mut self.pages)
    }

    pub fn redo(&mut self) -> bool {
        step(&mut self.redo, &mut self.undo, &mut self.pages)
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
    }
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
mod tests {
    use super::*;

    /// A document with pages labelled by their source index: page `n` is `PageRef::new(0, n)`.
    fn doc(len: u32) -> Document {
        Document::from_file((0..len).map(|i| PageRef::new(0, i)).collect())
    }

    fn order(doc: &Document) -> Vec<u32> {
        doc.pages().iter().map(|p| p.index).collect()
    }

    #[test]
    fn edits_reorder_pages_and_report_affected_positions() {
        let cases: Vec<(&str, Edit, Vec<u32>, Vec<usize>)> = vec![
            (
                "move one page to the front",
                Edit::Move { pages: vec![3], to: 0 },
                vec![3, 0, 1, 2, 4],
                vec![0],
            ),
            (
                "move one page to the end",
                Edit::Move { pages: vec![0], to: 5 },
                vec![1, 2, 3, 4, 0],
                vec![4],
            ),
            (
                "move a page down one place",
                Edit::Move { pages: vec![1], to: 3 },
                vec![0, 2, 1, 3, 4],
                vec![2],
            ),
            (
                "move onto itself changes nothing",
                Edit::Move { pages: vec![2], to: 2 },
                vec![0, 1, 2, 3, 4],
                vec![2],
            ),
            (
                "move scattered pages as a block",
                Edit::Move {
                    pages: vec![4, 0, 2],
                    to: 2,
                },
                vec![1, 0, 2, 4, 3],
                vec![1, 2, 3],
            ),
            (
                "delete pages in any order",
                Edit::Delete { pages: vec![3, 1, 3] },
                vec![0, 2, 4],
                vec![],
            ),
            (
                "insert at the start",
                Edit::Insert {
                    pages: vec![PageRef::new(0, 9)],
                    at: 0,
                },
                vec![9, 0, 1, 2, 3, 4],
                vec![0],
            ),
            (
                "insert at the end",
                Edit::Insert {
                    pages: vec![PageRef::new(0, 8), PageRef::new(0, 9)],
                    at: 5,
                },
                vec![0, 1, 2, 3, 4, 8, 9],
                vec![5, 6],
            ),
            (
                "rotate keeps the order",
                Edit::Rotate {
                    pages: vec![1],
                    turns: 1,
                },
                vec![0, 1, 2, 3, 4],
                vec![1],
            ),
        ];
        for (name, edit, expected, affected) in cases {
            let mut d = doc(5);
            assert_eq!(d.apply(&edit).as_deref(), Ok(affected.as_slice()), "{name}");
            assert_eq!(order(&d), expected, "{name}");
        }
    }

    #[test]
    fn invalid_edits_are_rejected_without_changing_the_document() {
        let cases = vec![
            (Edit::Move { pages: vec![], to: 0 }, EditError::NoPages),
            (
                Edit::Move { pages: vec![5], to: 0 },
                EditError::PageOutOfRange { page: 5, len: 5 },
            ),
            (
                Edit::Move { pages: vec![0], to: 6 },
                EditError::PositionOutOfRange { at: 6, len: 5 },
            ),
            (
                Edit::Delete {
                    pages: vec![0, 1, 2, 3, 4],
                },
                EditError::WouldRemoveAllPages,
            ),
            (
                Edit::Rotate {
                    pages: vec![7],
                    turns: 1,
                },
                EditError::PageOutOfRange { page: 7, len: 5 },
            ),
            (Edit::Insert { pages: vec![], at: 0 }, EditError::NoPages),
            (
                Edit::Insert {
                    pages: vec![PageRef::new(0, 0)],
                    at: 9,
                },
                EditError::PositionOutOfRange { at: 9, len: 5 },
            ),
        ];
        for (edit, error) in cases {
            let mut d = doc(5);
            assert_eq!(d.apply(&edit), Err(error), "{edit:?}");
            assert_eq!(order(&d), vec![0, 1, 2, 3, 4]);
            assert!(!d.can_undo() && !d.is_modified());
        }
    }

    #[test]
    fn rotation_wraps_in_both_directions() {
        let mut d = doc(1);
        for (turns, expected) in [(1, 1), (2, 3), (1, 0), (-1, 3), (-6, 1)] {
            d.apply(&Edit::Rotate { pages: vec![0], turns }).unwrap();
            assert_eq!(d.pages()[0].turns, expected, "after {turns} turns");
        }
    }

    #[test]
    fn undo_and_redo_walk_the_history() {
        let mut d = doc(3);
        d.apply(&Edit::Delete { pages: vec![0] }).unwrap();
        d.apply(&Edit::Move { pages: vec![1], to: 0 }).unwrap();
        assert_eq!(order(&d), vec![2, 1]);
        // Each step: the history move, whether it changed anything, the page order, modified.
        type Step = (fn(&mut Document) -> bool, bool, Vec<u32>, bool);
        let steps: [Step; 4] = [
            (Document::undo, true, vec![1, 2], true),
            (Document::undo, true, vec![0, 1, 2], false),
            (Document::undo, false, vec![0, 1, 2], false),
            (Document::redo, true, vec![1, 2], true),
        ];
        for (i, (step, changed, expected, modified)) in steps.into_iter().enumerate() {
            let result = (step(&mut d), order(&d), d.is_modified());
            assert_eq!(result, (changed, expected, modified), "step {i}");
        }
    }

    #[test]
    fn saving_and_new_edits_update_the_modified_state_and_redo() {
        let mut d = doc(3);
        d.apply(&Edit::Delete { pages: vec![0] }).unwrap();
        d.undo();
        let snapshot = d.pages().to_vec();
        d.apply(&Edit::Delete { pages: vec![0] }).unwrap();
        d.mark_saved(snapshot);
        assert!(d.is_modified(), "an edit made while saving stays unsaved");
        d.undo();
        assert!(!d.is_modified());

        d.apply(&Edit::Rotate {
            pages: vec![0],
            turns: 1,
        })
        .unwrap();
        assert!(!d.can_redo(), "a new edit clears redo");
    }

    #[test]
    fn sources_include_pages_reachable_through_undo() {
        let mut d = doc(1);
        d.apply(&Edit::Insert {
            pages: vec![PageRef::new(7, 0)],
            at: 1,
        })
        .unwrap();
        d.undo();
        let mut sources: Vec<_> = d.sources().collect();
        sources.sort_unstable();
        sources.dedup();
        assert_eq!(sources, vec![0, 7]);
    }

    #[test]
    fn unsaved_documents_start_modified() {
        assert!(Document::unsaved(vec![PageRef::new(0, 0)]).is_modified());
    }

    #[test]
    fn an_edit_that_changes_nothing_adds_no_undo_step() {
        let mut d = doc(3);
        let affected = d.apply(&Edit::Move { pages: vec![1], to: 1 });
        assert_eq!(affected, Ok(vec![1]));
        assert!(!d.can_undo());
    }
}
