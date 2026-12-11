//! Writing files so that a failure never damages the file that is already there.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// True when two paths are the same text: Windows file names are not case sensitive, and `/`
/// and `\` mean the same. It never touches the file system.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let text = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    text(a) == text(b)
}

/// The largest "downloaded from the internet" mark that is carried over; a real one is a few lines.
const MAX_MARK: u64 = 64 * 1024;

/// The stream that holds Windows' "downloaded from the internet" mark of `path`.
fn mark_stream(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(":Zone.Identifier");
    name.into()
}

/// The "downloaded from the internet" mark of the file at `path`, if it has one.
pub fn internet_mark(path: &Path) -> Option<Vec<u8>> {
    let stream = mark_stream(path);
    let size = std::fs::metadata(&stream).ok()?.len();
    (size <= MAX_MARK).then(|| std::fs::read(&stream).ok()).flatten()
}

/// Of the "downloaded from the internet" marks `marks`, the one of the least trusted zone: the
/// internet (3) before a trusted site (2), the local network (1) or this PC (0).
pub fn strictest<'a>(marks: impl IntoIterator<Item = &'a [u8]>) -> Option<&'a [u8]> {
    let zone = |mark: &[u8]| {
        let text = String::from_utf8_lossy(mark);
        let zone = text.lines().find_map(|line| line.trim().strip_prefix("ZoneId="));
        zone.and_then(|z| z.trim().parse::<u32>().ok()).unwrap_or(0)
    };
    marks.into_iter().max_by_key(|mark| zone(mark))
}

/// Writes to a new temporary file in the same folder, flushes it to disk, then replaces the
/// target with it.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_marked(path, bytes, None)
}

