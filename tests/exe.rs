//! The built folio.exe carries its icon and its name, so the taskbar shows "Folio" with the
//! Folio icon instead of a generic program. It also survives other programs resizing its window.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::UI::Shell::ExtractIconExW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClientRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, SWP_NOACTIVATE,
    SWP_NOZORDER, SetWindowPos,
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

/// A folder for Folio's settings (`APPDATA`) and error output, deleted when it goes out of scope.
/// Declare it before the `Running` that uses it, so Folio has ended before the folder is deleted.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let folder = std::env::temp_dir().join(format!("folio-exe-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        Scratch(folder)
    }

    /// What Folio wrote to its error output.
    fn errors(&self) -> String {
        std::fs::read_to_string(self.0.join("errors.txt")).unwrap_or_default()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A started folio.exe, ended (by its own process handle) when the test ends, pass or fail.
struct Running(Child);

impl Running {
    /// Starts folio.exe with its settings in `scratch`, never in the user's own settings folder.
    fn start(scratch: &Scratch) -> Self {
        let errors = std::fs::File::create(scratch.0.join("errors.txt")).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_folio"))
            .env("APPDATA", &scratch.0)
            .stderr(Stdio::from(errors))
            .spawn()
            .unwrap();
        Running(child)
    }
}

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

/// What happened while the test waited for Folio's window.
enum Shown {
    Window(HWND),
    Ended(ExitStatus),
    NoWindow,
}

/// Waits up to 20 seconds for Folio's main window to be on screen.
fn find_window(folio: &mut Running) -> Shown {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(status) = folio.0.try_wait().unwrap() {
            return Shown::Ended(status);
        }
        let mut search = Search {
            pid: folio.0.id(),
            found: std::ptr::null_mut(),
        };
        // SAFETY: `match_window` only uses `search` while EnumWindows runs.
        unsafe { EnumWindows(Some(match_window), &mut search as *mut Search as LPARAM) };
        if !search.found.is_null() {
            return Shown::Window(search.found);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Shown::NoWindow
}

/// The window of the Folio that this test started, once Folio has shown it. Returns `None` (the
/// test then has nothing to check) only when Folio ended with the normal error exit, code 1,
/// that `main` gives when eframe cannot create an OpenGL context. GitHub's Windows runners have
/// no GPU and no OpenGL 2 driver, so Folio cannot open there. A crash (an exit code of
/// 0xC0000000 or more), a panic, an app error or a Folio that shows no window fails the test.
fn window_or_skip(folio: &mut Running, scratch: &Scratch) -> Option<HWND> {
    match find_window(folio) {
        Shown::Window(window) => Some(window),
        Shown::Ended(status) if status.code() == Some(1) && !scratch.errors().contains("AppCreation") => {
            eprintln!(
                "SKIPPED: this computer cannot run Folio's OpenGL drawing: {}",
                scratch.errors()
            );
            None
        }
        Shown::Ended(status) => panic!(
            "Folio ended with exit code {:#X?} before it showed a window: {}",
            status.code().map(|code| code as u32),
            scratch.errors()
        ),
        Shown::NoWindow => panic!("Folio ran for 20 seconds and showed no window: {}", scratch.errors()),
    }
}

/// The height of the inside of `window`, in pixels as this (not DPI aware) process sees them.
fn client_height(window: HWND) -> i32 {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `rect` outlives the call. If `window` is gone the call fails and leaves `rect` empty.
    unsafe { GetClientRect(window, &mut rect) };
    rect.bottom - rect.top
}

/// Issue #27: the Intel OpenGL driver crashed Folio when another program made its window taller
/// than the GPU can draw (16,384 pixels on that GPU). Window managers and automation tools resize
/// windows this way.
#[test]
fn folio_survives_a_window_taller_than_the_gpu_can_draw() {
    let scratch = Scratch::new();
    let mut folio = Running::start(&scratch);
    let Some(window) = window_or_skip(&mut folio, &scratch) else {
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
    assert!(
        status.is_none(),
        "Folio closed ({status:?}) after another program made its window 60,000 pixels tall"
    );
    // The clamp is the GPU's largest picture (16,384 here, at most 32,768 on current GPUs), so the
    // window is well below the 60,000 that was asked for, whatever the display scale.
    let height = client_height(window);
    assert!(
        height <= 40_000,
        "Folio's window is {height} pixels tall; the 60,000 asked for was not limited"
    );
}
