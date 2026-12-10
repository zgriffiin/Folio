//! End-to-end tests of text selection: drive the page view with the pointer and keyboard as a
//! user would, and check what Folio copies to the clipboard.

mod common;

use common::*;
use egui::{CursorIcon, Event, Key, Modifiers, PointerButton, Pos2, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::App;
use folio::engine::PageSize;
use folio::text::{PageSlice, PageText, TextChar, copy_text};
use std::time::{Duration, Instant};

/// Two pages: a paragraph that wraps, a second paragraph, and a line on page 2.
const PAGE_1: &[(f32, f32, f32, &str)] = &[
    (72.0, 60.0, 12.0, "Folio selects text the way"),
    (72.0, 76.0, 12.0, "you expect it to."),
    (72.0, 110.0, 12.0, "A second paragraph here."),
];
const PAGE_2: &[(f32, f32, f32, &str)] = &[(72.0, 60.0, 12.0, "Across the page break.")];

/// Opens the two pages; both are in view.
fn load(test: &str) -> Harness<'static, App> {
    let size = PageSize {
        width: 612.0,
        height: 260.0,
    };
    let mut harness = start(vec![make_text_pdf(test, size, &[PAGE_1, PAGE_2])]);
    wait_for(&mut harness, "Viewer page 1");
    wait_for(&mut harness, "Viewer page 2");
    harness
}

fn open(test: &str) -> Harness<'static, App> {
    let mut harness = load(test);
    // The text is ready when the pointer shows a text cursor over it.
    harness.hover_at(at(&harness, 1, 80.0, 56.0));
    wait_until(&mut harness, "the text of page 1", |h| {
        h.output().platform_output.cursor_icon == CursorIcon::Text
    });
    harness
}

/// Clicks `times` times in quick succession at `pos`.
fn click(harness: &mut Harness<'_, App>, pos: Pos2, times: usize) {
    harness.hover_at(pos);
    harness.step();
    for _ in 0..times {
        button(harness, pos, PointerButton::Primary, true);
        button(harness, pos, PointerButton::Primary, false);
    }
    harness.run_steps(2);
}

#[test]
fn closing_a_tab_while_its_copy_waits_for_text_stops_waiting() {
    let size = PageSize {
        width: 612.0,
        height: 260.0,
    };
    // Pages below the view have no text read yet, so the copy has to wait for them.
    let mut harness = start(vec![make_text_pdf("text-close", size, &[PAGE_1; 8])]);
    wait_for(&mut harness, "Viewer page 1");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    harness.event(Event::Copy);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::W);
    harness.step();
    assert!(harness.query_by_label("Viewer page 1").is_none(), "the tab closed");
    wait_until(&mut harness, "the copy to stop waiting", |h| !h.state().is_busy());
}

#[test]
fn dragging_selects_text_across_pages() {
    let mut harness = open("text-drag");
    // From just before "Folio" to just after "Across" on page 2.
    let (from, to) = (at(&harness, 1, 70.0, 56.0), at(&harness, 2, 109.5, 56.0));
    drag(&mut harness, from, to);
    assert_eq!(
        copy(&mut harness).as_deref(),
        Some("Folio selects text the way you expect it to.\nA second paragraph here.\nAcross")
    );
}

/// Four pages of a book: odd pages have the book's title at the top left, even pages the
/// chapter's at the top right, and each page has its number at the bottom.
const BOOK: [&[(f32, f32, f32, &str)]; 4] = [
    &[
        (72.0, 20.0, 9.0, "Book Title"),
        (72.0, 60.0, 12.0, "We ran it for a week and the results"),
        (300.0, 250.0, 9.0, "1"),
    ],
    &[
        (400.0, 20.0, 9.0, "Chapter 3 Methods"),
        (72.0, 60.0, 12.0, "show that it works."),
        (300.0, 250.0, 9.0, "2"),
    ],
    &[
        (72.0, 20.0, 9.0, "Book Title"),
        (72.0, 60.0, 12.0, "More text."),
        (300.0, 250.0, 9.0, "3"),
    ],
    &[
        (400.0, 20.0, 9.0, "Chapter 3 Methods"),
        (72.0, 60.0, 12.0, "More text."),
        (300.0, 250.0, 9.0, "4"),
    ],
];

#[test]
fn copying_across_pages_leaves_out_headers_found_on_pages_around_the_selection() {
    let size = PageSize {
        width: 612.0,
        height: 260.0,
    };
    let mut harness = start(vec![make_text_pdf("text-book", size, &BOOK)]);
    wait_for(&mut harness, "Viewer page 2");
    harness.hover_at(at(&harness, 1, 80.0, 56.0));
    wait_until(&mut harness, "the text of page 1", |h| {
        h.output().platform_output.cursor_icon == CursorIcon::Text
    });
    // Page 4 is out of view, so its text is read only when the copy asks for it, after the
    // text of the selected pages. Only page 4 repeats the header of page 2.
    let window = harness.ctx.content_rect();
    let page_4 = harness.query_by_label("Viewer page 4").map(|n| n.rect());
    assert!(page_4.is_none_or(|r| !r.intersects(window)), "page 4 is out of view");
    let (from, to) = (at(&harness, 1, 70.0, 56.0), at(&harness, 2, 250.0, 58.0));
    drag(&mut harness, from, to);
    assert_eq!(
        copy(&mut harness).as_deref(),
        Some("We ran it for a week and the results show that it works.")
    );
}

