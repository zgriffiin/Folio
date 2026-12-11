//! Engine tests for signing, against the real PDFium library: adding a drawn or uploaded mark
//! to a page, and finding the places to sign.

mod common;

use common::form::{form_pdf, has_ink};
use common::raw_pdf::{raw_pdf, stream};
use egui::{Rect, pos2};
use folio::doc::PageRef;
use folio::engine::{Library, PageSize, SpotKind, Stamp};
use folio::signers::{Mark, Picture, Strokes};
use std::sync::Arc;

const LETTER: PageSize = PageSize {
    width: 612.0,
    height: 792.0,
};

/// A drawn mark: one stroke across its middle, from edge to edge.
fn stroke() -> Arc<Mark> {
    Arc::new(Mark::Strokes(Strokes {
        aspect: 4.0,
        width: 0.2,
        lines: vec![vec![[0.0, 0.5], [0.5, 0.5], [1.0, 0.5]]],
    }))
}

/// A picture whose left half is see-through and whose right half is red.
fn half_red() -> Arc<Mark> {
    let (width, height) = (20u32, 10u32);
    let rgba = (0..width * height)
        .flat_map(|i| {
            if i % width < width / 2 {
                [0, 0, 0, 0]
            } else {
                [255, 0, 0, 255]
            }
        })
        .collect();
    Arc::new(Mark::Picture(Picture { width, height, rgba }))
}

/// A letter page that is black all over.
fn black_page() -> Vec<u8> {
    let ink = stream("", b"0 g 0 0 612 792 re f");
    raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>",
        &ink,
    ])
}

/// The colour of a render of `page` at 1 pixel per point, at `x`, `y` points from its top left.
fn pixel(lib: &Library, page: PageRef, x: usize, y: usize) -> [u8; 3] {
    let bitmap = lib.render(page, if page.turns % 2 == 1 { 792 } else { 612 }).unwrap();
    let i = (y * bitmap.width + x) * 4;
    [bitmap.rgba[i], bitmap.rgba[i + 1], bitmap.rgba[i + 2]]
}

/// Issue #14: a mark lands where it was placed, upright as the page is shown, on an upright
/// page, a page turned in Folio, and a page whose PDF turns it.
#[test]
fn a_drawn_mark_lands_where_it_was_placed_on_turned_pages_too() {
    let mut lib = Library::new().unwrap();
    let upright = lib.open_bytes(lib.blank_pdf(&[LETTER]).unwrap()).unwrap().id;
    let rotated = lib.text_pdf(LETTER, 1, &[&[]]).unwrap();
    let rotated = lib.open_bytes(rotated).unwrap().id;
    // (source, Folio's turns, where the mark goes as shown)
    let cases = [
        (upright, 0, Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 150.0))),
        (upright, 1, Rect::from_min_max(pos2(400.0, 450.0), pos2(600.0, 500.0))),
        (rotated, 0, Rect::from_min_max(pos2(500.0, 50.0), pos2(700.0, 100.0))),
    ];
    for (source, turns, rect) in cases {
        let stamp = Stamp {
            index: 0,
            rect,
            turns,
            mark: stroke(),
        };
        let id = lib.stamp(source, &stamp).unwrap().id;
        let page = PageRef {
            turns,
            ..PageRef::new(id, 0)
        };
        let width = if (turns + u8::from(source == rotated)) % 2 == 1 {
            792.0
        } else {
            612.0
        };
        let shown = |r: Rect| Rect::from_min_max(r.min * (612.0 / width), r.max * (612.0 / width));
        let middle = Rect::from_center_size(rect.center(), egui::vec2(rect.width() - 20.0, 6.0));
        assert!(has_ink(&lib, page, shown(middle)), "the stroke shows: {turns} {rect:?}");
        let above = rect.translate(egui::vec2(0.0, -60.0));
        assert!(!has_ink(&lib, page, shown(above)), "nothing above: {turns} {rect:?}");
        let across = Rect::from_center_size(rect.center(), egui::vec2(6.0, rect.height() - 4.0));
        assert!(has_ink(&lib, page, shown(across)), "the stroke runs across, not down");
    }
}

