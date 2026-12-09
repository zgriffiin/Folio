//! The built folio.exe carries its icon and its name, so the taskbar shows "Folio" with the
//! Folio icon instead of a generic program.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::UI::Shell::ExtractIconExW;

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

/// A string from the exe's version information (English, Unicode), if it has one.
fn version_string(exe: &Path, name: &str) -> Option<String> {
    let file = wide(exe);
    // SAFETY: `file` is a NUL-terminated path that outlives every call. `data` is as long as
    // Windows asked for, and `value` and `length` are filled in by the query before they are read.
    unsafe {
        let size = GetFileVersionInfoSizeW(file.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(file.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let key = wide(format!("\\StringFileInfo\\040904b0\\{name}"));
        let mut value: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut length = 0u32;
        if VerQueryValueW(data.as_ptr().cast(), key.as_ptr(), &mut value, &mut length) == 0 || length == 0 {
            return None;
        }
        let text = std::slice::from_raw_parts(value.cast::<u16>(), length as usize);
        Some(String::from_utf16_lossy(text).trim_end_matches('\0').to_string())
    }
}

#[test]
fn folio_exe_has_the_folio_name_and_icon() {
    let exe = Path::new(env!("CARGO_BIN_EXE_folio"));
    assert_eq!(version_string(exe, "FileDescription").as_deref(), Some("Folio"));
    assert_eq!(version_string(exe, "ProductName").as_deref(), Some("Folio"));
    let file = wide(exe);
    // SAFETY: index -1 with no output arrays only counts the icons in the file.
    let icons = unsafe { ExtractIconExW(file.as_ptr(), -1, std::ptr::null_mut(), std::ptr::null_mut(), 0) };
    assert!(icons >= 1, "folio.exe has no icon");
}
