use super::*;
use crate::engine::PageSize;

/// A case name, the pages chosen, and the positions, or how the error starts.
type Case = (&'static str, Which, Result<Vec<usize>, &'static str>);

#[test]
fn chosen_pages_become_positions_in_print_order() {
    let len = 8;
    let selection = [0, 2];
    let cases: Vec<Case> = vec![
        ("all pages", Which::All, Ok((0..8).collect())),
        ("the selected pages", Which::Selection, Ok(vec![0, 2])),
        ("1-3, 7", Which::Ranges(vec![(1, 3), (7, 7)]), Ok(vec![0, 1, 2, 6])),
        ("a single page", Which::Ranges(vec![(8, 8)]), Ok(vec![7])),
        (
            "a backwards range prints backwards",
            Which::Ranges(vec![(5, 3)]),
            Ok(vec![4, 3, 2]),
        ),
        (
            "overlapping ranges print twice",
            Which::Ranges(vec![(1, 2), (2, 2)]),
            Ok(vec![0, 1, 1]),
        ),
        (
            "past the last page",
            Which::Ranges(vec![(2, 9)]),
            Err("Page 9 does not exist"),
        ),
        ("page zero", Which::Ranges(vec![(0, 1)]), Err("Page 0 does not exist")),
        ("no ranges", Which::Ranges(vec![]), Err("No pages")),
    ];
    for (name, which, expected) in cases {
        let result = positions(&which, len, &selection);
        match expected {
            Ok(expected) => assert_eq!(result, Ok(expected), "{name}"),
            Err(start) => {
                let error = result.expect_err(name);
                assert!(error.starts_with(start), "{name}: {error}");
            }
        }
    }
    assert!(positions(&Which::Selection, len, &[]).is_err(), "nothing selected");
}

#[test]
fn copies_repeat_the_document_or_each_page() {
    let pages = [PageRef::new(1, 0), PageRef::new(1, 1), PageRef::new(2, 0)];
    let [a, _, c] = pages;
    let cases = [
        ("one copy", 1, true, vec![a, c]),
        ("no copies count as one", 0, true, vec![a, c]),
        ("collated", 2, true, vec![a, c, a, c]),
        ("not collated", 2, false, vec![a, a, c, c]),
    ];
    for (name, copies, collate, expected) in cases {
        assert_eq!(job_pages(&pages, &[0, 2], copies, collate), expected, "{name}");
    }
}

#[test]
fn a_page_prints_landscape_when_it_is_wider_than_tall_as_shown() {
    let tall = PageSize {
        width: 100.0,
        height: 200.0,
    };
    let cases = [
        ("upright", tall, 0, false),
        ("turned once", tall, 1, true),
        ("turned twice", tall, 2, false),
        ("turned three times", tall, 3, true),
        (
            "wide",
            PageSize {
                width: 300.0,
                height: 150.0,
            },
            0,
            true,
        ),
        (
            "square",
            PageSize {
                width: 200.0,
                height: 200.0,
            },
            1,
            false,
        ),
    ];
    for (name, size, turns, expected) in cases {
        assert_eq!(landscape(size.turned(turns)), expected, "{name}");
    }
}

/// Letter paper at 600 pixels per inch with a margin of 1/6 inch all round.
fn letter(landscape: bool) -> Paper {
    let (width, height) = if landscape { (6600, 5100) } else { (5100, 6600) };
    Paper {
        width,
        height,
        offset_x: 100,
        offset_y: 100,
        printable_width: width - 200,
        printable_height: height - 200,
        dpi_x: 600,
        dpi_y: 600,
    }
}

fn plain(width: i32, height: i32, dpi_x: i32, dpi_y: i32) -> Paper {
    Paper {
        width,
        height,
        offset_x: 0,
        offset_y: 0,
        printable_width: width,
        printable_height: height,
        dpi_x,
        dpi_y,
    }
}

#[test]
fn a_page_fills_the_printable_area_centered_on_the_sheet() {
    let size = |width, height| PageSize { width, height };
    let fit_at = |x, y, width, height, scale| Fit {
        x,
        y,
        width,
        height,
        scale,
    };
    // Margins of 100 pixels on the left and 50 on the right.
    let uneven = Paper {
        offset_x: 100,
        printable_width: 850,
        ..plain(1000, 1000, 72, 72)
    };
    let cases = [
        // The printable area is narrower than the page, so the width decides the scale.
        (
            "Letter page on Letter paper",
            size(612.0, 792.0),
            letter(false),
            fit_at(0, 29, 4900, 6341, 0.9607843),
        ),
        (
            "turned page on landscape paper",
            size(792.0, 612.0),
            letter(true),
            fit_at(29, 0, 6341, 4900, 0.9607843),
        ),
        (
            "small page grows to fit",
            size(100.0, 200.0),
            plain(2550, 3300, 300, 300),
            fit_at(450, 0, 1650, 3300, 3.96),
        ),
        (
            "centered on the sheet, not the printable area",
            size(500.0, 1000.0),
            uneven,
            fit_at(150, 0, 500, 1000, 1.0),
        ),
        (
            "pixels that are not square",
            size(72.0, 72.0),
            plain(600, 300, 600, 300),
            fit_at(0, 0, 600, 300, 1.0),
        ),
    ];
    for (name, page, paper, expected) in cases {
        let got = fit(page, &paper);
        assert_eq!(
            (got.x, got.y, got.width, got.height),
            (expected.x, expected.y, expected.width, expected.height),
            "{name}"
        );
        assert!((got.scale - expected.scale).abs() < 1e-4, "{name}: scale {}", got.scale);
    }
}

/// Folio loads the print dialog only when it is needed, not at start-up. This loads it without
/// showing it.
#[test]
fn the_print_dialog_loads_when_it_is_needed() {
    assert!(win::print_dlg_ex().is_ok());
}

/// A page shape from an untrusted PDF never makes a drawing area outside the printable area.
#[test]
fn extreme_page_shapes_stay_inside_the_printable_area() {
    let paper = letter(false);
    for (width, height) in [(0.0, 792.0), (0.01, 792.0), (14400.0, 0.5), (1e9, 1e9)] {
        let got = fit(PageSize { width, height }, &paper);
        assert!(got.width >= 1 && got.height >= 1, "{width}x{height}: {got:?}");
        assert!(
            got.x >= 0 && got.x + got.width <= paper.printable_width,
            "{width}x{height}: {got:?}"
        );
        assert!(
            got.y >= 0 && got.y + got.height <= paper.printable_height,
            "{width}x{height}: {got:?}"
        );
    }
}
