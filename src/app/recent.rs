//! Recently opened files: remembering them, and finding out which no longer exist.
//!
//! The check for missing files runs on its own thread, once, when the list is first shown, so
//! a slow or unreachable network drive never freezes the window.

use super::App;
use crate::settings::Change;
use eframe::egui;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

#[derive(Default)]
pub struct Recent {
    /// The running check, which sends the files that are missing.
    checking: Option<Receiver<Vec<PathBuf>>>,
    checked: bool,
    missing: HashSet<PathBuf>,
}

impl Recent {
    pub fn is_missing(&self, path: &Path) -> bool {
        self.missing.contains(path)
    }
}

impl App {
    /// Starts the check for missing files, the first time the recent files are shown.
    pub(crate) fn check_recent(&mut self, ctx: &egui::Context) {
        if self.recent.checked || self.settings.recent.is_empty() {
            return;
        }
        self.recent.checked = true;
        let files = self.settings.recent.clone();
        let (sender, receiver) = channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("recent-files".into()).spawn(move || {
            let missing = files.into_iter().filter(|f| !f.exists()).collect();
            let _ = sender.send(missing);
            ctx.request_repaint();
        });
        // Without the thread the files simply show as not missing.
        if spawned.is_ok() {
            self.recent.checking = Some(receiver);
        }
    }

    pub(super) fn poll_recent(&mut self) {
        if let Some(receiver) = &self.recent.checking
            && let Ok(missing) = receiver.try_recv()
        {
            self.recent.missing.extend(missing);
            self.recent.checking = None;
        }
    }

    /// Puts a file that opened at the top of the recent files.
    pub(super) fn remember_recent(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.recent.missing.remove(&path);
        self.settings.add_recent(&path);
        self.persist(Change::AddRecent(path));
    }

    /// A file failed to open: remember it as missing, when that is why.
    pub(super) fn note_open_failed(&mut self, path: &Path) {
        if !path.exists() {
            let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
            self.recent.missing.insert(path);
        }
    }

    /// Opens a file from the recent list, unless it is known to be missing.
    pub(super) fn open_recent(&mut self, path: PathBuf) {
        if self.recent.is_missing(&path) {
            let name = super::file_name(&path);
            self.tell(format!("{name} is missing. It was moved, renamed, or deleted."), true);
        } else {
            self.open(vec![path]);
        }
    }
}
