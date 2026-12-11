//! The update's files on disk: a download folder that only this Windows account can change,
//! and the start of the setup after one more check of the file.

use super::{MAX_SETUP, net};
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, FILE_NAME_NORMALIZED, FILE_SHARE_READ, GetFinalPathNameByHandleW, GetLongPathNameW,
    VOLUME_NAME_DOS,
};

/// Who may use the download folder: its owner and the system, with full control, and the
/// administrators, who may only read and run it (`0x1200a9`), because the setup of an
/// all-users install runs as an administrator, who may be another account. Nobody else.
/// `P` stops it inheriting the permissions of its parent folder; `OICI` gives the same
/// permissions to the files inside.
const PRIVATE_FOLDER: &str = "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)(A;OICI;0x1200a9;;;BA)";

/// Makes a new folder with the permissions of `PRIVATE_FOLDER`. It fails when the folder
/// exists already, so a folder made by someone else is never used.
pub fn create_private_folder(path: &Path) -> std::io::Result<()> {
    let descriptor_text: Vec<u16> = PRIVATE_FOLDER.encode_utf16().chain([0]).collect();
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: both strings are NUL-terminated and outlive the calls. The descriptor is made by
    // the first call, checked before use, and freed once with `LocalFree`, after the last call
    // that reads it. The error is read before `LocalFree` can change it.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            descriptor_text.as_ptr(),
            SDDL_REVISION_1,
            &raw mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let made = CreateDirectoryW(path.as_ptr(), &raw const attributes);
        let error = std::io::Error::last_os_error();
        LocalFree(descriptor);
        if made == 0 { Err(error) } else { Ok(()) }
    }
}

/// Runs `start` only if the file at `path` still has the SHA-256 `expected`. The file is held
/// open for reading with no sharing for writing or deleting until `start` has returned, so
/// nothing can swap it between the check and the start of the program.
pub fn start_if_unchanged(
    path: &Path,
    expected: &[u8; 32],
    start: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|e| format!("The downloaded file could not be read. {e}"))?;
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_SETUP as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("The downloaded file could not be read. {e}"))?;
    if net::sha256(&bytes)? != *expected {
        return Err("The downloaded file changed.".into());
    }
    // The program is started by path, so the path must still lead to the file that was
    // checked: a folder link (junction) swapped into it would lead somewhere else.
    if !crate::fsutil::same_path(&final_path(&file)?, &long_path(path)?) {
        return Err("The downloaded file is not where Folio saved it.".into());
    }
    let result = start();
    drop(file);
    result
}

