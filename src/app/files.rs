//! The Open dialog, saving documents, closing tabs, and closing the window without losing
//! unsaved changes.
//!
//! Saves run on the worker thread. A tab may have several saves queued; the worker handles
//! them in order, so each reply belongs to the oldest queued save of its tab. Closing a tab
//! or the window after a save checks again for changes made while the save ran.

use super::{App, Closing, Tab, file_name};
use crate::doc::SourceId;
use crate::worker::Command;
use eframe::egui::{self, ViewportCommand};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

impl App {
    pub(super) fn saved(
        &mut self,
        ctx: &egui::Context,
        tab_id: u64,
        (path, canonical): (PathBuf, Option<PathBuf>),
        result: Result<(), String>,
    ) {
        let queue = self.saving.entry(tab_id).or_default();
        let pages = queue.pop_front();
        let tab_idle = queue.is_empty();
        if tab_idle {
            self.saving.remove(&tab_id);
        }
        match (result, pages) {
            (Ok(()), Some(pages)) => self.record_save(tab_id, path, canonical, pages),
            (Ok(()), None) => {}
            (Err(error), _) => {
                self.close_after_save.remove(&tab_id);
                self.quit_after_saves = None;
                self.tell(error, true);
            }
        }
        if tab_idle && self.close_after_save.remove(&tab_id) {
            self.close_or_ask_again(tab_id);
        }
        if let Some(discard) = self.quit_after_saves
            && self.saving.is_empty()
        {
            self.quit(ctx, discard);
        }
    }

