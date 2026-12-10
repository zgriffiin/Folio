//! The built folio.exe carries its icon and its name, so the taskbar shows "Folio" with the
//! Folio icon instead of a generic program. It also survives other programs resizing its window.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::UI::Shell::ExtractIconExW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
};
use windows_sys::core::BOOL;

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

/// A started folio.exe, ended when the test ends, pass or fail.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What `match_window` looks for: a visible window of process `pid` titled "...Folio".
struct Search {
    pid: u32,
    found: HWND,
}

unsafe extern "system" fn match_window(window: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `Search` that `find_window` passes, alive for the whole enumeration.
    let search = unsafe { &mut *(data as *mut Search) };
    let mut pid = 0;
    let mut title = [0u16; 128];
    // SAFETY: `window` comes from EnumWindows, and the buffer holds `title.len()` characters.
    let length = unsafe {
        GetWindowThreadProcessId(window, &mut pid);
        if pid != search.pid || IsWindowVisible(window) == 0 {
            return 1;
        }
        GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32)
    };
    if String::from_utf16_lossy(&title[..length.max(0) as usize]).ends_with("Folio") {
        search.found = window;
        return 0;
    }
    1
}

/// Folio's main window, once it is on screen, or `None` if Folio ends or shows no window.
fn find_window(folio: &mut Running) -> Option<HWND> {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if folio.0.try_wait().unwrap().is_some() {
            return None;
        }
        let mut search = Search {
            pid: folio.0.id(),
            found: std::ptr::null_mut(),
        };
        // SAFETY: `match_window` only uses `search` while EnumWindows runs.
        unsafe { EnumWindows(Some(match_window), &mut search as *mut Search as LPARAM) };
        if !search.found.is_null() {
            return Some(search.found);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// Issue #27: the Intel OpenGL driver crashed Folio when another program made its window taller
/// than the GPU can draw (16,384 pixels on that GPU). Window managers and automation tools resize
/// windows this way.
#[test]
fn folio_survives_a_window_taller_than_the_gpu_can_draw() {
    let settings = std::env::temp_dir().join(format!("folio-exe-{}", std::process::id()));
    std::fs::create_dir_all(&settings).unwrap();
    let exe = env!("CARGO_BIN_EXE_folio");
    let mut folio = Running(Command::new(exe).env("APPDATA", &settings).spawn().unwrap());
    let Some(window) = find_window(&mut folio) else {
        // GitHub's Windows runners have no GPU and no OpenGL 2 driver, so Folio cannot open there.
        eprintln!("SKIPPED: folio.exe opened no window, so this computer cannot run Folio's OpenGL drawing");
        return;
    };
    // SAFETY: `window` is a window of the Folio process this test started and still runs.
    unsafe {
        SetWindowPos(
            window,
            std::ptr::null_mut(),
            60,
            40,
            1300,
            60_000,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    std::thread::sleep(Duration::from_secs(2));
    let status = folio.0.try_wait().unwrap();
    drop(folio);
    let _ = std::fs::remove_dir_all(&settings);
    assert!(
        status.is_none(),
        "Folio closed ({status:?}) after another program made its window 60,000 pixels tall"
    );
}
