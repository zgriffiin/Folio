//! End-to-end tests of when the Fill & Sign bar opens by itself: for a form, from the first frame
//! that shows it; for a form whose fields are further on, when a page with fields comes into view;
//! never for a PDF with an empty form section (#44).

mod common;

use common::form::is_on;
use common::raw_pdf::{raw_pdf, stream};
use common::*;
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::App;
use std::path::PathBuf;
use std::time::Duration;

/// Writes `name` with `objects` into a folder of its own, and opens it with scratch settings.
fn open_pdf(test: &str, name: &str, objects: &[&[u8]]) -> Harness<'static, App> {
    let dir = test_folder("folio-e2e-opens", test);
    let pdf: PathBuf = dir.join(name);
    std::fs::write(&pdf, raw_pdf(objects)).unwrap();
    start_with(vec![pdf], Some(dir.join("settings.txt")))
}

/// Steps for a while, so anything the worker reads has come back.
fn settle(harness: &mut Harness<'_, App>) {
    for _ in 0..30 {
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A long form takes a while to read, so without the fields of page 1 coming with the file, its
/// first frame would show the page without the bar, and the page would then move down.
#[test]
fn a_form_opens_with_the_bar_already_shown() {
    let count = 3000;
    let refs: Vec<String> = (0..count).map(|i| format!("{} 0 R", i + 4)).collect();
    let refs = refs.join(" ");
    let catalog = format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{refs}] >> >>");
    let page = format!("<< /Type /Page /Parent 2 0 R /Annots [{refs}] >>");
    let widgets: Vec<String> = (0..count)
        .map(|i| {
            let (x, y) = (20 + (i % 50) * 11, 20 + (i / 50) * 11);
            format!(
                "<< /Type /Annot /Subtype /Widget /FT /Tx /T (f{i}) /F 4 /P 3 0 R /Rect [{x} {y} {} {}] >>",
                x + 10,
                y + 10
            )
        })
        .collect();
    let mut objects: Vec<&[u8]> = vec![
        catalog.as_bytes(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>",
        page.as_bytes(),
    ];
    objects.extend(widgets.iter().map(|w| w.as_bytes()));
    let mut harness = open_pdf("first-frame", "long-form.pdf", &objects);
    for _ in 0..1000 {
        if harness.query_by_label("Viewer page 1").is_some() {
            break;
        }
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        is_on(&harness, "Fill & Sign"),
        "the bar is open in the first frame that shows the form"
    );
}

/// A form whose only field is on its last page opens the bar when that page comes into view.
#[test]
fn a_form_with_fields_only_on_its_last_page_opens_the_bar_there() {
    let mut harness = open_pdf(
        "late-form",
        "lease.pdf",
        &[
            b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] >> >>",
            b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 /MediaBox [0 0 612 792] >>",
            b"<< /Type /Page /Parent 2 0 R >>",
            b"<< /Type /Page /Parent 2 0 R >>",
            b"<< /Type /Page /Parent 2 0 R /Annots [6 0 R] >>",
            b"<< /Type /Annot /Subtype /Widget /FT /Sig /T (sig) /F 4 /P 5 0 R /Rect [72 100 300 140] >>",
        ],
    );
    wait_for(&mut harness, "Viewer page 1");
    settle(&mut harness);
    assert!(!is_on(&harness, "Fill & Sign"), "the pages on screen have no field");
    harness.hover_at(center(&harness, "Viewer page 1"));
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -4000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    wait_until(&mut harness, "the bar to open", |h| is_on(h, "Fill & Sign"));
}

/// Issue #44: a form section with no fields in it, left by the program that made the PDF.
#[test]
fn a_pdf_with_an_empty_form_section_does_not_open_the_bar() {
    let content = stream("", b"0 g 72 600 200 20 re f");
    let mut harness = open_pdf(
        "empty-form",
        "letter.pdf",
        &[
            b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] >> >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>",
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>",
            &content,
        ],
    );
    wait_for(&mut harness, "Viewer page 1");
    settle(&mut harness);
    assert!(!is_on(&harness, "Fill & Sign"), "the bar stays closed");
}
