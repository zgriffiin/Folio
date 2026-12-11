//! End-to-end tests of Fill & Sign (issue #14): choosing who signs, going to the next place to
//! sign, placing a signature or initials on a page, and moving it first. Signers are kept in a
//! temporary folder, never in the user's own.

mod common;

use common::form::{has_ink, write_form};
use common::*;
use egui::{Key, Modifiers, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::{Action, App, Zoom};
use folio::doc::PageRef;
use folio::engine::{Library, PageSize};
use folio::signers::{Mark, Signer, Signers, Strokes, save};
use std::path::{Path, PathBuf};

const LETTER: PageSize = PageSize {
    width: 612.0,
    height: 792.0,
};

/// A drawn mark: one zigzag across a box of `aspect`.
fn mark(aspect: f32) -> Mark {
    Mark::Strokes(Strokes {
        aspect,
        width: 0.08,
        lines: vec![vec![[0.05, 0.7], [0.3, 0.3], [0.55, 0.7], [0.95, 0.4]]],
    })
}

/// Writes `signers.json` beside the settings file: "Alex", the default, with a signature and
/// initials, and "Sam" with a signature only.
fn write_signers(dir: &Path) {
    let signers = Signers {
        list: vec![
            Signer {
                name: "Alex".into(),
                signature: Some(mark(4.0)),
                initials: Some(mark(1.5)),
            },
            Signer {
                name: "Sam".into(),
                signature: Some(mark(4.0)),
                initials: None,
            },
        ],
        default: 0,
    };
    save(&dir.join("signers.json"), &signers).unwrap();
}

/// Opens `pdf` with scratch settings, and waits until the signers are read.
fn start_signing(pdf: PathBuf, test: &str, with_signers: bool) -> Harness<'static, App> {
    let dir = test_folder("folio-e2e-sign", test);
    if with_signers {
        write_signers(&dir);
    }
    let mut harness = start_with(vec![pdf], Some(dir.join("settings.txt")));
    wait_until(&mut harness, "the signers to load", |h| h.state().signers().is_some());
    harness
}

/// A letter page with three lines to sign on: two signatures and initials.
fn contract(test: &str) -> PathBuf {
    let lines: &[(f32, f32, f32, &str)] = &[
        (72.0, 150.0, 12.0, "Borrower Signature ________________"),
        (72.0, 300.0, 12.0, "Co-Borrower Signature ________________"),
        (72.0, 450.0, 12.0, "Initials: ________"),
    ];
    make_text_pdf(test, LETTER, &[lines])
}

/// The space above each line to sign on, as found by the engine, without the line itself.
fn spot_rects(pdf: &Path) -> Vec<Rect> {
    let mut lib = Library::new().unwrap();
    let id = lib.open(pdf).unwrap().id;
    let spots = lib.spots(id, 0).unwrap();
    assert_eq!(spots.len(), 3, "{spots:?}");
    spots
        .into_iter()
        .map(|s| Rect::from_min_max(s.rect.min, pos2(s.rect.max.x, s.rect.max.y - 6.0)))
        .collect()
}

/// Saves the tab to its file, and tells whether the saved page 1 has ink in `rect`.
fn saved_ink(harness: &mut Harness<'_, App>, pdf: &Path, rect: Rect) -> bool {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run_steps(2);
    wait_until(harness, "the save", |h| !h.state().is_busy());
    let mut lib = Library::new().unwrap();
    let id = lib.open(pdf).unwrap().id;
    has_ink(&lib, PageRef::new(id, 0), rect)
}

/// The tag of the first place to sign.
const TAG: &str = "Sign here: Borrower Signature";

fn unsaved(name: &str) -> String {
    format!("{name} (unsaved changes)")
}

/// Opens the bar and goes to the next place to sign, and waits until the mark is there.
fn next_place(harness: &mut Harness<'_, App>, status: &str) {
    harness.get_by_label("Next place to sign").click();
    wait_until(harness, status, |h| h.query_by_label_contains(status).is_some());
    wait_for(harness, "Signature being placed");
}