/// A page with lines in its top and bottom margins that are not running lines, and a page
/// after it.
const TWICE: [&[(f32, f32, f32, &str)]; 2] = [
    &[
        (72.0, 20.0, 9.0, "Results"),
        (72.0, 60.0, 12.0, "We ran it for a week."),
        (72.0, 245.0, 9.0, "It worked."),
    ],
    &[(72.0, 60.0, 12.0, "Next part.")],
];

#[test]
fn copying_a_page_that_is_in_the_document_twice_keeps_its_lines() {
    let size = PageSize {
        width: 612.0,
        height: 260.0,
    };
    let text = make_text_pdf("text-twice", size, &TWICE);
    let blank = make_pdfs("text-twice", &[("blank.pdf", &[612.0])]).remove(0);
    let mut harness = start(vec![text, blank]);
    wait_for(&mut harness, "text.pdf");
    wait_for(&mut harness, "blank.pdf");
    // Drag the first page onto blank.pdf twice, then the second page: blank, A, A, B.
    harness.get_by_label("text.pdf").click();
    wait_for(&mut harness, "Page 2");
    let changed = "blank.pdf (unsaved changes)";
    let drags = [
        ("Page 1", "blank.pdf", "Page 2"),
        ("Page 1", changed, "Page 3"),
        ("Page 2", changed, "Page 4"),
    ];
    for (page, target, after) in drags {
        harness.get_by_label("text.pdf").click();
        harness.run_steps(2);
        let (from, to) = (center(&harness, page), center(&harness, target));
        drag(&mut harness, from, to);
        wait_for(&mut harness, after);
    }
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    let page = "Results\nWe ran it for a week.\nIt worked.";
    assert_eq!(copy(&mut harness), Some(format!("{page}\n{page}\nNext part.")));
}

#[test]
fn double_click_selects_a_word_and_triple_click_a_paragraph() {
    let mut harness = open("text-clicks");
    let selects = at(&harness, 1, 110.0, 56.0);
    click(&mut harness, selects, 2);
    assert_eq!(copy(&mut harness).as_deref(), Some("selects"));

    harness.run_steps(30); // Long enough that the next clicks start a new count.
    click(&mut harness, selects, 3);
    assert_eq!(
        copy(&mut harness).as_deref(),
        Some("Folio selects text the way you expect it to.")
    );

    harness.key_press(Key::Escape);
    assert_eq!(copy(&mut harness), None, "Escape cleared the selection");
}

#[test]
fn select_all_and_copy_with_original_line_breaks() {
    let mut harness = open("text-all");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    let page = at(&harness, 1, 300.0, 200.0);
    harness.hover_at(page);
    button(&mut harness, page, PointerButton::Secondary, true);
    button(&mut harness, page, PointerButton::Secondary, false);
    wait_for(&mut harness, "Copy with original line breaks");
    harness.get_by_label("Copy with original line breaks").click();
    assert_eq!(
        copied(&mut harness).as_deref(),
        Some("Folio selects text the way\nyou expect it to.\nA second paragraph here.\nAcross the page break.")
    );
}

#[test]
fn escape_closes_the_menu_before_it_clears_the_selection() {
    let mut harness = open("text-escape");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(2);
    let page = at(&harness, 1, 300.0, 200.0);
    button(&mut harness, page, PointerButton::Secondary, true);
    button(&mut harness, page, PointerButton::Secondary, false);
    wait_for(&mut harness, "Copy with original line breaks");
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert!(
        harness.query_by_label("Copy with original line breaks").is_none(),
        "the menu closed"
    );
    assert!(copy(&mut harness).is_some(), "the selection is kept");
    harness.key_press(Key::Escape);
    assert_eq!(copy(&mut harness), None, "the next Escape clears it");
}