/// An uploaded picture shows what is under its see-through part.
#[test]
fn a_picture_keeps_its_see_through_part() {
    let mut lib = Library::new().unwrap();
    let id = lib.open_bytes(black_page()).unwrap().id;
    let stamp = Stamp {
        index: 0,
        rect: Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 200.0)),
        turns: 0,
        mark: half_red(),
    };
    let id = lib.stamp(id, &stamp).unwrap().id;
    let page = PageRef::new(id, 0);
    assert_eq!(pixel(&lib, page, 150, 150), [0, 0, 0], "the see-through half");
    let [r, g, b] = pixel(&lib, page, 250, 150);
    assert!(r > 200 && g < 60 && b < 60, "the red half: {r} {g} {b}");
}

/// The places to sign: a signature field by its name, and on a page without fields, a
/// "Signature" label with a typed line beside it, and an "Initials" label.
#[test]
fn places_to_sign_are_found_by_field_and_by_label() {
    let mut lib = Library::new().unwrap();
    let form = lib.open_bytes(form_pdf()).unwrap().id;
    let spots = lib.spots(form, 0).unwrap();
    assert_eq!(spots.len(), 1);
    assert_eq!(
        (spots[0].kind, spots[0].line, spots[0].label.as_str()),
        (SpotKind::Signature, false, "sig")
    );

    let lines: &[(f32, f32, f32, &str)] = &[
        (72.0, 200.0, 12.0, "Borrower Signature ____________________"),
        (72.0, 300.0, 12.0, "Signature ______________ Date Signed __________"),
        (72.0, 400.0, 12.0, "Initials: __________"),
        (72.0, 500.0, 12.0, "Date Signed: __________"),
        (72.0, 550.0, 12.0, "Signature/Date: ____________________"),
        (72.0, 600.0, 12.0, "Please read carefully"),
    ];
    let typed = lib.text_pdf(LETTER, 0, &[lines]).unwrap();
    let typed = lib.open_bytes(typed).unwrap().id;
    let found: Vec<_> = lib
        .spots(typed, 0)
        .unwrap()
        .into_iter()
        .map(|s| (s.kind, s.line, s.label))
        .collect();
    // Date lines are not places to sign, even beside a signature on the same row; a line to sign
    // and date is.
    assert_eq!(
        found,
        [
            (SpotKind::Signature, true, "Borrower Signature".to_string()),
            (SpotKind::Signature, true, "Signature".to_string()),
            (SpotKind::Initials, true, "Initials:".to_string()),
            (SpotKind::Signature, true, "Signature/Date:".to_string()),
        ]
    );
    let beside_date = &lib.spots(typed, 0).unwrap()[1];
    assert!(
        beside_date.rect.max.x < 240.0,
        "the place is the line after \"Signature\", not the date's: {:?}",
        beside_date.rect
    );
    let spot = &lib.spots(typed, 0).unwrap()[0];
    assert!(
        spot.rect.min.x > 150.0 && spot.rect.width() > 80.0,
        "the place starts after the label and spans the typed line: {:?}",
        spot.rect
    );
    assert!(
        (spot.rect.max.y - 200.0).abs() < 6.0,
        "it sits on the line: {:?}",
        spot.rect
    );
}

/// A drawn line is a place to sign by the label under it: alone, or with a date further along
/// the row after typed spaces.
#[test]
fn a_drawn_line_is_found_by_the_label_under_it() {
    let mut lib = Library::new().unwrap();
    for label in ["Co-Borrower Signature", "Co-Borrower Signature                    Date"] {
        let drawn = drawn_line_pdf(label);
        let drawn = lib.open_bytes(drawn).unwrap().id;
        let spots = lib.spots(drawn, 0).unwrap();
        assert_eq!(spots.len(), 1, "{label}");
        assert_eq!(spots[0].label, "Co-Borrower Signature");
        assert!(
            (spots[0].rect.max.y - 492.0).abs() < 3.0 && spots[0].rect.min.x < 80.0,
            "{:?}",
            spots[0].rect
        );
    }
}

/// A drawn line from 72 to 300 points across, 300 points from the bottom, with `label` under it.
fn drawn_line_pdf(label: &str) -> Vec<u8> {
    let content = format!("0 G 1 w 72 300 m 300 300 l S BT /F1 10 Tf 72 286 Td ({label}) Tj ET");
    let content = stream("", content.as_bytes());
    raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
          /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>",
        &content,
    ])
}