#[test]
fn next_place_to_sign_and_enter_sign_the_first_line_and_undo_takes_it_off() {
    let pdf = contract("sign-first");
    let spots = spot_rects(&pdf);
    let mut harness = start_signing(pdf.clone(), "first", true);
    assert!(
        harness.query_by_label("Next place to sign").is_none(),
        "the bar is closed"
    );
    harness.get_by_label("Fill & Sign").click();
    wait_for(&mut harness, "Next place to sign");
    assert!(!saved_ink(&mut harness, &pdf, spots[0]), "no ink before");

    assert!(harness.query_by_label(TAG).is_some(), "the place has its tag");
    next_place(&mut harness, "Signing 1 of 3: Borrower Signature");
    harness.key_press(Key::Enter);
    wait_for(&mut harness, &unsaved("text.pdf"));
    wait_for(&mut harness, "Signed. Save to keep it in the file (Ctrl+S).");
    assert!(harness.query_by_label("Signature being placed").is_none());
    wait_for(&mut harness, "1 of 3 signed");
    assert!(harness.query_by_label(TAG).is_none(), "a signed place has no tag");
    assert!(saved_ink(&mut harness, &pdf, spots[0]), "the first line is signed");
    assert!(!saved_ink(&mut harness, &pdf, spots[1]), "the second is not");

    // The next place after the third wraps round past the signed first one.
    next_place(&mut harness, "Signing 2 of 3");
    harness.get_by_label("Next place to sign").click();
    wait_for(&mut harness, "Signing 3 of 3: Initials:");
    harness.key_press(Key::Escape);
    harness.get_by_label("Next place to sign").click();
    wait_for(&mut harness, "Signing 2 of 3: Co-Borrower Signature");
    harness.key_press(Key::Escape);
    harness.run_steps(2);

    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    wait_for(&mut harness, "3 places to sign");
    assert!(harness.query_by_label(TAG).is_some(), "undo brought the tag back");
    assert!(!saved_ink(&mut harness, &pdf, spots[0]), "undo took the ink off");
}

/// Deleting a signer in the Signatures window leaves the bar on the person chosen there.
#[test]
fn deleting_another_signer_keeps_the_one_chosen_in_the_bar() {
    let dir = test_folder("folio-e2e-sign", "delete-other");
    let signer = |name: &str| Signer {
        name: name.into(),
        signature: Some(mark(4.0)),
        initials: None,
    };
    let signers = Signers {
        list: vec![signer("Alex"), signer("Sam"), signer("Cy")],
        default: 0,
    };
    save(&dir.join("signers.json"), &signers).unwrap();
    let mut harness = start_with(vec![contract("sign-delete-other")], Some(dir.join("settings.txt")));
    wait_until(&mut harness, "the signers to load", |h| h.state().signers().is_some());
    harness.get_by_label("Fill & Sign").click();
    wait_for(&mut harness, "Signing as");
    harness.get_by_label("Signing as").click();
    wait_for(&mut harness, "Sam");
    harness.get_by_label("Sam").click();
    harness.run_steps(2);

    harness.state_mut().push_action(Action::OpenSigners);
    wait_for(&mut harness, "Add signer");
    harness.query_all_by_label("Delete signer").next().unwrap().click();
    wait_for(&mut harness, "Delete Alex? Their signature and initials will be gone.");
    harness.get_by_label("Delete").click();
    wait_until(&mut harness, "Alex to go", |h| {
        h.state().signers().unwrap().list.len() == 2
    });
    harness.get_by_label("Close").click();
    harness.run_steps(2);
    let shown = harness.get_by_label("Signing as").accesskit_node().value();
    assert_eq!(shown.as_deref(), Some("Sam"));
}