    fn record_save(&mut self, tab_id: u64, path: PathBuf, canonical: Option<PathBuf>, pages: Vec<crate::doc::PageRef>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return;
        };
        tab.name = file_name(&path);
        tab.path = Some(path);
        tab.canonical = canonical;
        tab.doc.mark_saved(pages);
        let text = format!("Saved {}.", tab.name);
        self.tell(text, false);
    }

    /// Closes a tab after "Save", unless it was edited while the save ran.
    fn close_or_ask_again(&mut self, tab_id: u64) {
        let modified = self.tabs.iter().any(|t| t.id == tab_id && t.doc.is_modified());
        if modified {
            self.closing = Some(Closing::Tab(tab_id));
        } else {
            self.close_tab_now(tab_id);
        }
    }

    pub(super) fn save_active(&mut self, choose_path: bool) {
        if let Some(id) = self.tab().map(|t| t.id) {
            self.save_tab(id, choose_path);
        }
    }

    /// Starts saving a tab. Returns false when the save did not start; a problem is shown.
    pub(crate) fn save_tab(&mut self, id: u64, choose_path: bool) -> bool {
        match self.start_save(id, choose_path) {
            Ok(()) => true,
            Err(error) => {
                if let Some(error) = error {
                    self.tell(error, true);
                }
                false
            }
        }
    }

    /// `Err(None)` means the user cancelled the file dialog; `Err(Some(_))` explains a problem.
    fn start_save(&mut self, id: u64, choose_path: bool) -> Result<(), Option<String>> {
        let tab = self.tabs.iter().find(|t| t.id == id).ok_or(None)?;
        let path = match (&tab.path, choose_path) {
            (Some(path), false) => path.clone(),
            _ => ask_save_path(tab)?,
        };
        let pages = tab.doc.pages().to_vec();
        self.saving.entry(id).or_default().push_back(pages.clone());
        self.worker.send(Command::Save { tab: id, pages, path });
        Ok(())
    }

    pub(super) fn request_close_tab(&mut self, id: u64) {
        let modified = self.tabs.iter().any(|t| t.id == id && t.doc.is_modified());
        if modified {
            self.closing = Some(Closing::Tab(id));
        } else if self.saving.contains_key(&id) {
            // Close once the running save has finished.
            self.close_after_save.insert(id);
        } else {
            self.close_tab_now(id);
        }
    }

    /// The user chose "Save" in the close dialog for a tab.
    pub(crate) fn save_and_close_tab(&mut self, id: u64) {
        if self.save_tab(id, false) {
            self.close_after_save.insert(id);
        }
    }

    pub(crate) fn close_tab_now(&mut self, id: u64) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.tabs.remove(index);
        // Dropping the conversation stops its request and its thread.
        self.assistant.chats.remove(&id);
        if self.active > index || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.release_unused_sources();
    }

    /// Unloads source PDFs that no tab can reach any more, including through undo.
    pub(super) fn release_unused_sources(&mut self) {
        let used: HashSet<SourceId> = self.tabs.iter().flat_map(|t| t.doc.sources()).collect();
        self.texts.retain_sources(&used);
        let unused: Vec<SourceId> = self.sizes.keys().filter(|id| !used.contains(id)).copied().collect();
        if unused.is_empty() {
            return;
        }
        for id in &unused {
            self.sizes.remove(id);
        }
        self.worker.send(Command::Close(unused));
    }

    /// Called every frame: keeps the window open while documents have unsaved changes or a
    /// save is still being written.
    pub(crate) fn guard_close(&mut self, ctx: &egui::Context) {
        if self.quit_ready || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if self.waiting_to_quit() {
            // Already closing once the saves finish.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            return;
        }
        let modified = self.tabs.iter().any(|t| t.doc.is_modified());
        if !modified && self.saving.is_empty() {
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        if modified {
            self.closing = Some(Closing::App);
        } else {
            self.quit(ctx, false);
        }
    }

    /// The user chose "Save all" when closing the window.
    pub(crate) fn save_all_and_quit(&mut self, ctx: &egui::Context) {
        let ids: Vec<u64> = self.tabs.iter().filter(|t| t.doc.is_modified()).map(|t| t.id).collect();
        for id in ids {
            if let Err(error) = self.start_save(id, false) {
                match error {
                    Some(error) => self.tell(format!("{error} Closing was cancelled."), true),
                    None => self.tell("Closing was cancelled.", false),
                }
                return;
            }
        }
        self.quit(ctx, false);
    }

    /// True while the window waits for saves to finish before it closes.
    pub(crate) fn waiting_to_quit(&self) -> bool {
        self.quit_after_saves.is_some()
    }

    /// The user chose to keep the window open while it waited for saves.
    pub(crate) fn cancel_quit(&mut self) {
        self.quit_after_saves = None;
        self.tell("Closing was cancelled.", false);
    }

    /// Closes the window once every save has finished. Unless `discard` is set, it asks
    /// again if a document still has unsaved changes at that point.
    pub(crate) fn quit(&mut self, ctx: &egui::Context, discard: bool) {
        if !self.saving.is_empty() {
            self.quit_after_saves = Some(discard);
            self.tell("Finishing saving before closing…", false);
            return;
        }
        self.quit_after_saves = None;
        if !discard && self.tabs.iter().any(|t| t.doc.is_modified()) {
            self.closing = Some(Closing::App);
            return;
        }
        self.quit_ready = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    pub(super) fn open_dialog(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter("PDF documents", &["pdf"])
            .pick_files()
        {
            self.open(paths);
        }
    }
}

/// Asks where to save. `Err(None)` means the user cancelled; `Err(Some(_))` explains a problem.
fn ask_save_path(tab: &Tab) -> Result<PathBuf, Option<String>> {
    let mut dialog = rfd::FileDialog::new().add_filter("PDF document", &["pdf"]);
    let name = if tab.name.to_lowercase().ends_with(".pdf") {
        tab.name.clone()
    } else {
        format!("{}.pdf", tab.name)
    };
    dialog = dialog.set_file_name(name);
    if let Some(dir) = tab.path.as_deref().and_then(Path::parent) {
        dialog = dialog.set_directory(dir);
    }
    let chosen = dialog.save_file().ok_or(None)?;
    with_pdf_extension(chosen)
}

/// Adds ".pdf" when the chosen name lacks it. The file dialog only asked about overwriting
/// the name as typed, so a different existing file is never replaced without asking.
fn with_pdf_extension(chosen: PathBuf) -> Result<PathBuf, Option<String>> {
    if chosen.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return Ok(chosen);
    }
    let mut path = chosen.into_os_string();
    path.push(".pdf");
    let path = PathBuf::from(path);
    if path.exists() {
        return Err(Some(format!(
            "{} already exists. Save again and choose another name.",
            path.display()
        )));
    }
    Ok(path)
}