/// Like `write_atomically`, and gives the new file the "downloaded from the internet" mark
/// `mark` before it takes the target's place, so it is never there without it. A drive that holds
/// no such marks, as some USB and network drives do not, keeps the file without it.
pub fn write_marked(path: &Path, bytes: &[u8], mark: Option<&[u8]>) -> io::Result<()> {
    let (temp, mut file) = create_temp(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    if let Some(mark) = mark {
        let _ = std::fs::write(mark_stream(&temp), mark);
    }
    let Err(error) = replace(path, &temp) else {
        return Ok(());
    };
    if !path.exists() {
        // A failed replace may have moved the target away; the temporary file may be the only
        // copy, so it stays.
        let message = format!("{error} The new file is in {}", temp.display());
        return Err(io::Error::new(error.kind(), message));
    }
    let _ = std::fs::remove_file(&temp);
    Err(error)
}

/// Creates a temporary file in the folder of `path`. Its name is short and does not depend on
/// the target's name, so it fits wherever the target fits. Creation is exclusive, so a file
/// that someone placed at the name is never written through or deleted; the next name is
/// tried instead. No one else can open the file while it is written.
fn create_temp(path: &Path) -> io::Result<(PathBuf, std::fs::File)> {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = path.parent().unwrap_or(Path::new(""));
    for n in 0..100 {
        let temp = dir.join(format!(".folio-{}-{n}.tmp", std::process::id()));
        // `replace` moves the old version to the backup name, so that name must be free too.
        if std::fs::symlink_metadata(temp.with_extension("old")).is_ok() {
            continue;
        }
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&temp);
        match file {
            Ok(file) => return Ok((temp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free temporary file name",
    ))
}

/// Moves `temp` over `target`. An existing target is replaced with `ReplaceFileW`, which keeps
/// the target's permissions and alternate data streams, such as Windows' "downloaded from the
/// internet" mark, so other PDF readers still treat the file with care.
/// Permissions or streams that cannot be carried over do not stop the save; the file then
/// gets the folder's permissions, as a plain rename would give it.
///
/// The old version is moved to a backup name first, so it is never deleted before the new
/// file is in place: on most failures both files keep their names.
fn replace(target: &Path, temp: &Path) -> io::Result<()> {
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_SYMLINK_NOT_SUPPORTED, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        REPLACEFILE_IGNORE_ACL_ERRORS, REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
    };

    let backup = temp.with_extension("old");
    let (target_w, temp_w, backup_w) = (verbatim(target)?, verbatim(temp)?, verbatim(&backup)?);
    // SAFETY: the three names are NUL-terminated UTF-16 strings that live until the call
    // returns, and the exclude and reserved arguments are null.
    let replaced = unsafe {
        ReplaceFileW(
            target_w.as_ptr(),
            temp_w.as_ptr(),
            backup_w.as_ptr(),
            REPLACEFILE_IGNORE_MERGE_ERRORS | REPLACEFILE_IGNORE_ACL_ERRORS,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if replaced != 0 {
        // The backup is the version the user just saved over.
        let _ = std::fs::remove_file(&backup);
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error().and_then(|code| u32::try_from(code).ok()) {
        // There is no file to replace yet, or the target is a link, which a rename replaces
        // as before.
        Some(ERROR_FILE_NOT_FOUND | ERROR_SYMLINK_NOT_SUPPORTED) => std::fs::rename(temp, target),
        // The old version was moved to the backup name, but the new file was not moved in.
        Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2) => finish_or_restore(target, temp, &backup, error),
        // Any other failure leaves both files under their own names.
        _ => Err(error),
    }
}

/// Moves the new file in after a half-done replace, or else moves the old version back.
fn finish_or_restore(target: &Path, temp: &Path, backup: &Path, error: io::Error) -> io::Result<()> {
    if std::fs::rename(temp, target).is_ok() {
        let _ = std::fs::remove_file(backup);
        return Ok(());
    }
    if std::fs::rename(backup, target).is_err() {
        let message = format!("{error} The original file is in {}", backup.display());
        return Err(io::Error::new(error.kind(), message));
    }
    Err(error)
}

/// `path` as an absolute, NUL-terminated `\\?\` path, so a Windows call accepts it beyond 260
/// characters, as the standard library's own file calls do.
fn verbatim(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Prefix};

    let absolute = std::path::absolute(path)?;
    let wide: Vec<u16> = absolute.as_os_str().encode_wide().collect();
    // `\\server\share\…` becomes `\\?\UNC\server\share\…`; `C:\…` becomes `\\?\C:\…`.
    let (prefix, skip) = match absolute.components().next() {
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)) => (r"\\?\", 0),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..)) => (r"\\?\UNC", 1),
        _ => ("", 0),
    };
    Ok(prefix
        .encode_utf16()
        .chain(wide[skip..].iter().copied())
        .chain([0])
        .collect())
}

/// A folder in the temporary folder that is deleted when the test ends.
#[cfg(test)]
pub struct TempDir(PathBuf);

#[cfg(test)]
impl TempDir {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("folio-unit-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strictest_mark_is_the_least_trusted_zone() {
        let mark = |zone: &str| format!("[ZoneTransfer]\r\nZoneId={zone}\r\nHostUrl=about:internet\r\n");
        let (intranet, internet, restricted) = (mark("1"), mark("3"), mark("4"));
        let cases: [(&[&str], Option<&str>); 4] = [
            (&[], None),
            (&[&intranet, &internet], Some(&internet)),
            (&[&internet, &intranet], Some(&internet)),
            (&[&restricted, "[ZoneTransfer]\r\n", &internet], Some(&restricted)),
        ];
        for (marks, expected) in cases {
            let found = strictest(marks.iter().map(|m| m.as_bytes()));
            assert_eq!(found, expected.map(str::as_bytes), "{marks:?}");
        }
    }

    #[test]
    fn verbatim_paths_keep_drive_and_network_paths_apart() {
        let cases = [
            (r"C:\docs\a.pdf", r"\\?\C:\docs\a.pdf"),
            (r"C:\docs\..\a.pdf", r"\\?\C:\a.pdf"),
            (r"\\server\share\a.pdf", r"\\?\UNC\server\share\a.pdf"),
            (r"\\?\C:\docs\a.pdf", r"\\?\C:\docs\a.pdf"),
        ];
        for (path, expected) in cases {
            let wide = verbatim(Path::new(path)).unwrap();
            assert_eq!(String::from_utf16(&wide).unwrap(), format!("{expected}\0"), "{path}");
        }
    }
}
