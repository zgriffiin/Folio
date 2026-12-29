//! Saving documents, closing tabs, and closing the window without losing unsaved changes.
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
                self.cancel_update();
                self.tell(error, true);
            }
        }
        if tab_idle && self.close_after_save.remove(&tab_id) {
            self.request_close_tab(tab_id);
        }
        if let Some(discard) = self.quit_after_saves
            && !self.work_running()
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
        self.finish_markup();
        let tab = self.tabs.iter().find(|t| t.id == id).ok_or(None)?;
        let path = match (&tab.path, choose_path) {
            (Some(path), false) => path.clone(),
            _ => with_pdf_extension((self.save_dialog)(tab).ok_or(None)?)?,
        };
        let pages = tab.doc.pages().to_vec();
        self.saving.entry(id).or_default().push_back(pages.clone());
        if self.changing(id) {
            // A field, signature or markup is still being put in; the save waits for it.
            self.changes.save_later(id, path);
        } else {
            self.worker.send(Command::Save { tab: id, pages, path });
        }
        Ok(())
    }

    pub(super) fn request_close_tab(&mut self, id: u64) {
        // Text typed into a field is a change to ask about.
        self.finish_editing(true);
        let modified = self.tabs.iter().any(|t| t.id == id && self.unsaved(t));
        if self.changes.save_waits(id) {
            // A save the user asked for waits for the tab's changes and will hold them, so the
            // question waits for it too (#45). It is asked then only if changes are still unsaved.
            self.close_after_save.insert(id);
        } else if modified {
            self.closing = Some(Closing::Tab(id));
        } else if self.saving.contains_key(&id) {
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
        self.signing.signed.close_tab(id);
        self.marking.close_tab(id);
        // Saves that waited for the tab's changes will not run now.
        let (waiting, copies) = self.changes.close_tab(id);
        self.forget_waiting_saves(id, waiting);
        if self.active > index || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        // Pages the user copied out of the tab are kept, as they are now.
        for copy in copies {
            let to = copy.to;
            self.put_copy(copy);
            if let Some((to, _)) = to {
                self.changes_made(to);
            }
        }
        self.release_unused_sources();
    }

    /// Unloads source PDFs that no tab can reach any more, including through undo.
    pub(super) fn release_unused_sources(&mut self) {
        let mut used: HashSet<SourceId> = self.tabs.iter().flat_map(|t| t.doc.sources()).collect();
        // A print job still needs the pages it prints.
        used.extend(self.printing.iter().flat_map(|p| p.sources.iter().copied()));
        self.texts.retain_sources(&used);
        self.retain_field_sources(&used);
        self.retain_spot_sources(&used);
        self.retain_markup_sources(&used);
        self.signing.signed.retain_sources(&used);
        let unused: Vec<SourceId> = self.sizes.keys().filter(|id| !used.contains(id)).copied().collect();
        if unused.is_empty() {
            return;
        }
        for id in &unused {
            self.sizes.remove(id);
        }
        self.worker.send(Command::Close(unused));
    }

    /// Called every frame: keeps the window open while documents have unsaved changes, a
    /// save is still being written, or a print job is still running.
    pub(crate) fn guard_close(&mut self, ctx: &egui::Context) {
        if self.quit_ready || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        // Text typed into a field is a change to ask about.
        self.finish_editing(true);
        if self.waiting_to_quit() {
            // Already closing once the saves and the print finish.
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            return;
        }
        let modified = self.tabs.iter().any(|t| self.unsaved(t));
        if !modified && !self.work_running() {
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
        let ids: Vec<u64> = self.tabs.iter().filter(|t| self.unsaved(t)).map(|t| t.id).collect();
        for id in ids {
            if let Err(error) = self.start_save(id, false) {
                self.cancel_update();
                match error {
                    Some(error) => self.tell(format!("{error} Closing was cancelled."), true),
                    None => self.tell("Closing was cancelled.", false),
                }
                return;
            }
        }
        self.quit(ctx, false);
    }

    /// True while a save is being written or a print job runs: closing the window now would
    /// cut it short.
    pub(super) fn work_running(&self) -> bool {
        !self.saving.is_empty() || self.printing.is_some()
    }

    /// True while the window waits for saves and the print to finish before it closes.
    pub(crate) fn waiting_to_quit(&self) -> bool {
        self.quit_after_saves.is_some()
    }

    /// What the window waits for before it closes.
    pub(crate) fn quit_wait_text(&self) -> &'static str {
        if self.saving.is_empty() {
            "Finishing printing before closing…"
        } else {
            "Finishing saving before closing…"
        }
    }

    /// The user chose to keep the window open while it waited for saves.
    pub(crate) fn cancel_quit(&mut self) {
        self.quit_after_saves = None;
        self.cancel_update();
        self.tell("Closing was cancelled.", false);
    }

    /// Closes the window once every save and the print job have finished. Unless `discard` is
    /// set, it asks again if a document still has unsaved changes at that point.
    pub(crate) fn quit(&mut self, ctx: &egui::Context, discard: bool) {
        if !discard {
            self.finish_markup();
        }
        if self.work_running() {
            self.quit_after_saves = Some(discard);
            return;
        }
        self.quit_after_saves = None;
        if !discard && self.tabs.iter().any(|t| self.unsaved(t)) {
            self.closing = Some(Closing::App);
            return;
        }
        if !self.start_setup() {
            return;
        }
        self.quit_ready = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

/// Shows the Save As dialog for a tab. `None` means the user cancelled.
pub(super) fn save_dialog(tab: &Tab) -> Option<PathBuf> {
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
    dialog.save_file()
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
