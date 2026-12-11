//! User preferences, kept in a small text file of `key=value` lines.

use crate::fsutil::{same_path, write_atomically};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabsAt {
    /// Tabs share the top row with the toolbar.
    #[default]
    Top,
    /// Tabs are a list in a panel on the right.
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolbarAt {
    /// A row at the top of the window.
    #[default]
    Top,
    /// A narrow strip down the left side, so the pages get the window's full height.
    Left,
}

/// The zoom a newly opened tab starts at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenZoom {
    /// The whole page shows.
    #[default]
    FitPage,
    FitWidth,
}

/// How many recently opened files are kept.
pub const MAX_RECENT: usize = 10;

/// One change to the settings. It is applied to what the file holds when it is written, so a
/// change in one Folio window does not undo an earlier change from another. Two windows that
/// write in the same moment can still lose one of the two changes; nothing locks the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    AddRecent(PathBuf),
    SetTabs(TabsAt),
    SetToolbar(ToolbarAt),
    SetUpdateCheck(bool),
    SetOpenZoom(OpenZoom),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub tabs_at: TabsAt,
    pub toolbar_at: ToolbarAt,
    pub open_zoom: OpenZoom,
    /// Check for a newer Folio when it starts. Off unless the user turns it on: without it,
    /// Folio makes no network connection.
    pub update_check: bool,
    /// Recently opened files, newest first. Written one `recent=` line each; a path may hold `=`.
    pub recent: Vec<PathBuf>,
}

impl Settings {
    /// Reads settings text. Unknown keys and bad values keep their defaults.
    pub fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            // Only the first `=` splits the line, so a path may hold more of them.
            match key.trim() {
                "tabs" => match value.trim() {
                    "top" => settings.tabs_at = TabsAt::Top,
                    "right" => settings.tabs_at = TabsAt::Right,
                    _ => {}
                },
                "toolbar" => match value.trim() {
                    "top" => settings.toolbar_at = ToolbarAt::Top,
                    "left" => settings.toolbar_at = ToolbarAt::Left,
                    _ => {}
                },
                "zoom" => match value.trim() {
                    "page" => settings.open_zoom = OpenZoom::FitPage,
                    "width" => settings.open_zoom = OpenZoom::FitWidth,
                    _ => {}
                },
                // Anything but `on` keeps the check off.
                "update_check" => settings.update_check = value.trim() == "on",
                "recent" if !value.is_empty() => settings.keep_recent(PathBuf::from(value)),
                _ => {}
            }
        }
        settings
    }

    /// Adds a path at the end of the list, unless it is there already or the list is full.
    fn keep_recent(&mut self, path: PathBuf) {
        if self.recent.len() < MAX_RECENT && !self.recent.iter().any(|p| same_path(p, &path)) {
            self.recent.push(path);
        }
    }

    /// Puts a file at the top of the recent files, dropping the oldest beyond the limit.
    pub fn add_recent(&mut self, path: &Path) {
        self.recent.retain(|p| !same_path(p, path));
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(MAX_RECENT);
    }

    pub fn apply(&mut self, change: &Change) {
        match change {
            Change::AddRecent(path) => self.add_recent(path),
            Change::SetTabs(tabs_at) => self.tabs_at = *tabs_at,
            Change::SetToolbar(toolbar_at) => self.toolbar_at = *toolbar_at,
            Change::SetUpdateCheck(on) => self.update_check = *on,
            Change::SetOpenZoom(zoom) => self.open_zoom = *zoom,
        }
    }

    pub fn to_text(&self) -> String {
        let tabs = match self.tabs_at {
            TabsAt::Top => "top",
            TabsAt::Right => "right",
        };
        let toolbar = match self.toolbar_at {
            ToolbarAt::Top => "top",
            ToolbarAt::Left => "left",
        };
        let zoom = match self.open_zoom {
            OpenZoom::FitPage => "page",
            OpenZoom::FitWidth => "width",
        };
        let update_check = if self.update_check { "on" } else { "off" };
        let mut text = format!("tabs={tabs}\ntoolbar={toolbar}\nzoom={zoom}\nupdate_check={update_check}\n");
        for path in &self.recent {
            text += &format!("recent={}\n", path.display());
        }
        text
    }

    /// Loads settings; a missing or unreadable file gives the defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).map_or_else(|_| Self::default(), |text| Self::parse(&text))
    }

    /// Writes the file through a temporary file, so a failure never leaves it empty or half written.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_atomically(path, self.to_text().as_bytes())
    }
}

