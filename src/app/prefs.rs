//! Saving the user's settings.

use super::App;
use crate::settings::TabsAt;

impl App {
    pub(super) fn toggle_tabs_at(&mut self) {
        self.settings.tabs_at = match self.settings.tabs_at {
            TabsAt::Top => TabsAt::Right,
            TabsAt::Right => TabsAt::Top,
        };
        self.save_settings();
    }

    /// Writes the settings file, when this run keeps one. A failure is shown.
    pub(super) fn save_settings(&mut self) {
        let result = self.settings_path.as_deref().map(|path| self.settings.save(path));
        if let Some(Err(error)) = result {
            self.tell(format!("Could not save your settings. {error}"), true);
        }
    }
}
