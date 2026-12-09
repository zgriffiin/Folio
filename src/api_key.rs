//! The Claude API key, kept in a file wrapped by Windows DPAPI for the current user.
//!
//! The key is never written to the settings file, to logs, or to `Debug` output. Nothing calls
//! the API yet; the AI assistant will load the key with `App::load_api_key`.

use crate::fsutil::write_atomically;
use crate::protect::{KeyProtector, ProtectError};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum ApiKeyError {
    Io(io::Error),
    Protect(ProtectError),
    Empty,
    NotText,
}

impl fmt::Display for ApiKeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "file error: {error}"),
            Self::Protect(error) => error.fmt(f),
            Self::Empty => f.write_str("the API key is empty"),
            Self::NotText => f.write_str("the stored API key is not text"),
        }
    }
}

impl std::error::Error for ApiKeyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Protect(error) => Some(error),
            Self::Empty | Self::NotText => None,
        }
    }
}

impl From<io::Error> for ApiKeyError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<ProtectError> for ApiKeyError {
    fn from(error: ProtectError) -> Self {
        Self::Protect(error)
    }
}

/// An API key. It never shows in `Debug` output.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// Trims the text. An empty key is refused.
    pub fn new(text: &str) -> Result<Self, ApiKeyError> {
        let text = text.trim();
        if text.is_empty() {
            Err(ApiKeyError::Empty)
        } else {
            Ok(Self(text.to_string()))
        }
    }

    /// The key itself, for the request header. Keep it out of logs.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// The last four characters, which Settings shows.
    pub fn key_ending(&self) -> String {
        let count = self.0.chars().count();
        self.0.chars().skip(count.saturating_sub(4)).collect()
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(<redacted>)")
    }
}

/// `%LOCALAPPDATA%\Folio\api-key.bin`. It is local to this PC, not part of a roaming profile.
pub fn default_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("Folio").join("api-key.bin"))
}

/// Wraps the key and writes it to `path`, through a temporary file, so a failure leaves any
/// earlier key as it was.
pub fn store(path: &Path, key: &ApiKey, protector: &impl KeyProtector) -> Result<(), ApiKeyError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_atomically(path, &protector.protect(key.0.as_bytes())?)?;
    Ok(())
}

/// Reads the key from `path`. `Ok(None)` means no key is stored there. The app passes
/// [`DpapiProtector`]; see `App::load_api_key`.
pub fn load(path: &Path, protector: &impl KeyProtector) -> Result<Option<ApiKey>, ApiKeyError> {
    let wrapped = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let text = String::from_utf8(protector.unprotect(&wrapped)?).map_err(|_| ApiKeyError::NotText)?;
    ApiKey::new(&text).map(Some)
}

/// Deletes the stored key, and any copies of it that an interrupted save left in its folder
/// (`.folio-*.old` and `.folio-*.tmp`). A key that is not there is not an error.
pub fn remove(path: &Path) -> io::Result<()> {
    let key = match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    key.and(remove_backups(path.parent()))
}

/// Deletes every backup and temporary file that `write_atomically` names (`.folio-*.old`,
/// `.folio-*.tmp`) in `folder`. It tries all of them, and reports the first failure.
fn remove_backups(folder: Option<&Path>) -> io::Result<()> {
    let Some(folder) = folder else { return Ok(()) };
    let entries = match std::fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    let mut first_error = Ok(());
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(".folio-") && (name.ends_with(".old") || name.ends_with(".tmp")) {
            let removed = std::fs::remove_file(entry.path());
            first_error = first_error.and(removed);
        }
    }
    first_error
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::TempDir;
    use crate::protect::{DpapiProtector, TestProtector};

    const KEY: &str = "sk-ant-api03-SECRETSECRETSECRET-wxyz";

    /// A folder that goes when the test ends, and the key file in it.
    fn temp_key(name: &str) -> (TempDir, PathBuf) {
        let dir = TempDir::new(&format!("key-{name}"));
        let path = dir.path().join("Folio").join("api-key.bin");
        (dir, path)
    }

    #[test]
    fn store_and_load_round_trip_and_the_wrong_protector_fails() {
        let (_dir, path) = temp_key("round-trip");
        assert!(load(&path, &TestProtector(7)).unwrap().is_none());

        let key = ApiKey::new(&format!("  {KEY}\n")).unwrap();
        store(&path, &key, &TestProtector(7)).unwrap();

        let on_disk = std::fs::read(&path).unwrap();
        assert!(!on_disk.windows(10).any(|w| w == &KEY.as_bytes()[..10]));
        let loaded = load(&path, &TestProtector(7)).unwrap().unwrap();
        assert_eq!(loaded.expose(), KEY);
        assert_eq!(loaded.key_ending(), "wxyz");
        assert!(load(&path, &TestProtector(8)).is_err());

        remove(&path).unwrap();
        assert!(load(&path, &TestProtector(7)).unwrap().is_none());
        remove(&path).unwrap();
    }

    #[test]
    fn empty_keys_are_refused_and_short_keys_show_whole() {
        assert!(matches!(ApiKey::new("  \n"), Err(ApiKeyError::Empty)));
        assert_eq!(ApiKey::new("ab").unwrap().key_ending(), "ab");
    }

    #[test]
    fn debug_and_errors_never_show_the_key() {
        let key = ApiKey::new(KEY).unwrap();
        let shown = format!("{key:?}");
        assert!(!shown.contains("SECRET") && !shown.contains("wxyz"));

        let (_dir, path) = temp_key("wrong-protector");
        store(&path, &key, &TestProtector(1)).unwrap();
        let error = load(&path, &TestProtector(2)).unwrap_err();
        assert!(!format!("{error} {error:?}").contains("SECRET"));
        remove(&path).unwrap();
    }

    #[test]
    fn removing_the_key_also_removes_leftover_backups_of_it() {
        let (_dir, path) = temp_key("backups");
        store(&path, &ApiKey::new(KEY).unwrap(), &TestProtector(7)).unwrap();
        let folder = path.parent().unwrap();
        // What a save that was cut short can leave behind: copies of the old or new wrapped key.
        for name in [".folio-1-1.old", ".folio-22-3.old", ".folio-5-0.tmp", "notes.txt"] {
            std::fs::write(folder.join(name), b"wrapped").unwrap();
        }
        remove(&path).unwrap();
        let mut left: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["notes.txt"]);
    }

    #[test]
    fn works_with_dpapi() {
        let (_dir, path) = temp_key("dpapi");
        let key = ApiKey::new(KEY).unwrap();
        store(&path, &key, &DpapiProtector).unwrap();
        assert_eq!(load(&path, &DpapiProtector).unwrap(), Some(key));
        remove(&path).unwrap();
    }
}
