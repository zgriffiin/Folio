//! The settings file and the Settings window.

use super::App;
use super::settings_writer::SettingsWriter;
use crate::settings::{Change, OpenZoom, TabsAt, ToolbarAt};

#[derive(Default)]
pub struct SettingsWindow {
    pub open: bool,
}

impl App {
    pub(super) fn set_tabs_at(&mut self, tabs_at: TabsAt) {
        if self.settings.tabs_at != tabs_at {
            self.settings.tabs_at = tabs_at;
            self.persist(Change::SetTabs(tabs_at));
        }
    }

    pub(super) fn set_toolbar_at(&mut self, toolbar_at: ToolbarAt) {
        if self.settings.toolbar_at != toolbar_at {
            self.settings.toolbar_at = toolbar_at;
            self.persist(Change::SetToolbar(toolbar_at));
        }
    }

    /// Tabs opened from now on start at `zoom`; open tabs keep theirs.
    pub(super) fn set_open_zoom(&mut self, zoom: OpenZoom) {
        if self.settings.open_zoom != zoom {
            self.settings.open_zoom = zoom;
            self.persist(Change::SetOpenZoom(zoom));
        }
    }

    /// Writes a settings change in the background, when this run keeps a settings file. The file
    /// is read again and only this change is applied, so other windows' changes are kept.
    pub(super) fn persist(&mut self, change: Change) {
        let Some(path) = self.settings_path.clone() else { return };
        if self.settings_writer.is_none() {
            let ctx = self.egui_ctx.clone();
            match SettingsWriter::start(path, move || ctx.request_repaint()) {
                Ok(writer) => self.settings_writer = Some(writer),
                Err(error) => {
                    self.tell(format!("Could not save your settings. {error}"), true);
                    return;
                }
            }
        }
        if let Some(writer) = &self.settings_writer {
            writer.send(change);
        }
    }

    /// Shows a settings change that could not be written.
    pub(super) fn poll_settings_writer(&mut self) {
        let problems: Vec<String> = self.settings_writer.iter().flat_map(SettingsWriter::problems).collect();
        for problem in problems {
            self.tell(problem, true);
        }
    }

    pub(super) fn open_settings(&mut self) {
        self.settings_window.open = true;
    }

    pub(super) fn close_settings(&mut self) {
        self.settings_window.open = false;
    }
}
