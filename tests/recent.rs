//! End-to-end tests for the recent files list: the menu beside the open button, the start
//! screen, files that are gone, and keeping the list between runs.

mod common;

use common::*;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use folio::app::App;

fn close_active_tab(harness: &mut Harness<'_, App>) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::W);
    harness.run_steps(3);
}

#[test]
fn recent_files_are_listed_reopened_and_kept_between_runs() {
    // The folder name holds `=`, which the settings file must keep intact.
    let files = make_pdfs("recent=eq", &[("a.pdf", &[100.0]), ("b.pdf", &[200.0])]);
    let settings = files[0].with_file_name("settings.txt");
    let mut harness = start_with(files.clone(), Some(settings.clone()));
    wait_for(&mut harness, "a.pdf");
    wait_for(&mut harness, "b.pdf");

    // Close a.pdf. The menu beside the open button still lists it, and opens it again.
    harness.get_by_label("a.pdf").click();
    harness.run_steps(2);
    close_active_tab(&mut harness);
    assert!(harness.query_by_label("a.pdf").is_none(), "a.pdf is closed");
    harness.get_by_label("Recent files").click();
    wait_for(&mut harness, "a.pdf");
    harness.get_by_label("a.pdf").click();
    wait_for(&mut harness, "Close a.pdf");
    assert!(harness.query_by_label("Page 1").is_some());

    // With every tab closed, the start screen lists them, newest first, and reopens one.
    close_active_tab(&mut harness);
    close_active_tab(&mut harness);
    wait_for(&mut harness, "Open PDF…");
    wait_for(&mut harness, "Recent files");
    assert!(harness.query_by_label("b.pdf").is_some() && harness.query_by_label("a.pdf").is_some());
    harness.get_by_label("b.pdf").click();
    wait_for(&mut harness, "Close b.pdf");

    // The list is kept: a new run shows it on its start screen.
    drop(harness);
    let mut harness = start_with(Vec::new(), Some(settings));
    wait_for(&mut harness, "Recent files");
    harness.get_by_label("a.pdf").click();
    wait_for(&mut harness, "Close a.pdf");
}

#[test]
fn a_recent_file_that_is_gone_is_marked_missing_and_gives_a_message_when_clicked() {
    let files = make_pdfs("recent-missing", &[("e.pdf", &[100.0])]);
    let settings = files[0].with_file_name("settings.txt");
    let gone = files[0].with_file_name("gone.pdf");
    std::fs::write(
        &settings,
        format!(
            "recent={}
recent={}
",
            gone.display(),
            files[0].display()
        ),
    )
    .unwrap();
    let mut harness = start_with(Vec::new(), Some(settings));
    wait_for(&mut harness, "gone.pdf (missing)");

    // The item is not disabled: it tries to open, and the failure says why.
    harness.get_by_label("gone.pdf (missing)").click();
    wait_until(&mut harness, "the message", |h| {
        h.query_by_label_contains("Could not open gone.pdf").is_some()
    });
    assert!(harness.query_by_label("Open PDF…").is_some(), "nothing opened");
    harness.get_by_label("e.pdf").click();
    wait_for(&mut harness, "Close e.pdf");
}

#[test]
fn the_missing_mark_follows_the_file_each_time_the_list_is_shown() {
    let files = make_pdfs("recent-back", &[("b.pdf", &[100.0]), ("c.pdf", &[100.0])]);
    let settings = files[0].with_file_name("settings.txt");
    let away = files[0].with_file_name("away.pdf");
    std::fs::rename(&files[0], &away).unwrap();
    std::fs::write(
        &settings,
        format!(
            "recent={}
recent={}
",
            files[0].display(),
            files[1].display()
        ),
    )
    .unwrap();
    let mut harness = start_with(Vec::new(), Some(settings));
    wait_for(&mut harness, "b.pdf (missing)");
    harness.get_by_label("c.pdf").click();
    wait_for(&mut harness, "Close c.pdf");

    // The file comes back. Opening the menu checks again, so the mark goes.
    std::fs::rename(&away, &files[0]).unwrap();
    harness.get_by_label("Recent files").click();
    wait_for(&mut harness, "b.pdf");
    wait_until(&mut harness, "the mark to go", |h| {
        h.query_by_label("b.pdf (missing)").is_none()
    });

    // It goes again and the last tab closes. The start screen checks again, so the mark returns.
    std::fs::rename(&files[0], &away).unwrap();
    close_active_tab(&mut harness);
    wait_for(&mut harness, "b.pdf (missing)");
}
