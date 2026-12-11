//! End-to-end tests: drive the real app through its accessibility tree, as a user would, and
//! check the files it writes. Pages are identified by their width.

mod common;

use common::*;
use egui::{Key, Modifiers, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::App;
use std::time::{Duration, Instant};

#[test]
fn delete_copy_between_tabs_reorder_and_save() {
    let files = make_pdfs("edit", &[("a.pdf", &[100.0, 110.0, 120.0]), ("b.pdf", &[300.0, 310.0])]);
    let (a, b) = (files[0].clone(), files[1].clone());
    let mut harness = start(files);
    wait_for(&mut harness, "a.pdf");
    wait_for(&mut harness, "b.pdf");

    // In a.pdf, delete the second page.
    harness.get_by_label("a.pdf").click();
    harness.run_steps(2);
    harness.get_by_label("Page 2").click();
    harness.run_steps(2);
    harness.key_press(Key::Delete);
    wait_for(&mut harness, "a.pdf (unsaved changes)");
    assert!(harness.query_by_label("Page 3").is_none(), "a.pdf now has two pages");

    // Drag a.pdf's new page 2 (width 120) onto the b.pdf tab: it is copied to the end of b.pdf.
    let (page, tab) = (center(&harness, "Page 2"), center(&harness, "b.pdf"));
    drag(&mut harness, page, tab);
    wait_for(&mut harness, "b.pdf (unsaved changes)");
    wait_for(&mut harness, "Page 3");

    // In b.pdf, drag the copied page above the first page.
    let first_top = harness.get_by_label("Page 1").rect().top() + 4.0;
    let third = center(&harness, "Page 3");
    drag(&mut harness, third, Pos2::new(third.x, first_top));

    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    wait_for(&mut harness, "b.pdf");
    assert_eq!(widths_on_disk(&b), vec![120.0, 300.0, 310.0]);
    assert_eq!(widths_on_disk(&a), vec![100.0, 110.0, 120.0], "a.pdf was not saved");

    // Closing a.pdf asks about its unsaved change; "Don't save" closes it without saving.
    harness.get_by_label("a.pdf (unsaved changes)").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::W);
    wait_for(&mut harness, "Don't save");
    harness.get_by_label("Don't save").click();
    harness.run_steps(3);
    assert!(harness.query_by_label_contains("a.pdf").is_none());
    assert_eq!(widths_on_disk(&a), vec![100.0, 110.0, 120.0]);
}

#[test]
fn rotate_undo_redo_and_save() {
    let files = make_pdfs("rotate", &[("c.pdf", &[100.0, 150.0])]);
    let c = files[0].clone();
    let mut harness = start(files);
    wait_for(&mut harness, "c.pdf");

    harness.get_by_label("Page 1").click();
    harness.run_steps(2);
    harness.get_by_label("Rotate right 90° (Ctrl+R)").click();
    wait_for(&mut harness, "c.pdf (unsaved changes)");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    wait_for(&mut harness, "c.pdf");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    wait_for(&mut harness, "c.pdf (unsaved changes)");

    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    wait_for(&mut harness, "c.pdf");
    assert_eq!(widths_on_disk(&c), vec![200.0, 150.0], "page 1 is now landscape");
}

/// A file saved under a new name keeps Windows' "downloaded from the internet" mark of the file
/// its pages came from, so other PDF readers still treat it with care.
#[test]
fn save_as_keeps_the_downloaded_mark() {
    let files = make_pdfs("save-as-mark", &[("downloaded.pdf", &[100.0, 150.0])]);
    let mark = "[ZoneTransfer]\r\nZoneId=3\r\n";
    let stream = |path: &std::path::Path| format!("{}:Zone.Identifier", path.display());
    std::fs::write(stream(&files[0]), mark).unwrap();
    let copy = files[0].with_file_name("copy.pdf");
    let _ = std::fs::remove_file(&copy);
    let mut harness = Harness::builder()
        .with_size([WIDTH, 800.0])
        .with_step_dt(1.0 / 30.0)
        .build_eframe(move |cc| {
            App::with_settings(cc, files, None)
                .unwrap()
                .with_save_dialog(|tab| tab.path.as_ref().map(|p| p.with_file_name("copy.pdf")))
        });
    wait_for(&mut harness, "downloaded.pdf");

    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
    wait_for(&mut harness, "copy.pdf");

    assert_eq!(widths_on_disk(&copy), vec![100.0, 150.0]);
    assert_eq!(std::fs::read_to_string(stream(&copy)).ok().as_deref(), Some(mark));
}

