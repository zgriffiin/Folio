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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub tabs_at: TabsAt,
}

impl Settings {
    /// Reads settings text. Unknown keys and bad values keep their defaults.
    pub fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if key.trim() == "tabs" {
                match value.trim() {
                    "top" => settings.tabs_at = TabsAt::Top,
                    "right" => settings.tabs_at = TabsAt::Right,
                    _ => {}
                }
            }
        }
        settings
    }

    pub fn to_text(self) -> String {
        let tabs = match self.tabs_at {
            TabsAt::Top => "top",
            TabsAt::Right => "right",
        };
        format!("tabs={tabs}\n")
    }

    /// Loads settings; a missing or unreadable file gives the defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).map_or_else(|_| Self::default(), |text| Self::parse(&text))
    }

    pub fn save(self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_text())
    }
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

    #[test]
    fn settings_survive_a_save_and_load() {
        let path = std::env::temp_dir()
            .join(format!("folio-settings-{}", std::process::id()))
            .join("settings.txt");
        let settings = Settings { tabs_at: TabsAt::Right };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        assert_eq!(Settings::load(&path.with_file_name("missing.txt")), Settings::default());
    }
}
