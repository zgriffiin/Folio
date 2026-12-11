//! Property tests for the page model: random sequences of edits, undos, redos and saves,
//! checked against the rules each edit promises and a simple model of the history.
//! The seed is fixed, so every run checks the same cases; a failure prints the shortest
//! sequence that still breaks a rule.

use folio::doc::{Document, Edit, PageRef};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

#[derive(Clone, Debug)]
enum Op {
    Apply(Edit),
    Undo,
    Redo,
    Save,
}

/// Positions and insertion points reach past the end of the list, so invalid edits occur too.
fn positions() -> impl Strategy<Value = Vec<usize>> {
    prop::collection::vec(0..10usize, 0..5)
}

fn page() -> impl Strategy<Value = PageRef> {
    (1..4u32, 0..20u32, 0..4u8).prop_map(|(source, index, turns)| PageRef { source, index, turns })
}

/// Mostly the small turns the UI sends, plus the extremes any caller of `Document::apply`
/// could pass.
fn turns() -> impl Strategy<Value = i32> {
    prop_oneof![-8..8i32, Just(i32::MAX), Just(i32::MIN), any::<i32>()]
}

fn edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        (positions(), 0..12usize).prop_map(|(pages, to)| Edit::Move { pages, to }),
        positions().prop_map(|pages| Edit::Delete { pages }),
        (positions(), turns()).prop_map(|(pages, turns)| Edit::Rotate { pages, turns }),
        (prop::collection::vec(page(), 0..4), 0..12usize).prop_map(|(pages, at)| Edit::Insert { pages, at }),
        (1..5u32, 1..5u32).prop_map(|(from, to)| Edit::Swap { from, to }),
    ]
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => edit().prop_map(Op::Apply),
        1 => Just(Op::Undo),
        1 => Just(Op::Redo),
        1 => Just(Op::Save),
    ]
}

fn unique(positions: &[usize]) -> Vec<usize> {
    let mut sorted = positions.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    sorted
}

/// Whether the document must reject the edit.
fn invalid(pages: &[PageRef], edit: &Edit) -> bool {
    let len = pages.len();
    let bad = |positions: &[usize]| positions.is_empty() || positions.iter().any(|&p| p >= len);
    match edit {
        Edit::Move { pages, to } => bad(pages) || *to > len,
        Edit::Delete { pages } => bad(pages) || unique(pages).len() == len,
        Edit::Rotate { pages, .. } => bad(pages),
        Edit::Insert { pages, at } => pages.is_empty() || *at > len,
        Edit::Swap { from, .. } => !pages.iter().any(|p| p.source == *from),
    }
}

/// Checks the result of a valid edit against what the edit promises.
fn check_edit(before: &[PageRef], edit: &Edit, after: &[PageRef], affected: &[usize]) {
    match edit {
        Edit::Move { pages, to } => check_move(before, &unique(pages), *to, after, affected),
        Edit::Delete { pages } => {
            let gone = unique(pages);
            let kept: Vec<_> = (0..before.len())
                .filter(|i| !gone.contains(i))
                .map(|i| before[i])
                .collect();
            assert_eq!(after, kept.as_slice(), "delete keeps the other pages in order");
            assert!(affected.is_empty());
        }
        Edit::Rotate { pages, turns } => check_rotate(before, &unique(pages), *turns, after, affected),
        Edit::Insert { pages, at } => {
            let expected: Vec<_> = before[..*at]
                .iter()
                .chain(pages)
                .chain(&before[*at..])
                .copied()
                .collect();
            assert_eq!(after, expected.as_slice(), "insert");
            assert_eq!(affected, (*at..at + pages.len()).collect::<Vec<_>>().as_slice());
        }
        Edit::Swap { from, to } => {
            let expected: Vec<_> = before
                .iter()
                .map(|&p| {
                    if p.source == *from {
                        PageRef { source: *to, ..p }
                    } else {
                        p
                    }
                })
                .collect();
            assert_eq!(after, expected.as_slice(), "swap");
            let swapped: Vec<_> = (0..before.len()).filter(|&i| before[i].source == *from).collect();
            assert_eq!(affected, swapped.as_slice());
        }
    }
}

