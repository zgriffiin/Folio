//! Handling what the worker sends back: opened files, saves, page text, blank pages, and renders.

use super::{App, file_name};
use crate::doc::{Document, PageRef};
use crate::engine::{Field, Opened};
use crate::worker::{Command, OpenFailure, Reply};
use eframe::egui;
use std::path::PathBuf;

impl App {
    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
        self.poll_recent();
        self.poll_settings_writer();
        self.poll_signers();
        self.poll_updates(ctx);
        let replies: Vec<Reply> = self.worker.replies().collect();
        for reply in replies {
            match reply {
                Reply::Opened {
                    path,
                    result,
                    first_fields,
                } => self.opened(path, result, first_fields),
                Reply::Saved {
                    tab,
                    path,
                    canonical,
                    result,
                } => self.saved(ctx, tab, (path, canonical), result),
                Reply::Text { source, index, result } => self.text_read(ctx, source, index, result),
                Reply::Blank { tab, place, result } => self.blank_ready(tab, place, result),
                Reply::Fields { source, index, result } => self.fields_read(source, index, result),
                Reply::Spots { source, index, result } => self.spots_read(source, index, result),
                Reply::Markups { source, index, result } => self.markups_read(source, index, result),
                Reply::Changed { tab, from, result } => self.changed(tab, from, result),
                Reply::Printing { page, of } => self.print_progress(page, of),
                Reply::Printed(end) => self.printed(end),
            }
        }
        self.search_step(ctx);
        self.trim_texts();
        let wanted = self.textures.take_wanted();
        let max_side = ctx.input(|i| i.max_texture_side);
        for (key, result) in self.worker.exchange(wanted) {
            // The GPU painter ends the app on a texture over its limit, so refuse it here.
            let result = result.and_then(|image| {
                if image.width().max(image.height()) > max_side {
                    Err("The page is too thin or too wide to draw.".to_string())
                } else {
                    Ok(image)
                }
            });
            match result {
                Ok(image) => self.textures.insert(ctx, key, image),
                Err(error) => {
                    self.textures.mark_failed(key);
                    // A render can fail because its tab was just closed; that is not an error.
                    if self.sizes.contains_key(&key.page.source) {
                        self.tell(format!("A page could not be shown. {error}"), true);
                    }
                }
            }
        }
    }

    fn opened(&mut self, path: PathBuf, result: Result<(PathBuf, Opened), OpenFailure>, first: Option<Vec<Field>>) {
        self.opening.retain(|p| p != &path);
        match result {
            Ok((canonical, opened)) => self.show_opened(path, canonical, opened, first),
            Err(failure) => {
                if failure.missing {
                    self.note_missing(&path);
                }
                self.tell(
                    format!("Could not open {}. {}", file_name(&path), failure.message),
                    true,
                );
            }
        }
    }

    /// Shows a file that opened in a new tab, or, when a tab shows that file already, switches
    /// to that tab and lets go of the copy that was just loaded.
    fn show_opened(&mut self, path: PathBuf, canonical: PathBuf, opened: Opened, first: Option<Vec<Field>>) {
        if let Some(index) = self.tabs.iter().position(|t| t.canonical.as_ref() == Some(&canonical)) {
            self.active = index;
            self.worker.send(Command::Close(vec![opened.id]));
            return;
        }
        let pages = (0..opened.sizes.len() as u32)
            .map(|i| PageRef::new(opened.id, i))
            .collect();
        self.fields.add_source(&opened);
        if let Some(fields) = first {
            self.fields_read(opened.id, 0, Ok(fields));
        }
        self.sizes.insert(opened.id, opened.sizes);
        let name = file_name(&path);
        self.remember_recent(&path);
        self.add_tab(Some(path), name, Document::from_file(pages));
        if let Some(tab) = self.tab_mut() {
            tab.canonical = Some(canonical);
        }
    }
}
