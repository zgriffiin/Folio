//! End-to-end tests of saving a document under a new name.

mod common;

use common::*;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use folio::app::App;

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