/// Rotated pages turn by `turns` (counted without overflow); everything else stays the same.
fn check_rotate(before: &[PageRef], rotated: &[usize], turns: i32, after: &[PageRef], affected: &[usize]) {
    assert_eq!(after.len(), before.len());
    for (i, (old, new)) in before.iter().zip(after).enumerate() {
        let extra = if rotated.contains(&i) { i64::from(turns) } else { 0 };
        let expected = (i64::from(old.turns) + extra).rem_euclid(4);
        assert_eq!(
            (new.source, new.index, i64::from(new.turns)),
            (old.source, old.index, expected)
        );
    }
    assert_eq!(affected, rotated);
}

/// The moved pages form one block, in their old order; pages that were before the insertion
/// point stay before the block and the rest stay after it, each group in its old order.
fn check_move(before: &[PageRef], moved: &[usize], to: usize, after: &[PageRef], affected: &[usize]) {
    let block: Vec<_> = moved.iter().map(|&i| before[i]).collect();
    let stay = |range: std::ops::Range<usize>| -> Vec<PageRef> {
        range.filter(|i| !moved.contains(i)).map(|i| before[i]).collect()
    };
    let head = stay(0..to);
    let start = head.len();
    let expected: Vec<_> = head.into_iter().chain(block).chain(stay(to..before.len())).collect();
    assert_eq!(after, expected.as_slice(), "move");
    assert_eq!(affected, (start..start + moved.len()).collect::<Vec<_>>().as_slice());
}

/// The expected history: every distinct page list in order, and the current position in it.
struct Model {
    states: Vec<Vec<PageRef>>,
    at: usize,
    saved: Vec<PageRef>,
}

impl Model {
    fn current(&self) -> &[PageRef] {
        &self.states[self.at]
    }

    fn run(&mut self, doc: &mut Document, op: &Op) {
        match op {
            Op::Apply(edit) => self.apply(doc, edit),
            Op::Undo => {
                assert_eq!(doc.undo(), self.at > 0, "undo reports whether it changed anything");
                self.at = self.at.saturating_sub(1);
            }
            Op::Redo => {
                let can = self.at + 1 < self.states.len();
                assert_eq!(doc.redo(), can, "redo reports whether it changed anything");
                self.at += usize::from(can);
            }
            Op::Save => {
                self.saved = self.current().to_vec();
                doc.mark_saved(self.saved.clone());
            }
        }
    }

    fn apply(&mut self, doc: &mut Document, edit: &Edit) {
        let before = self.current().to_vec();
        let result = doc.apply(edit);
        assert_eq!(
            result.is_err(),
            invalid(&before, edit),
            "{edit:?} on {} pages: {result:?}",
            before.len()
        );
        let Ok(affected) = result else { return };
        check_edit(&before, edit, doc.pages(), &affected);
        if doc.pages() != before {
            self.states.truncate(self.at + 1);
            self.states.push(doc.pages().to_vec());
            self.at += 1;
        }
    }

    fn check(&self, doc: &Document) {
        assert_eq!(doc.pages(), self.current(), "page list matches the history");
        assert!(!doc.is_empty(), "a document always keeps a page");
        assert_eq!(doc.can_undo(), self.at > 0);
        assert_eq!(doc.can_redo(), self.at + 1 < self.states.len());
        assert_eq!(doc.is_modified(), self.current() != self.saved.as_slice());
    }
}

fn config() -> Config {
    Config {
        cases: 2000,
        rng_seed: RngSeed::Fixed(2026),
        failure_persistence: None,
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn edits_undo_and_redo_keep_their_promises(len in 1..8u32, ops in prop::collection::vec(op(), 1..40)) {
        let pages: Vec<_> = (0..len).map(|i| PageRef::new(0, i)).collect();
        let mut doc = Document::from_file(pages.clone());
        let mut model = Model { states: vec![pages.clone()], at: 0, saved: pages };
        for op in &ops {
            model.run(&mut doc, op);
            model.check(&doc);
        }
    }
}