/// Issue #42: a signer deleted while their signature is being placed takes it away.
#[test]
fn deleting_the_signer_whose_signature_is_being_placed_stops_placing_it() {
    let mut harness = start_signing(contract("sign-delete-placing"), "delete-placing", true);
    harness.get_by_label("Fill & Sign").click();
    wait_for(&mut harness, "Signing as");
    harness.state_mut().push_action(Action::OpenSigners);
    wait_for(&mut harness, "Add signer");
    harness.get_by_label("Sign").click();
    wait_for(&mut harness, "Signature being placed");

    harness.query_all_by_label("Delete signer").next().unwrap().click();
    wait_for(&mut harness, "Delete Alex? Their signature and initials will be gone.");
    harness.get_by_label("Delete").click();
    wait_until(&mut harness, "Alex to go", |h| {
        h.state().signers().unwrap().list.len() == 1
    });
    harness.run_steps(2);
    assert!(harness.query_by_label("Signature being placed").is_none());
}

#[test]
fn another_signer_signs_the_second_line_and_the_save_keeps_it() {
    let pdf = contract("sign-second");
    let spots = spot_rects(&pdf);
    let mut harness = start_signing(pdf.clone(), "second", true);
    harness.get_by_label("Fill & Sign").click();
    wait_for(&mut harness, "Signing as");
    harness.get_by_label("Signing as").click();
    wait_for(&mut harness, "Sam");
    harness.get_by_label("Sam").click();
    harness.run_steps(2);

    next_place(&mut harness, "Signing 1 of 3");
    harness.get_by_label("Next place to sign").click();
    wait_for(&mut harness, "Signing 2 of 3: Co-Borrower Signature");
    harness.key_press(Key::Enter);
    wait_for(&mut harness, &unsaved("text.pdf"));
    assert!(saved_ink(&mut harness, &pdf, spots[1]), "the second line is signed");
    assert!(!saved_ink(&mut harness, &pdf, spots[0]), "the first is not");
    assert!(!saved_ink(&mut harness, &pdf, spots[2]), "the third is not");
}

#[test]
fn initials_go_where_the_tag_says_and_a_signer_without_them_is_asked_to_add_them() {
    let pdf = contract("sign-tag");
    let spots = spot_rects(&pdf);
    let mut harness = start_signing(pdf.clone(), "tag", true);
    harness.get_by_label("Fill & Sign").click();
    wait_for(&mut harness, "Initial here: Initials:");
    harness.get_by_label("Initial here: Initials:").click();
    wait_for(&mut harness, "Initials being placed");
    harness.key_press(Key::Enter);
    wait_for(&mut harness, &unsaved("text.pdf"));
    assert!(saved_ink(&mut harness, &pdf, spots[2]), "the initials are placed");

    harness.get_by_label("Signing as").click();
    wait_for(&mut harness, "Sam");
    harness.get_by_label("Sam").click();
    harness.run_steps(2);
    harness.get_by_label("Initials").click();
    wait_for(&mut harness, "Add initials for Sam first.");
    assert!(harness.query_by_label("Initials being placed").is_none());
    wait_for(&mut harness, "Add signer");
}

#[test]
fn a_mark_can_be_moved_before_it_is_placed() {
    let pdf = make_sized_pdf("sign-move", "blank.pdf", &[(612.0, 792.0)]);
    let mut harness = start_signing(pdf.clone(), "move", true);
    harness.get_by_label("Fill & Sign").click();
    wait_for(&mut harness, "Sign");
    harness.get_by_label("Sign").click();
    wait_for(&mut harness, "Signature being placed");
    let page = harness.get_by_label("Viewer page 1").rect();
    let points = |r: Rect| {
        let scale = page.width() / 612.0;
        Rect::from_min_max(
            ((r.min - page.min) / scale).to_pos2(),
            ((r.max - page.min) / scale).to_pos2(),
        )
        .shrink2(vec2(10.0, 2.0))
    };
    let old = harness.get_by_label("Signature being placed").rect();
    drag(&mut harness, old.center(), old.center() + vec2(0.0, 120.0));
    let new = harness.get_by_label("Signature being placed").rect();
    assert!(new.center().y - old.center().y > 60.0, "the box moved: {old:?} {new:?}");

    harness.get_by_label("Place").click();
    wait_for(&mut harness, &unsaved("blank.pdf"));
    assert!(saved_ink(&mut harness, &pdf, points(new)), "ink at the new place");
    assert!(!saved_ink(&mut harness, &pdf, points(old)), "none at the old one");
}