/// The tests above see what Folio copies, but not the Windows clipboard. Without egui-winit's
/// `clipboard` feature, copied text stays inside Folio and other apps cannot paste it. A test
/// against the real clipboard would replace what the developer has copied, so this checks the
/// feature in the build of the app itself (normal dependencies only, not test ones).
#[test]
fn copied_text_goes_to_the_windows_clipboard() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = std::process::Command::new(cargo)
        .args(["tree", "--offline", "-e", "normal,features", "-i", "egui-winit"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo tree runs");
    let tree = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(
        tree.contains("egui-winit feature \"clipboard\""),
        "the app must be built with eframe's `clipboard` feature:\n{tree}"
    );
}

/// A page of about 20,000 characters that runs every step of reading text: three columns of
/// lines with a font switch every 20 characters, a table of numbers, a stamp in the margin,
/// a running header and a page number. The page is turned `turns` quarter turns.
fn large_page(turns: u8) -> PageText {
    let size = vec2(612.0, 792.0);
    let mut chars = Vec::new();
    let mut put = |x: f32, top: f32, text: &str, step: Vec2, rect: Vec2| {
        let mut at = egui::pos2(x, top);
        for (i, ch) in text.chars().enumerate() {
            let r = egui::Rect::from_min_size(at, rect);
            chars.push(TextChar {
                ch,
                rect: folio::text::turn::turn_rect(r, size, turns),
                hyphen: false,
            });
            at += step;
            if i % 20 == 19 || i + 1 == text.chars().count() {
                chars.extend(['\r', '\n'].map(|ch| TextChar {
                    ch,
                    rect: egui::Rect::NOTHING,
                    hyphen: false,
                }));
            }
        }
    };
    let (across, glyph) = (vec2(3.0, 0.0), vec2(3.0, 6.0));
    put(20.0, 20.0, "Journal of Large Examples", across, glyph);
    let line = "word ".repeat(13) + "end.";
    for x in [20.0, 215.0, 410.0] {
        for row in 0..100 {
            put(x, 50.0 + 6.5 * row as f32, &line, across, glyph);
        }
    }
    for x in [20.0, 120.0, 220.0, 320.0, 420.0] {
        for row in 0..20 {
            put(x, 720.0 + 2.5 * row as f32, "1234.5", across, vec2(3.0, 2.0));
        }
    }
    put(
        5.0,
        500.0,
        "arXiv:2401.00001v1 [cs.CL] 1 Jan 2024",
        vec2(0.0, -3.0),
        vec2(6.0, 3.0),
    );
    put(300.0, 775.0, "12", across, glyph);
    PageText::new(chars, folio::text::turn::turned_size(size, turns))
}

/// Reading and copying a large page stays fast; the bound is generous so the test is not
/// flaky on a slow machine.
#[test]
fn reads_and_copies_large_pages_quickly() {
    let started = Instant::now();
    let pages: Vec<PageText> = [0, 1, 0].into_iter().map(large_page).collect();
    let slices: Vec<PageSlice> = pages
        .iter()
        .map(|text| PageSlice {
            text,
            range: 0..text.chars.len(),
        })
        .collect();
    let copied = copy_text(&slices, true);
    let elapsed = started.elapsed();
    println!("read and copied 3 large pages in {elapsed:?}");
    assert!(pages.iter().all(|p| p.chars.len() > 20_000), "each page is large");
    assert!(copied.len() > 60_000, "the copy has the pages' text");
    assert!(elapsed < Duration::from_secs(10), "took {elapsed:?}");
}

/// The characters of a tall page, turned `turns` quarter turns, with `rows` rows of a form:
/// two short labels side by side, then a line across both. Read column by column, each
/// label on the right and each line across starts a column of its own.
fn form(rows: usize, turns: u8) -> (Vec<TextChar>, Vec2) {
    let size = vec2(612.0, 40.0 + 6.0 * rows as f32);
    let mut chars = Vec::new();
    for row in 0..rows {
        let top = 20.0 + 6.0 * row as f32;
        for (left, top, text) in [(20.0, top, "lab"), (25.0, top, "lab"), (20.0, top + 3.0, "labelxyz")] {
            for (i, ch) in text.chars().enumerate() {
                let r = egui::Rect::from_min_size(egui::pos2(left + i as f32, top), vec2(1.0, 2.0));
                chars.push(TextChar {
                    ch,
                    rect: folio::text::turn::turn_rect(r, size, turns),
                    hyphen: false,
                });
            }
            chars.extend(['\r', '\n'].map(|ch| TextChar {
                ch,
                rect: egui::Rect::NOTHING,
                hyphen: false,
            }));
        }
    }
    (chars, folio::text::turn::turned_size(size, turns))
}

/// The shortest of five times to read a page of `rows` rows of [`form`] upright, and of five
/// to read it turned. The reads take turns, so a busy machine slows both alike.
fn read_times(rows: usize) -> (Duration, Duration) {
    let forms = [form(rows, 0), form(rows, 1)];
    let mut shortest = [Duration::MAX; 2];
    for _ in 0..5 {
        for (best, (chars, size)) in shortest.iter_mut().zip(&forms) {
            let started = Instant::now();
            let text = PageText::new(chars.clone(), *size);
            let elapsed = started.elapsed();
            assert_eq!(text.lines.len(), 3 * rows, "each label is a line");
            *best = (*best).min(elapsed);
        }
    }
    (shortest[0], shortest[1])
}

/// Reading a turned page of many lines costs about as much as reading the same page upright:
/// close to linear in its lines. Reading it column by column once grew with the square of
/// them, more than 10 times the upright time at this size.
#[test]
fn reads_a_turned_page_of_many_lines_about_as_fast_as_an_upright_one() {
    let (upright, turned) = read_times(6_000);
    println!("upright {upright:?}, turned {turned:?}");
    assert!(turned < 5 * upright, "upright {upright:?}, turned {turned:?}");
}
