//! User preferences, kept in a small text file of `key=value` lines.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabsAt {
    /// Tabs share the top row with the toolbar.
    #[default]
    Top,
    /// Tabs are a list in a panel on the right.
    Right,
}

/// How many recently opened files are kept.
pub const MAX_RECENT: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub tabs_at: TabsAt,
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

    pub fn to_text(&self) -> String {
        let tabs = match self.tabs_at {
            TabsAt::Top => "top",
            TabsAt::Right => "right",
        };
        let mut text = format!("tabs={tabs}\n");
        for path in &self.recent {
            text += &format!("recent={}\n", path.display());
        }
        text
    }

    /// Loads settings; a missing or unreadable file gives the defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).map_or_else(|_| Self::default(), |text| Self::parse(&text))
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_text())
    }
}

/// Windows file names are not case sensitive.
fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// `%APPDATA%\Folio\settings.txt`.
pub fn default_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("Folio").join("settings.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let path = std::env::temp_dir()
            .join(format!("folio-settings-{}", std::process::id()))
            .join("settings.txt");
        let settings = Settings {
            tabs_at: TabsAt::Right,
            recent: paths(&["C:\\a=b.pdf", "C:\\c.pdf"]),
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        assert_eq!(Settings::load(&path.with_file_name("missing.txt")), Settings::default());
    }
}
