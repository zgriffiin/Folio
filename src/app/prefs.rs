//! The settings file and the Settings window: tab position and the Claude API key.

use super::App;
use super::settings_writer::SettingsWriter;
use crate::api_key::{self, ApiKey, ApiKeyError};
use crate::protect::DpapiProtector;
use crate::settings::{Change, TabsAt};

/// What Settings knows about the saved API key. It never holds the key itself.
#[derive(Default)]
pub enum KeyState {
    /// Not read yet. The key file is read when Settings first opens, not at start.
    #[default]
    Unread,
    Missing,
    /// A key is saved; these are its last four characters.
    Saved(String),
    /// The key file exists but cannot be used; this says why.
    Unusable(String),
}

#[derive(Default)]
pub struct SettingsWindow {
    pub open: bool,
    /// What the user has typed or pasted into the key box.
    pub key_input: String,
    pub key: KeyState,
    /// Why the last key change failed.
    pub problem: Option<String>,
}

impl App {
    pub(super) fn set_tabs_at(&mut self, tabs_at: TabsAt) {
        if self.settings.tabs_at != tabs_at {
            self.settings.tabs_at = tabs_at;
            self.persist(Change::SetTabs(tabs_at));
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
        if matches!(self.settings_window.key, KeyState::Unread) {
            self.settings_window.key = match self.load_api_key() {
                Ok(Some(key)) => KeyState::Saved(key.key_ending()),
                Ok(None) => KeyState::Missing,
                Err(error) => KeyState::Unusable(error.to_string()),
            };
        }
    }

    pub(super) fn close_settings(&mut self) {
        self.settings_window.open = false;
        self.settings_window.key_input.clear();
        self.settings_window.problem = None;
    }

    /// The saved Claude API key, for the code that calls the API. `Ok(None)` means none is saved.
    /// The key is read from disk on each call, so nothing keeps it in memory between calls.
    pub fn load_api_key(&self) -> Result<Option<ApiKey>, ApiKeyError> {
        match &self.key_path {
            Some(path) => api_key::load(path, &DpapiProtector),
            None => Ok(None),
        }
    }

    /// Saves the key the user typed, and clears the box.
    pub(super) fn save_api_key(&mut self) {
        let window = &mut self.settings_window;
        let result = ApiKey::new(&window.key_input).and_then(|key| match &self.key_path {
            Some(path) => api_key::store(path, &key, &DpapiProtector).map(|()| key),
            None => Err(ApiKeyError::Io(std::io::Error::other(
                "Folio has no place to keep the key in this run.",
            ))),
        });
        match result {
            Ok(key) => {
                window.key = KeyState::Saved(key.key_ending());
                window.key_input.clear();
                window.problem = None;
            }
            Err(ApiKeyError::Empty) => window.problem = Some("Paste your API key first.".into()),
            Err(error) => window.problem = Some(format!("Could not save the key. {error}")),
        }
    }

    pub(super) fn remove_api_key(&mut self) {
        let result = self.key_path.as_deref().map_or(Ok(()), api_key::remove);
        let window = &mut self.settings_window;
        match result {
            Ok(()) => {
                window.key = KeyState::Missing;
                window.problem = None;
            }
            Err(error) => window.problem = Some(format!("Could not remove the key. {error}")),
        }
    }
}