/// Choosing another signer while a mark is being placed stops placing it, as the mark being
/// placed is the first signer's.
#[test]
fn choosing_another_signer_stops_placing_the_first_signers_mark() {
    let pdf = make_sized_pdf("sign-switch", "blank.pdf", &[(612.0, 792.0)]);
    let mut harness = start_signing(pdf, "switch", true);
    harness.get_by_label("Fill & Sign").click();
    wait_for(&mut harness, "Sign");
    harness.get_by_label("Sign").click();
    wait_for(&mut harness, "Signature being placed");
    harness.get_by_label("Signing as").click();
    wait_for(&mut harness, "Sam");
    assert!(harness.query_by_label("Signature being placed").is_some());
    harness.get_by_label("Sam").click();
    wait_until(&mut harness, "placing to stop", |h| {
        h.query_by_label("Signature being placed").is_none()
    });
    // The signers' window can change who signs too, so opening it stops placing as well.
    harness.get_by_label("Sign").click();
    wait_for(&mut harness, "Signature being placed");
    harness.get_by_label("Signing as").click();
    wait_for(&mut harness, "Manage signatures…");
    harness.get_by_label("Manage signatures…").click();
    wait_until(&mut harness, "placing to stop", |h| {
        h.query_by_label("Signature being placed").is_none()
    });
}

#[test]
fn a_form_opens_the_bar_and_clicking_its_signature_field_places_a_mark_there() {
    let pdf = write_form("sign-field");
    let mut harness = start_signing(pdf, "field", true);
    wait_for(&mut harness, "Next place to sign");
    // Zoomed out, so the whole page, and the signature field at its foot, is on screen.
    harness.state_mut().push_action(Action::SetZoom(Zoom::Scale(0.6)));
    wait_for(&mut harness, "Field sig");
    harness.get_by_label("Field sig").click();
    wait_for(&mut harness, "Signature being placed");
    let page = harness.get_by_label("Viewer page 1").rect();
    let field = harness.get_by_label("Field sig").rect();
    let mark = harness.get_by_label("Signature being placed").rect();
    assert!(
        field.expand(1.0).contains_rect(mark),
        "{mark:?} is in the field {field:?}"
    );
    assert!(page.contains_rect(mark));

    harness.key_press(Key::Escape);
    harness.run_steps(3);
    assert!(harness.query_by_label("Signature being placed").is_none());
    for _ in 0..30 {
        harness.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        harness.query_by_label(unsaved("form.pdf").as_str()).is_none(),
        "no change"
    );
}

/// Issue #44: a form section with no fields in it, left by the program that made the PDF.
#[test]
fn a_pdf_with_an_empty_form_section_does_not_open_the_bar() {
    let pdf = test_folder("folio-e2e-sign", "empty-form").join("letter.pdf");
    let content = common::raw_pdf::stream("", b"0 g 72 600 200 20 re f");
    let bytes = common::raw_pdf::raw_pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] >> >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>",
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>",
        &content,
    ]);
    std::fs::write(&pdf, bytes).unwrap();
    let mut harness = start_signing(pdf, "empty-form", true);
    wait_for(&mut harness, "Viewer page 1");
    for _ in 0..30 {
        harness.step();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        harness.query_by_label("Next place to sign").is_none(),
        "the bar stays closed"
    );
}

#[test]
fn without_signers_the_bar_offers_to_set_one_up() {
    let pdf = contract("sign-none");
    let mut harness = start_signing(pdf, "none", false);
    harness.get_by_label("Fill & Sign").click();
    wait_for(&mut harness, "Set up your signature");
    assert!(harness.query_by_label("Signing as").is_none());
    harness.get_by_label("Set up your signature").click();
    wait_for(&mut harness, "Add signer");
}
