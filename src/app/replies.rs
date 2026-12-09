//! Handling what the worker sends back: opened files, saves, page text, blank pages, and renders.

use super::{App, file_name};
use crate::doc::{Document, PageRef};
use crate::worker::Reply;
use eframe::egui;
use std::path::PathBuf;

impl App {
    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
        self.poll_recent();
        self.poll_settings_writer();
        let replies: Vec<Reply> = self.worker.replies().collect();
        for reply in replies {
            match reply {
                Reply::Opened { path, result } => self.opened(path, result),
                Reply::Saved { tab, path, result } => self.saved(ctx, tab, path, result),
                Reply::Text { source, index, result } => self.text_read(ctx, source, index, result),
                Reply::Blank { tab, at, result } => self.blank_ready(tab, at, result),
            }
        }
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

    fn opened(&mut self, path: PathBuf, result: Result<crate::engine::Opened, String>) {
        self.opening.retain(|p| p != &path);
        match result {
            Ok(opened) => {
                let pages = (0..opened.sizes.len() as u32)
                    .map(|i| PageRef::new(opened.id, i))
                    .collect();
                self.sizes.insert(opened.id, opened.sizes);
                let name = file_name(&path);
                self.remember_recent(&path);
                self.add_tab(Some(path), name, Document::from_file(pages));
            }
            Err(error) => {
                self.note_open_failed(&path);
                self.tell(format!("Could not open {}. {error}", file_name(&path)), true);
            }
        }
    }
}
