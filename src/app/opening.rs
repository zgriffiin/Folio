//! Opening files: from the Open dialog, dropped on the window, or sent by another Folio.

use super::{App, Closing};
use crate::fsutil::same_path;
use crate::instance::Inbox;
use crate::worker::Command;
use eframe::egui;
use std::path::PathBuf;

impl App {
    pub(super) fn open_dialog(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter("PDF documents", &["pdf"])
            .pick_files()
        {
            self.open(paths);
        }
    }

    /// Opens files in new tabs, or switches to a tab that shows the file already. Paths are
    /// compared as text here; the worker finds the canonical path, and a tab that shows the
    /// same file under another spelling is found when the file has loaded.
    pub fn open(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            let shown = self
                .tabs
                .iter()
                .position(|t| t.path.as_deref().is_some_and(|p| same_path(p, &path)));
            if let Some(index) = shown {
                self.active = index;
                continue;
            }
            if self.opening.iter().any(|p| same_path(p, &path)) {
                continue;
            }
            self.opening.push(path.clone());
            self.worker.send(Command::Open(path));
        }
    }

    /// Opens, from now on, the files that arrive in `inbox`: those of Folios started from
    /// Windows Explorer while this window is open.
    pub fn receive_files(&mut self, inbox: Inbox) {
        inbox.wake_with(&self.egui_ctx);
        self.inbox = Some(inbox);
    }

    /// Opens the files that arrived since the last frame. It runs even while the window is
    /// minimized, so the sender learns at once that the files were taken. A closing window
    /// takes none, and tells the receiver, which then declines at once: the sender opens a
    /// window of its own, without waiting.
    pub(crate) fn open_received(&mut self, ctx: &egui::Context) {
        let closing = self.closing_window(ctx);
        let Some(inbox) = &self.inbox else {
            return;
        };
        inbox.set_closing(closing);
        if closing {
            return;
        }
        if let Some(paths) = inbox.take() {
            self.open(paths);
        }
    }

    /// True while the window is closing or asks whether to: it was asked to close, waits for
    /// saves, or shows the question about unsaved changes. The user may still cancel.
    fn closing_window(&self, ctx: &egui::Context) -> bool {
        self.quit_ready
            || self.waiting_to_quit()
            || matches!(self.closing, Some(Closing::App))
            || ctx.input(|i| i.viewport().close_requested())
    }
}