/// Steps the app for a while, so late worker replies arrive.
fn settle(harness: &mut Harness<'_, App>) {
    for _ in 0..30 {
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn saving_twice_at_once_leaves_the_document_saved() {
    let files = make_pdfs("double-save", &[("e.pdf", &[100.0, 150.0])]);
    let e = files[0].clone();
    let mut harness = start(files);
    wait_for(&mut harness, "e.pdf");
    harness.get_by_label("Page 1").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    wait_for(&mut harness, "e.pdf (unsaved changes)");

    // The Save button and Ctrl+S in the same moment start two saves of the same tab.
    harness.get_by_label("Save (Ctrl+S). Save as: Ctrl+Shift+S").click();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    wait_for(&mut harness, "e.pdf");
    settle(&mut harness);

    assert!(
        harness.query_by_label("e.pdf (unsaved changes)").is_none(),
        "still shown as saved"
    );
    assert_eq!(widths_on_disk(&e), vec![200.0, 150.0]);
}

#[test]
fn closing_a_modified_tab_with_save_writes_it_first() {
    let files = make_pdfs("save-close", &[("f.pdf", &[100.0, 150.0]), ("g.pdf", &[300.0])]);
    let f = files[0].clone();
    let mut harness = start(files);
    wait_for(&mut harness, "g.pdf");
    harness.get_by_label("f.pdf").click();
    harness.run_steps(2);
    harness.get_by_label("Page 2").click();
    harness.run_steps(2);
    harness.key_press(Key::Delete);
    wait_for(&mut harness, "f.pdf (unsaved changes)");

    harness.key_press_modifiers(Modifiers::COMMAND, Key::W);
    wait_for(&mut harness, "Save");
    harness.get_by_label("Save").click();
    wait_until(&mut harness, "the tab to close", |h| {
        ["f.pdf", "f.pdf (unsaved changes)"]
            .iter()
            .all(|l| h.query_by_label(l).is_none())
    });
    assert_eq!(widths_on_disk(&f), vec![100.0]);
}

/// Zooming far in makes large renders; the window must keep responding while they arrive.
#[test]
fn zooming_in_does_not_freeze_the_window() {
    let files = make_pdfs("zoom", &[("z.pdf", &[612.0, 612.0])]);
    let mut harness = start(files);
    wait_for(&mut harness, "z.pdf");
    for _ in 0..8 {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Plus);
    }
    let mut slowest = Duration::ZERO;
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        let start = Instant::now();
        harness.step();
        slowest = slowest.max(start.elapsed());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(slowest < Duration::from_millis(250), "a frame took {slowest:?}");
}

/// The sizes of the page textures the app has given the GPU.
fn page_textures(harness: &Harness<'_, App>) -> Vec<[usize; 2]> {
    let manager = harness.ctx.tex_manager();
    let manager = manager.read();
    manager
        .allocated()
        .filter(|(_, meta)| meta.name.starts_with("page-"))
        .map(|(_, meta)| meta.size)
        .collect()
}

fn assert_textures_fit(harness: &Harness<'_, App>) {
    let max = harness.ctx.input(|i| i.max_texture_side);
    let sizes = page_textures(harness);
    assert!(
        sizes.iter().all(|s| s[0] <= max && s[1] <= max),
        "page textures {sizes:?} must fit the GPU limit of {max}"
    );
}

/// The GPU painter ends the app, losing unsaved edits in every tab, when it gets a texture
/// larger than its limit. A thin page is drawn narrower so it fits; a page too thin to draw
/// at all is reported instead.
#[test]
fn pages_with_extreme_shapes_never_exceed_the_texture_limit() {
    // Widths in points; every page is 200 points tall.
    let files = make_pdfs("extreme", &[("x.pdf", &[0.4, 0.05, 0.01, 200.0])]);
    let mut harness = start(files);
    wait_for(&mut harness, "x.pdf");
    wait_until(&mut harness, "the thin page to be drawn", |h| {
        page_textures(h).iter().any(|s| s[1] >= 100 * s[0])
    });
    assert_textures_fit(&harness);
    wait_until(&mut harness, "a report that a page could not be shown", |h| {
        h.query_by_label_contains("could not be shown").is_some()
    });
    assert_textures_fit(&harness);
}

#[test]
fn keys_do_not_change_documents_behind_the_close_dialog() {
    let files = make_pdfs("dialog-keys", &[("k.pdf", &[100.0, 150.0])]);
    let mut harness = start(files);
    wait_for(&mut harness, "k.pdf");
    harness.get_by_label("Page 2").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    wait_for(&mut harness, "k.pdf (unsaved changes)");

    // Close the window: Folio asks about the unsaved change.
    harness
        .input_mut()
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    wait_for(&mut harness, "Don't save");
    harness.key_press(Key::Delete);
    harness.run_steps(3);
    assert!(harness.query_by_label("Page 2").is_some(), "Delete did nothing");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run_steps(3);
    assert!(
        harness.query_by_label("k.pdf (unsaved changes)").is_some(),
        "Ctrl+Z did nothing"
    );
}

/// The open button stays in view beside tabs that do not fit, and the mouse wheel scrolls them.
#[test]
fn the_mouse_wheel_scrolls_tabs_that_do_not_fit() {
    let names = [
        "j1.pdf", "j2.pdf", "j3.pdf", "j4.pdf", "j5.pdf", "j6.pdf", "j7.pdf", "j8.pdf",
    ];
    let specs: Vec<(&str, &[f32])> = names.iter().map(|n| (*n, &[100.0][..])).collect();
    let mut harness = start(make_pdfs("tab-wheel", &specs));
    wait_for(&mut harness, "j8.pdf");
    // The newest tab is active and shown, so the first one is scrolled out of view at the left.
    let strip_left = 8.0;
    assert!(harness.get_by_label("j1.pdf").rect().left() < strip_left - 50.0);
    let open = harness.get_by_label("Open a PDF").rect();
    let save = harness.get_by_label("Save (Ctrl+S). Save as: Ctrl+Shift+S").rect();
    assert!(open.right() < save.left(), "the open button is not scrolled away");
    assert!(harness.get_by_label("j8.pdf").rect().right() <= open.left());

    harness.hover_at(center(&harness, "j8.pdf"));
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 2000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    wait_until(&mut harness, "the first tab to scroll into view", |h| {
        h.get_by_label("j1.pdf").rect().left() >= strip_left - 1.0
    });
}

#[test]
fn tabs_move_to_the_right_take_dropped_pages_and_stay_there() {
    let files = make_pdfs("tabs-right", &[("h.pdf", &[100.0, 110.0]), ("i.pdf", &[300.0])]);
    let settings = files[0].with_file_name("settings.txt");
    let mut harness = start_with(files.clone(), Some(settings.clone()));
    wait_for(&mut harness, "h.pdf");
    wait_for(&mut harness, "i.pdf");
    let header_bottom = harness.get_by_label("Open settings").rect().bottom();
    assert!(
        harness.get_by_label("h.pdf").rect().top() < header_bottom,
        "tabs start in the header"
    );

    choose_tabs(&mut harness, "Tabs on the right");
    let tab = harness.get_by_label("i.pdf").rect();
    assert!(
        tab.left() > WIDTH * 0.75 && tab.top() > header_bottom,
        "tabs are on the right"
    );

    // Dragging a page onto a tab in the list still copies it there.
    harness.get_by_label("h.pdf").click();
    harness.run_steps(2);
    let (page, target) = (center(&harness, "Page 2"), center(&harness, "i.pdf"));
    drag(&mut harness, page, target);
    wait_for(&mut harness, "i.pdf (unsaved changes)");

    // The choice is remembered when Folio starts again.
    drop(harness);
    let mut harness = start_with(files, Some(settings));
    wait_for(&mut harness, "h.pdf");
    assert!(
        harness.get_by_label("h.pdf").rect().left() > WIDTH * 0.75,
        "still on the right"
    );
    choose_tabs(&mut harness, "Tabs on top");
    assert!(
        harness.get_by_label("h.pdf").rect().top() < header_bottom,
        "back in the header"
    );
}

#[test]
fn opening_the_same_file_twice_shows_one_tab_whatever_the_spelling() {
    let files = make_pdfs("same-file", &[("s.pdf", &[100.0]), ("t.pdf", &[120.0])]);
    let dir = files[0].parent().unwrap().to_path_buf();
    // The same file, spelled with a `.` folder in the path, which only the file system resolves.
    let again = dir.join(".").join("s.pdf");
    let mut harness = start(vec![files[0].clone(), again, files[0].clone(), files[1].clone()]);
    wait_for(&mut harness, "Close t.pdf");
    harness.run_steps(5);
    assert_eq!(harness.query_all_by_label("Close s.pdf").count(), 1);
}

fn is_active_tab(harness: &Harness<'_, App>, name: &str) -> bool {
    let toggled = harness.get_by_label(name).accesskit_node().toggled();
    toggled == Some(egui::accesskit::Toggled::True)
}

#[test]
fn files_sent_from_explorer_open_as_tabs_and_an_open_file_switches_to_its_tab() {
    let files = make_pdfs(
        "explorer",
        &[("k.pdf", &[100.0]), ("l.pdf", &[200.0]), ("m.pdf", &[300.0])],
    );
    let mut harness = start(vec![files[0].clone()]);
    let (postbox, inbox) = folio::instance::inbox();
    harness.state_mut().receive_files(inbox);
    wait_for(&mut harness, "k.pdf");

    // Two Folios started from Explorer send l.pdf and m.pdf: both open as tabs here.
    let sent = [files[1].clone(), files[2].clone()].map(|file| postbox.post(vec![file]).unwrap());
    wait_for(&mut harness, "Close l.pdf");
    wait_for(&mut harness, "Close m.pdf");
    assert!(
        sent.into_iter().all(|ticket| ticket.wait(Duration::ZERO)),
        "the window took both"
    );
    assert!(is_active_tab(&harness, "m.pdf"));

    // A file that is open already switches to its tab, as dropping it on the window does.
    let ticket = postbox.post(vec![files[0].clone()]).unwrap();
    wait_until(&mut harness, "k.pdf to be the active tab", |h| {
        is_active_tab(h, "k.pdf")
    });
    assert!(ticket.wait(Duration::ZERO));
    assert_eq!(
        harness.query_all_by_label_contains("Close ").count(),
        3,
        "no tab was added"
    );
}

#[test]
fn files_sent_to_a_closing_window_are_left_for_the_sender() {
    let files = make_pdfs(
        "closing",
        &[("n.pdf", &[100.0]), ("o.pdf", &[200.0]), ("p.pdf", &[300.0])],
    );
    let mut harness = start(vec![files[0].clone()]);
    let (postbox, inbox) = folio::instance::inbox();
    harness.state_mut().receive_files(inbox);
    wait_for(&mut harness, "n.pdf");
    harness.get_by_label("Page 1").click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::R);
    wait_for(&mut harness, "n.pdf (unsaved changes)");

    // The user closes the window; it asks about the unsaved change.
    let root = egui::ViewportId::ROOT;
    let close = egui::ViewportEvent::Close;
    harness
        .input_mut()
        .viewports
        .entry(root)
        .or_default()
        .events
        .push(close);
    wait_for(&mut harness, "Save changes before closing?");

    // A file sent now is declined at once, so its sender opens a window of its own for it.
    assert!(
        postbox.post(vec![files[1].clone()]).is_none(),
        "the closing window accepted the file"
    );

    // When the user keeps the window open, it takes files again, and never the one declined.
    harness.get_by_label("Cancel").click();
    settle(&mut harness);
    let ticket = postbox.post(vec![files[2].clone()]).unwrap();
    wait_for(&mut harness, "Close p.pdf");
    assert!(ticket.wait(Duration::ZERO));
    assert!(
        harness.query_by_label("Close o.pdf").is_none(),
        "the file given back opened"
    );
}
