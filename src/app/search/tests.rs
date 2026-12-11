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
fn a_page_asked_for_that_leaves_the_document_is_not_waited_for() {
    // Its PDF can be let go with it, and then its text never comes.
    let pages = pages(3);
    let mut search = Search::new();
    search.query = Query::new("x");
    search.reading.extend([pages[0], pages[2]]);
    search.refresh(&pages[..2], 1, 0);
    assert_eq!(search.reading, [pages[0]]);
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

#[test]
fn the_current_match_stays_on_its_copy_of_a_page_that_is_in_the_document_twice() {
    // Page 0 is also the fourth page, turned: the same source page twice.
    let mut pages = pages(3);
    pages.push(PageRef { turns: 1, ..pages[0] });
    let mut search = searched(&pages, &[1, 1, 1, 1]);
    for _ in 0..4 {
        search.go(&pages, true);
    }
    assert_eq!(search.current(), Some((3, 0)), "on the second copy");
    // An edit such as a rotation counts the pages again.
    search.rebuild(&pages);
    assert_eq!(search.current(), Some((3, 0)), "still on the second copy");
    assert_eq!(search.summary().as_deref(), Some("4 of 4 matches"));
    search.go(&pages, true);
    assert_eq!(
        search.current(),
        Some((0, 0)),
        "Enter goes on to the first copy, and stays there"
    );
    search.rebuild(&pages);
    assert_eq!(search.current(), Some((0, 0)));
}

#[test]
fn a_full_search_shows_at_most_the_limit() {
    // A page with matches that is in the document twice counts twice: 10,300 in all.
    let pages = [PageRef::new(0, 0), PageRef::new(0, 1), PageRef::new(0, 0)];
    let mut search = searched(&pages, &[2_650, 5_000]);
    assert_eq!(search.summary().as_deref(), Some("10,300 matches"));
    search.full = true;
    assert_eq!(search.summary().as_deref(), Some("10,000+ matches"));
}

fn stored(search: &Search) -> usize {
    search.results.values().map(Vec::len).sum()
}

/// A search over four pages whose first two pages, with 6,000 and 3,000 matches, were read.
fn two_pages_read() -> (Vec<PageRef>, Search) {
    let pages = pages(4);
    let mut search = Search::new();
    search.query = Query::new("x");
    for (&page, count) in pages.iter().zip([6_000, 3_000]) {
        let kept = search.keep(vec![0..1; count]);
        search.results.insert(key(page), kept);
    }
    (pages, search)
}

#[test]
fn matches_of_deleted_pages_count_toward_the_limit_and_come_back_with_an_undo() {
    let (pages, mut search) = two_pages_read();
    search.refresh(&pages[1..], 1, 0);
    // The deleted page's 6,000 matches still take room while there is room for them.
    let kept = search.keep(vec![0..1; 500]);
    search.results.insert(key(pages[2]), kept);
    assert_eq!(stored(&search), 9_500);
    // Undo: the page's matches are back at once, and nothing is read again but the last page.
    search.refresh(&pages, 2, 0);
    assert_eq!(search.pending, [pages[3]]);
    search.pending.clear();
    search.rebuild(&pages);
    assert_eq!(search.summary().as_deref(), Some("9,500 matches"));
}

#[test]
fn a_running_search_lets_go_of_deleted_pages_before_it_stops_at_the_limit() {
    let pages = pages(3);
    let mut search = Search::new();
    search.query = Query::new("x");
    search.results.insert(key(pages[0]), vec![0..1; 6_000]);
    // The first page is deleted while the other two are still to read.
    search.refresh(&pages[1..], 1, 0);
    let kept = search.keep(vec![0..1; 3_000]);
    search.results.insert(key(pages[1]), kept);
    let kept = search.keep(vec![0..1; 4_000]);
    assert_eq!(kept.len(), 4_000, "the deleted page's matches made room");
    assert!(!search.full);
}

#[test]
fn a_full_search_lets_go_of_deleted_pages_and_goes_on() {
    let (pages, mut search) = two_pages_read();
    let kept = search.keep(vec![0..1; 4_000]);
    search.results.insert(key(pages[2]), kept);
    assert!(search.full, "the third page filled the search");
    search.refresh(&pages[1..], 1, 0);
    assert!(!search.full);
    assert_eq!(stored(&search), 4_000);
    assert_eq!(search.pending, [pages[3]]);
}

/// A document with exactly the limit of matches is not "more than" the limit after an edit.
#[test]
fn exactly_the_limit_stays_exact_after_an_edit() {
    let pages = pages(2);
    let mut search = Search::new();
    search.query = Query::new("x");
    for (&page, count) in pages.iter().zip([6_000, 4_000]) {
        search.results.insert(key(page), vec![0..1; count]);
    }
    search.refresh(&pages, 1, 0);
    search.refresh(&pages, 2, 0);
    search.rebuild(&pages);
    assert!(!search.full, "exactly the limit is not more than it");
    assert_eq!(search.summary().as_deref(), Some("10,000 matches"));
}

#[test]
fn a_current_match_past_the_end_of_a_page_read_again_is_dropped() {
    let pages = pages(3);
    let mut search = searched(&pages, &[1, 5, 1]);
    search.current = Some((key(pages[1]), 4));
    search.rebuild(&pages);
    assert_eq!(search.current(), Some((1, 4)));
    // The page was cut short when the search was full; it is read again with fewer matches.
    (search.full, search.cut, search.kept) = (true, Some(key(pages[1])), 7);
    search.refresh(&pages, 1, 0);
    search.results.insert(key(pages[1]), vec![0..1; 2]);
    search.pending.clear();
    search.rebuild(&pages);
    assert_eq!(search.current(), None);
    assert_eq!(search.place, None);
    assert_eq!(search.summary().as_deref(), Some("4 matches"));
}

#[test]
fn a_cut_page_that_stays_in_the_document_is_read_again_in_full() {
    let pages = pages(3);
    let mut search = Search::new();
    search.query = Query::new("x");
    // The first page keeps 6,000 matches, the second is cut to 4,000 of its 5,000.
    search.results.insert(key(pages[0]), vec![0..1; 6_000]);
    search.kept = 6_000;
    let kept = search.keep(vec![0..1; 5_000]);
    assert_eq!(kept.len(), 4_000);
    search.results.insert(key(pages[1]), kept);
    search.cut = Some(key(pages[1]));
    assert!(search.full);
    // The first page is deleted: the search goes on, and reads the cut page again.
    search.refresh(&pages[1..], 1, 0);
    assert!(!search.full);
    assert_eq!(search.pending, [pages[1], pages[2]]);
    let kept = search.keep(vec![0..1; 5_000]);
    assert_eq!(kept.len(), 5_000, "the full count, not the shortened one");
    search.results.insert(key(pages[1]), kept);
    search.rebuild(&pages[1..]);
    assert_eq!(search.counts, [5_000, 0]);
    assert_eq!(search.kept, 5_000);
}

#[test]
fn enter_while_typing_pauses_searches_at_once_and_still_goes_on() {
    let pages = pages(3);
    let mut search = searched(&pages, &[1, 1, 1]);
    search.go(&pages, true);
    // A trailing space does not change the phrase, so Enter must still go to the next match.
    search.text = "x ".into();
    search.typed();
    search.go_now(&pages, 0, 0, true);
    assert!(search.due.is_none(), "the phrase was searched for at once");
    assert_eq!(search.summary().as_deref(), Some("2 of 3 matches"));
    // A new phrase starts a new search, which shows its first match when it has one.
    search.text = "y".into();
    search.typed();
    search.go_now(&pages, 0, 0, true);
    assert!(search.due.is_none());
    assert_eq!(search.summary().as_deref(), Some("Searching…"));
}
