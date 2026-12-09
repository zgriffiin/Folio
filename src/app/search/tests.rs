use super::*;

fn pages(n: u32) -> Vec<PageRef> {
    (0..n).map(|i| PageRef::new(0, i)).collect()
}

/// A search whose pages `0..counts.len()` have `counts` matches, over `pages`.
fn searched(pages: &[PageRef], counts: &[usize]) -> Search {
    let mut search = Search::new();
    search.query = Query::new("x");
    for (&page, &count) in pages.iter().zip(counts) {
        search.results.insert(key(page), vec![0..1; count]);
    }
    search.rebuild(pages);
    search
}

#[test]
fn next_and_previous_walk_the_matches_in_page_order_and_wrap() {
    let pages = pages(4);
    let mut search = searched(&pages, &[2, 0, 1, 0]);
    search.choose(&pages, 1);
    assert_eq!(
        search.current(),
        Some((2, 0)),
        "starts at the first match from the view"
    );
    let mut seen = Vec::new();
    for _ in 0..4 {
        search.go(&pages, true);
        seen.push(search.current().unwrap());
    }
    assert_eq!(seen, [(0, 0), (0, 1), (2, 0), (0, 0)]);
    search.go(&pages, false);
    assert_eq!(search.current(), Some((2, 0)), "back over the wrap");
    assert_eq!(search.summary().as_deref(), Some("3 of 3 matches"));
}

#[test]
fn the_current_match_follows_its_page_when_pages_change() {
    let pages = pages(4);
    let mut search = searched(&pages, &[1, 1, 1, 1]);
    search.go(&pages, true);
    search.go(&pages, true);
    assert_eq!(search.summary().as_deref(), Some("2 of 4 matches"));
    // The first page is deleted: the same page is now the first, and the count is 3.
    search.rebuild(&pages[1..]);
    assert_eq!(search.summary().as_deref(), Some("1 of 3 matches"));
    // The current match's page is deleted: nothing is current until one is chosen.
    search.rebuild(&pages[2..]);
    assert_eq!(search.summary().as_deref(), Some("2 matches"));
    search.choose(&pages[2..], 0);
    assert_eq!(search.summary().as_deref(), Some("1 of 2 matches"));
}

#[test]
fn the_summary_tells_how_far_the_search_is() {
    let pages = pages(3);
    let mut search = Search::new();
    assert_eq!(search.summary(), None, "no phrase");
    search.query = Query::new("x");
    search.pending.push_back(pages[0]);
    assert_eq!(search.summary().as_deref(), Some("Searching…"));
    search.results.insert(key(pages[1]), vec![0..1; 1]);
    search.rebuild(&pages);
    assert_eq!(search.summary().as_deref(), Some("1 match so far…"));
    search.pending.clear();
    search.go(&pages, true);
    assert_eq!(search.summary().as_deref(), Some("1 of 1 match"));
    search.results.clear();
    search.rebuild(&pages);
    assert_eq!(search.summary().as_deref(), Some("No matches"));
}