/// Deletes the download folders of earlier updates in `base`. A folder still in use (a setup
/// that is still running) stays until a later start.
pub fn remove_old_downloads(base: &Path) {
    let Ok(entries) = std::fs::read_dir(base) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with("Folio-update-") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The full path of `path` with short folder names (such as `RUNNER~1`) written out, as
/// `final_path` writes them. Folder links stay as they are.
fn long_path(path: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let wide: Vec<u16> = absolute.as_os_str().encode_wide().chain([0]).collect();
    let mut buffer = vec![0u16; 1024];
    // SAFETY: `wide` ends in NUL; the buffer's length is passed, and Windows writes at most
    // that many characters.
    let length = unsafe { GetLongPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err("The downloaded file could not be found again.".into());
    }
    Ok(PathBuf::from(String::from_utf16_lossy(&buffer[..length])))
}

/// The path that an open file really has, with every folder link resolved.
fn final_path(file: &std::fs::File) -> Result<PathBuf, String> {
    use std::os::windows::io::AsRawHandle;
    let mut buffer = vec![0u16; 1024];
    // SAFETY: the handle is open for as long as `file` lives; the buffer's length is passed,
    // and Windows writes at most that many characters.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    } as usize;
    if length == 0 || length >= buffer.len() {
        return Err("The downloaded file could not be found again.".into());
    }
    let text = String::from_utf16_lossy(&buffer[..length]);
    // `\\?\C:\…` is `C:\…`; `\\?\UNC\server\…` is `\\server\…`.
    let plain = match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    };
    Ok(PathBuf::from(plain))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows_sys::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;
    use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, GetFileSecurityW};

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("folio-files-test-{}-{name}", std::process::id()))
    }

    /// The DACL of a folder, as text.
    fn dacl_of(path: &Path) -> String {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut needed = 0;
        let mut descriptor = vec![0u8; 1024];
        let mut text: *mut u16 = null_mut();
        // SAFETY: the buffer is as long as `needed` says; the text is made by Windows, read up
        // to its NUL, and freed once.
        unsafe {
            let ok = GetFileSecurityW(
                wide.as_ptr(),
                DACL_SECURITY_INFORMATION,
                descriptor.as_mut_ptr().cast(),
                descriptor.len() as u32,
                &raw mut needed,
            );
            assert!(ok != 0, "GetFileSecurityW: {}", std::io::Error::last_os_error());
            let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor.as_ptr().cast_mut().cast(),
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &raw mut text,
                null_mut(),
            );
            assert!(ok != 0, "to text: {}", std::io::Error::last_os_error());
            let length = (0..).take_while(|&i| *text.add(i) != 0).count();
            let result = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
            LocalFree(text.cast());
            result
        }
    }

    #[test]
    fn the_download_folder_is_private_and_never_reused() {
        let folder = temp_path("private");
        create_private_folder(&folder).unwrap();
        // Protected (`P`: not inherited from the parent folder), with only these entries.
        assert_eq!(dacl_of(&folder), PRIVATE_FOLDER);
        assert!(create_private_folder(&folder).is_err(), "an existing folder is refused");
        std::fs::remove_dir(&folder).unwrap();
    }

    #[test]
    fn a_file_that_changed_is_not_started_and_a_file_that_did_not_is_held() {
        let file = temp_path("setup.exe");
        std::fs::write(&file, b"abc").unwrap();
        let expected = net::sha256(b"abc").unwrap();

        let started = Cell::new(false);
        start_if_unchanged(&file, &expected, || {
            started.set(true);
            // Held while the program starts: nobody can write to or delete the file now.
            assert!(std::fs::OpenOptions::new().write(true).open(&file).is_err());
            assert!(std::fs::remove_file(&file).is_err());
            Ok(())
        })
        .unwrap();
        assert!(started.get());
        // Released again once the program has started.
        std::fs::OpenOptions::new().write(true).open(&file).unwrap();

        std::fs::write(&file, b"abd").unwrap();
        let result = start_if_unchanged(&file, &expected, || {
            started.set(false);
            Ok(())
        });
        assert_eq!(result, Err("The downloaded file changed.".to_string()));
        assert!(started.get(), "a changed file is not started");

        std::fs::remove_file(&file).unwrap();
        assert!(
            start_if_unchanged(&file, &expected, || Ok(())).is_err(),
            "a missing file"
        );
    }

    #[test]
    fn old_downloads_are_removed_and_nothing_else() {
        let base = temp_path("updates");
        let old = base.join("Folio-update-1-2-0");
        let other = base.join("keep");
        std::fs::create_dir_all(&base).unwrap();
        create_private_folder(&old).unwrap();
        std::fs::write(old.join("Folio-setup-9.0.0.exe"), b"abc").unwrap();
        std::fs::create_dir(&other).unwrap();

        remove_old_downloads(&base);
        assert!(!old.exists());
        assert!(other.exists());
        remove_old_downloads(&base.join("missing"));
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// A folder link in the path could be pointed elsewhere between the check and the start,
    /// so a file reached through one is refused.
    #[test]
    fn a_file_reached_through_a_folder_link_is_not_started() {
        let real = temp_path("real");
        let link = temp_path("link");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("setup.exe"), b"abc").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .output()
            .unwrap();
        assert!(made.status.success(), "mklink /J failed");
        let expected = net::sha256(b"abc").unwrap();

        let result = start_if_unchanged(&link.join("setup.exe"), &expected, || Ok(()));
        assert_eq!(
            result,
            Err("The downloaded file is not where Folio saved it.".to_string())
        );
        start_if_unchanged(&real.join("setup.exe"), &expected, || Ok(())).unwrap();

        std::fs::remove_dir(&link).unwrap();
        std::fs::remove_dir_all(&real).unwrap();
    }
}
