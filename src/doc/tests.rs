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

/// Four swaps make copies 1 to 4 of source 0. With copy 2 shown, copies 1 and 3, one step away,
/// are at hand, and copies 0 and 4 are not.
#[test]
fn sources_at_hand_are_those_one_step_away() {
    let mut d = doc(1);
    for to in 1..=4 {
        d.apply(&Edit::Swap { from: to - 1, to }).unwrap();
    }
    d.undo();
    d.undo();
    let mut at_hand: Vec<_> = d.sources_at_hand().collect();
    at_hand.sort_unstable();
    assert_eq!(at_hand, vec![1, 2, 3]);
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

#[test]
fn a_swap_shows_every_page_of_a_source_from_its_changed_copy() {
    let turned = PageRef {
        turns: 1,
        ..PageRef::new(1, 2)
    };
    let pages = vec![PageRef::new(1, 0), PageRef::new(2, 0), turned, PageRef::new(1, 0)];
    // (from, to, pages after, affected, or None when the edit is refused)
    let cases = [
        (
            1,
            3,
            Some(vec![
                PageRef::new(3, 0),
                PageRef::new(2, 0),
                PageRef { source: 3, ..turned },
                PageRef::new(3, 0),
            ]),
            vec![0, 2, 3],
        ),
        (
            2,
            3,
            Some(vec![PageRef::new(1, 0), PageRef::new(3, 0), turned, PageRef::new(1, 0)]),
            vec![1],
        ),
        (5, 3, None, vec![]),
    ];
    for (from, to, expected, affected) in cases {
        let mut doc = Document::from_file(pages.clone());
        let result = doc.apply(&Edit::Swap { from, to });
        match expected {
            Some(after) => {
                assert_eq!(result, Ok(affected), "{from} -> {to}");
                assert_eq!(doc.pages(), after.as_slice());
                assert!(doc.undo());
                assert_eq!(doc.pages(), pages.as_slice(), "undo brings the old source back");
            }
            None => assert_eq!(result, Err(EditError::NoPages)),
        }
    }
}
