//! Copies that only undo or redo can reach leave memory for temporary files, and come back when
//! they are needed (issue #14). The tests take turns, so the files each one looks for in the
//! temporary folder are its own: source numbers start at 1 in every test.

mod common;

use common::form::write_form;
use common::*;
use egui::accesskit::Toggled;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use folio::app::App;
use folio::doc::{PageRef, SourceId};
use folio::engine::{Change, Fill, FillValue, Library};
use folio::worker::{Command, RenderKey, Reply, Worker};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

static TURN: Mutex<()> = Mutex::new(());

/// A test's turn. It ends after the test's own app, worker or library is gone, and once the
/// files they parked are deleted: a worker thread can still be parking as its test returns.
struct Turn {
    _held: MutexGuard<'static, ()>,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !files_starting(&format!("folio-undo-{}-", std::process::id())).is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Waits for the turn of the calling test. Declare it first, so it is dropped last.
fn my_turn() -> Turn {
    Turn {
        _held: TURN.lock().unwrap_or_else(|e| e.into_inner()),
    }
}

/// The temporary files that hold parked source `id` of this test process.
fn parked_files(id: SourceId) -> Vec<PathBuf> {
    files_starting(&format!("folio-undo-{}-{id}-", std::process::id()))
}

fn files_starting(prefix: &str) -> Vec<PathBuf> {
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix))
        })
        .collect()
}

fn fill_name(value: &str) -> Change {
    Change::Fill(Fill {
        index: 0,
        annot: 0,
        value: FillValue::Text(value.into()),
    })
}

/// A filled-in copy leaves memory for a temporary file, comes back as it was, filled-in value
/// and all, and its file is gone once the copy is closed. The PDF the user opened stays loaded.
#[test]
fn a_parked_copy_comes_back_as_it_was_and_leaves_no_file() {
    let _turn = my_turn();
    let mut lib = Library::new().unwrap();
    let form = lib.open_bytes(common::form::form_pdf()).unwrap().id;
    let copy = lib.change(form, &fill_name("Ann")).unwrap().id;
    let page = PageRef::new(copy, 0);
    let before = lib.render(page, 300).unwrap().rgba;

    lib.park(form);
    assert!(
        !lib.is_parked(form) && parked_files(form).is_empty(),
        "an opened PDF stays"
    );
    lib.park(copy);
    assert!(lib.is_parked(copy) && lib.render(page, 300).is_err(), "unloaded");
    assert_eq!(parked_files(copy).len(), 1, "kept in a temporary file");

    lib.wake([copy]);
    assert_eq!(lib.render(page, 300).unwrap().rgba, before, "drawn as before");
    let name = lib.fields(copy, 0).unwrap().into_iter().find(|f| f.name == "name");
    assert_eq!(name.unwrap().value, "Ann");
    lib.park(copy);
    lib.close(copy);
    assert!(parked_files(copy).is_empty(), "the file is gone");
}

/// Waits for the next reply that `pick` takes, until `deadline`.
fn reply<T>(worker: &Worker, deadline: Instant, what: &str, pick: impl Fn(Reply) -> Option<T>) -> T {
    loop {
        if let Some(found) = worker.replies().next().and_then(&pick) {
            return found;
        }
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A parked copy is loaded again when a page of it is wanted, as after an undo.
#[test]
fn a_parked_copy_is_drawn_when_it_is_wanted_again() {
    let _turn = my_turn();
    let mut worker = Worker::start(|| {}).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    worker.send(Command::Open(write_form("undo-memory-worker")));
    let form = reply(&worker, deadline, "the form did not open", |r| match r {
        Reply::Opened { result, .. } => Some(result.unwrap().1.id),
        _ => None,
    });
    worker.send(Command::Change {
        tab: 0,
        source: form,
        change: fill_name("Ann"),
    });
    let copy = reply(&worker, deadline, "the field was not filled in", |r| match r {
        Reply::Changed { result, .. } => Some(result.unwrap().id),
        _ => None,
    });
    worker.send(Command::Park(vec![copy]));
    while parked_files(copy).is_empty() {
        assert!(Instant::now() < deadline, "the copy was not parked");
        std::thread::sleep(Duration::from_millis(1));
    }
    let page = RenderKey {
        page: PageRef::new(copy, 0),
        width: 300,
    };
    let drawn = loop {
        if let Some((_, result)) = worker.exchange(vec![page]).pop() {
            break result;
        }
        assert!(Instant::now() < deadline, "the page was not drawn");
        std::thread::sleep(Duration::from_millis(1));
    };
    assert!(drawn.is_ok(), "{:?}", drawn.err());
    assert!(parked_files(copy).is_empty(), "loaded from its file");
}

fn is_on(harness: &Harness<'_, App>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().toggled() == Some(Toggled::True)
}

fn press(harness: &mut Harness<'_, App>, key: Key, times: usize) {
    for _ in 0..times {
        harness.key_press_modifiers(Modifiers::COMMAND, key);
        harness.run_steps(2);
    }
}

/// Undo and redo go back and forth through a copy that was moved out of memory, and a save
/// there keeps it. After three changes, the copy the first change made (source 2) is two undo
/// steps away, so it is parked.
#[test]
fn undo_and_redo_reach_copies_moved_out_of_memory() {
    let _turn = my_turn();
    let path = write_form("undo-memory-app");
    let mut harness = start(vec![path.clone()]);
    wait_for(&mut harness, "Field name");
    // The field clicked, and whether it is on afterwards.
    for (field, on) in [("Field agree", true), ("Field choice 2", true), ("Field agree", false)] {
        harness.get_by_label(field).click();
        wait_until(&mut harness, field, |h| is_on(h, field) == on);
    }
    wait_until(&mut harness, "the first copy to be parked", |_| {
        !parked_files(2).is_empty()
    });

    press(&mut harness, Key::Z, 2);
    wait_until(&mut harness, "the first change only", |h| {
        is_on(h, "Field agree") && is_on(h, "Field choice 1")
    });
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    wait_until(&mut harness, "the save", |h| {
        h.query_by_label("form.pdf (unsaved changes)").is_none()
    });
    let mut lib = Library::new().unwrap();
    let saved = lib.open(&path).unwrap().id;
    let agree = lib.fields(saved, 0).unwrap().into_iter().find(|f| f.name == "agree");
    assert!(agree.unwrap().on, "the saved file has the first change");
    press(&mut harness, Key::Z, 1);
    wait_until(&mut harness, "the form as it was opened", |h| {
        !is_on(h, "Field agree") && is_on(h, "Field choice 1")
    });
    press(&mut harness, Key::Y, 3);
    wait_until(&mut harness, "all three changes back", |h| {
        !is_on(h, "Field agree") && is_on(h, "Field choice 2")
    });
}
