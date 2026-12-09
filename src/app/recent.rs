//! Recently opened files: remembering them, and finding out which no longer exist.
//!
//! The check for missing files runs on its own thread, each time the list is shown, so a slow
//! or unreachable network drive never freezes the window.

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
    /// The start screen has asked for a check since it was last hidden.
    start_checked: bool,
    missing: HashSet<PathBuf>,
}

impl Recent {
    pub fn is_missing(&self, path: &Path) -> bool {
        self.missing.contains(path)
    }
}

impl App {
    /// Starts a check for missing files, unless one is running. It runs each time the menu
    /// opens, so a file that came back, or went away, shows as it is now.
    pub(crate) fn check_recent(&mut self, ctx: &egui::Context) {
        if self.recent.checking.is_some() || self.settings.recent.is_empty() {
            return;
        }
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

    /// Checks when the start screen is shown again after it was hidden by a tab.
    pub(crate) fn check_recent_on_start_screen(&mut self, ctx: &egui::Context) {
        if !self.recent.start_checked {
            self.recent.start_checked = true;
            self.check_recent(ctx);
        }
    }

    pub(super) fn poll_recent(&mut self) {
        if !self.tabs.is_empty() {
            self.recent.start_checked = false;
        }
        if let Some(receiver) = &self.recent.checking
            && let Ok(missing) = receiver.try_recv()
        {
            self.recent.missing = missing.into_iter().collect();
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

    /// A file failed to open because it is not there: mark it as missing.
    pub(super) fn note_missing(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.recent.missing.insert(path);
    }
}
