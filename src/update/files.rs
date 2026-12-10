//! The update's files on disk: a download folder only this Windows account can use, and the
//! start of the setup after one more check of the file.

use super::{MAX_SETUP, net};
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{CreateDirectoryW, FILE_SHARE_READ};

/// Who may use the download folder: its owner and the system, with full control, and the
/// administrators, who may only read and run it (`0x1200a9`), because the setup of an
/// all-users install runs as an administrator, who may be another account. Nobody else.
/// `P` stops it inheriting the permissions of the temporary folder, which other accounts may
/// be able to change; `OICI` gives the same permissions to the files inside.
const PRIVATE_FOLDER: &str = "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)(A;OICI;0x1200a9;;;BA)";

/// Makes a new folder that only its owner and the system can use. It fails when the folder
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
    let result = start();
    drop(file);
    result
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
        // Protected (`P`: not inherited from the temporary folder), and only these two.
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
}