/// Applies one change to the settings file: reads the file again, changes only that, and writes
/// it back. A file that is not there starts from the defaults; one that cannot be read is left
/// alone, so a read failure never turns into a file that has lost its other settings.
pub fn update_file(path: &Path, change: &Change) -> std::io::Result<()> {
    let mut settings = match std::fs::read_to_string(path) {
        Ok(text) => Settings::parse(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(error) => return Err(error),
    };
    settings.apply(change);
    settings.save(path)
}

/// `%APPDATA%\Folio\settings.txt`.
pub fn default_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("Folio").join("settings.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::TempDir;

    #[test]
    fn parses_settings_text() {
        let cases = [
            ("", TabsAt::Top),
            ("tabs=right", TabsAt::Right),
            ("tabs = right\r\n", TabsAt::Right),
            ("tabs=top\n", TabsAt::Top),
            ("tabs=sideways", TabsAt::Top),
            ("other=1\ntabs=right\n", TabsAt::Right),
            ("garbage", TabsAt::Top),
        ];
        for (text, tabs_at) in cases {
            assert_eq!(Settings::parse(text).tabs_at, tabs_at, "{text:?}");
        }
    }

    #[test]
    fn parses_the_toolbar_position() {
        let cases = [
            ("", ToolbarAt::Top),
            ("toolbar=left", ToolbarAt::Left),
            (" toolbar = left \r\n", ToolbarAt::Left),
            ("toolbar=top", ToolbarAt::Top),
            ("toolbar=bottom", ToolbarAt::Top),
            ("tabs=right\ntoolbar=left", ToolbarAt::Left),
        ];
        for (text, toolbar_at) in cases {
            assert_eq!(Settings::parse(text).toolbar_at, toolbar_at, "{text:?}");
        }
    }

    #[test]
    fn parses_the_zoom_new_tabs_start_at() {
        let cases = [
            ("", OpenZoom::FitPage),
            ("zoom=width", OpenZoom::FitWidth),
            (" zoom = width \r\n", OpenZoom::FitWidth),
            ("zoom=page", OpenZoom::FitPage),
            ("zoom=200%", OpenZoom::FitPage),
            ("tabs=right\nzoom=width\nupdate_check=on", OpenZoom::FitWidth),
        ];
        for (text, zoom) in cases {
            assert_eq!(Settings::parse(text).open_zoom, zoom, "{text:?}");
        }
    }

    #[test]
    fn parses_the_update_check() {
        let cases = [
            ("", false),
            ("update_check=on", true),
            (" update_check = on \r\n", true),
            ("update_check=off", false),
            ("update_check=yes", false),
            ("update_check=on\nupdate_check=off", false),
            ("tabs=right\nupdate_check=on\nrecent=C:\\a.pdf", true),
        ];
        for (text, on) in cases {
            assert_eq!(Settings::parse(text).update_check, on, "{text:?}");
        }
    }

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn parses_recent_files() {
        let many: String = (0..15).map(|i| format!("recent=C:\\f{i}.pdf\n")).collect();
        let first_ten: Vec<String> = (0..10).map(|i| format!("C:\\f{i}.pdf")).collect();
        let first_ten: Vec<&str> = first_ten.iter().map(String::as_str).collect();
        let cases = [
            ("", vec![]),
            ("recent=C:\\a.pdf\nrecent=C:\\b.pdf\n", vec!["C:\\a.pdf", "C:\\b.pdf"]),
            // Only the first `=` splits the line.
            ("recent=C:\\x=y\\a=b.pdf\r\n", vec!["C:\\x=y\\a=b.pdf"]),
            ("recent=\n\n\nrecent=C:\\a.pdf\nrecent\n", vec!["C:\\a.pdf"]),
            ("recent=C:\\a.pdf\nrecent=c:\\A.PDF\n", vec!["C:\\a.pdf"]),
            ("tabs=right\nrecent=C:\\a.pdf", vec!["C:\\a.pdf"]),
            (many.as_str(), first_ten),
        ];
        for (text, expected) in cases {
            assert_eq!(Settings::parse(text).recent, paths(&expected), "{text:?}");
        }
    }

    #[test]
    fn adding_a_recent_file_moves_it_to_the_top_and_keeps_ten() {
        let mut settings = Settings::default();
        for i in 0..12 {
            settings.add_recent(Path::new(&format!("C:\\f{i}.pdf")));
        }
        settings.add_recent(Path::new("c:\\F5.pdf"));
        assert_eq!(settings.recent.len(), MAX_RECENT);
        assert_eq!(settings.recent[0], PathBuf::from("c:\\F5.pdf"));
        assert_eq!(settings.recent[1], PathBuf::from("C:\\f11.pdf"));
        assert!(!settings.recent.contains(&PathBuf::from("C:\\f5.pdf")));
        assert!(!settings.recent.contains(&PathBuf::from("C:\\f0.pdf")));
    }

    #[test]
    fn settings_survive_a_save_and_load() {
        let dir = TempDir::new("settings-save");
        let path = dir.path().join("settings.txt");
        let settings = Settings {
            tabs_at: TabsAt::Right,
            toolbar_at: ToolbarAt::Left,
            open_zoom: OpenZoom::FitWidth,
            update_check: true,
            recent: paths(&[r"C:\a=b.pdf", r"C:\c.pdf"]),
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        assert_eq!(Settings::load(&path.with_file_name("missing.txt")), Settings::default());
    }

    #[test]
    fn a_change_is_applied_to_what_the_file_holds_now() {
        let dir = TempDir::new("settings-update");
        let path = dir.path().join("settings.txt");
        // A window that read the file long ago still changes only its own setting.
        update_file(&path, &Change::SetTabs(TabsAt::Right)).unwrap();
        update_file(&path, &Change::AddRecent(PathBuf::from(r"C:\a.pdf"))).unwrap();
        update_file(&path, &Change::AddRecent(PathBuf::from(r"C:\b.pdf"))).unwrap();
        update_file(&path, &Change::SetUpdateCheck(true)).unwrap();
        let settings = Settings::load(&path);
        assert_eq!(settings.tabs_at, TabsAt::Right);
        assert!(settings.update_check);
        assert_eq!(settings.recent, paths(&[r"C:\b.pdf", r"C:\a.pdf"]));

        // A file that cannot be read is left as it is, not replaced by the one change.
        let unreadable = dir.path().join("a-folder");
        std::fs::create_dir(&unreadable).unwrap();
        assert!(update_file(&unreadable, &Change::SetTabs(TabsAt::Top)).is_err());
        assert!(unreadable.is_dir());
    }
}
