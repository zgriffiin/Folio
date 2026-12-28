//! Tests of the built folio.exe: it carries its icon and its name, so the taskbar shows
//! "Folio" with the Folio icon, files opened from Windows Explorer go to an open window, and
//! Folio survives other programs resizing its window.
//!
//! The process tests start real Folio windows with the helpers of `common::process`: each test
//! has its own group of Folios and its own settings folder, so no Folio the user has open ever
//! receives a test file. They send no input to any window.

mod common;

use common::make_pdfs;
use common::process::{
    Folio, Group, WINDOW_LIMIT, a_window_shows, ends_without_a_window, is_opengl_failure, wait_until,
};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::UI::Shell::ExtractIconExW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, SWP_NOACTIVATE, SWP_NOSENDCHANGING, SWP_NOZORDER, SetWindowPos,
};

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

/// Issue #53: Windows does not come with the Microsoft Visual C++ runtime, so folio.exe and
/// pdfium.dll must not need its files. A program names the files it needs in plain text.
#[test]
fn folio_starts_without_the_visual_cpp_runtime() {
    let pdfium = Path::new(env!("CARGO_MANIFEST_DIR")).join("deps/pdfium/bin/pdfium.dll");
    for file in [Path::new(env!("CARGO_BIN_EXE_folio")), &pdfium] {
        let program = std::fs::read(file).unwrap().to_ascii_lowercase();
        for needed in ["vcruntime", "msvcp", "ucrtbase"] {
            let found = program.windows(needed.len()).any(|w| w == needed.as_bytes());
            assert!(!found, "{} needs {needed}", file.display());
        }
    }
}

#[test]
fn only_the_error_exit_for_a_failed_opengl_window_is_told_from_a_crash() {
    let file = r"C:\Users\x\.cargo\registry\src\index\eframe-0.37.0\src\native\glow_integration.rs";
    let panic_at = |file: &str, line: u32, message: &str| {
        format!("thread 'main' (7) panicked at {file}:{line}:14:\n{message}\nnote: run with RUST_BACKTRACE=1\n")
    };
    let no_config = "failed to find a matching configuration for creating glutin config";
    let unwrap = "called `Result::unwrap()` on an `Err` value: Error { raw_code: None }";
    let none = "called `Option::unwrap()` on a `None` value";
    let cases = [
        (
            Some(1),
            "Error: NoGlutinConfigs(ConfigTemplate { .. }, \"no\")".to_string(),
            true,
        ),
        (Some(1), "Error: Glutin(Error { .. })\n".to_string(), true),
        (Some(1), "\nError: Glutin(Error { .. })".to_string(), true),
        (Some(1), "Error: OpenGL(\"shader\")".to_string(), true),
        // eframe can also stop with a panic (exit code 101) when OpenGL fails.
        (Some(101), panic_at(file, 1247, no_config), true),
        (Some(101), panic_at(file, 1156, unwrap), true),
        (Some(101), panic_at(file, 1158, unwrap), true),
        (Some(101), panic_at(file, 1162, unwrap), true),
        (Some(101), panic_at(file, 1156, none), false),
        (Some(101), panic_at(file, 1163, unwrap), false),
        (Some(101), panic_at(file, 1247, unwrap), false),
        (Some(101), panic_at(file, 1380, "viewport doesn't exist"), false),
        (Some(101), panic_at(r"src\app.rs", 1247, no_config), false),
        (Some(101), panic_at("src/doc.rs", 10, "index out of bounds"), false),
        (
            Some(101),
            "called `Result::unwrap()` on an `Err` value".to_string(),
            false,
        ),
        (Some(101), String::new(), false),
        (Some(1), panic_at(file, 1247, no_config), false),
        (
            Some(1),
            "Error: AppCreation(\"pdfium.dll was not found next to Folio.\")".to_string(),
            false,
        ),
        (Some(1), "Error: AppCreation(\"a Glutin( thing\")".to_string(), false),
        (Some(1), "Error: Winit(OsError)".to_string(), false),
        (Some(1), "Error: WinitEventLoop(NotSupported)".to_string(), false),
        (Some(1), String::new(), false),
        (
            Some(0xC000_0005_u32 as i32),
            "Error: NoGlutinConfigs(".to_string(),
            false,
        ),
        (Some(0xC000_0005_u32 as i32), "Error: Glutin(Error)".to_string(), false),
        (Some(0xC000_0409_u32 as i32), String::new(), false),
        (Some(0), "Error: Glutin(Error)".to_string(), false),
        (Some(0), String::new(), false),
        (None, "Error: Glutin(Error)".to_string(), false),
        (None, String::new(), false),
    ];
    for (code, stderr, expected) in cases {
        assert_eq!(is_opengl_failure(code, &stderr), expected, "{code:?} {stderr:?}");
    }
}

/// The names of the DLLs loaded in process `pid`, in lower case.
fn loaded_modules(pid: u32) -> Vec<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE,
    };
    let mut names = Vec::new();
    // SAFETY: the snapshot is checked before use and closed at the end; `entry` has its size set
    // as the calls ask, and each name is read up to its NUL within the array.
    unsafe {
        // Windows asks to try again when the list changes while it is read.
        let snapshot = (0..50)
            .map(|_| {
                let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid);
                if snapshot == INVALID_HANDLE_VALUE {
                    std::thread::sleep(Duration::from_millis(20));
                }
                snapshot
            })
            .find(|&snapshot| snapshot != INVALID_HANDLE_VALUE)
            .unwrap_or(INVALID_HANDLE_VALUE);
        assert!(snapshot != INVALID_HANDLE_VALUE, "the modules of Folio can be listed");
        let mut entry: MODULEENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<MODULEENTRY32W>() as u32;
        let mut more = Module32FirstW(snapshot, &mut entry) != 0;
        while more {
            let length = entry
                .szModule
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szModule.len());
            names.push(String::from_utf16_lossy(&entry.szModule[..length]).to_lowercase());
            more = Module32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    names
}

/// Issue #33: with the update check off (as it is by default), Folio never loads the network
/// library.
#[test]
fn a_folio_without_the_update_check_does_not_load_the_network_library() {
    let group = Group::new("no-network");
    let mut folio = Folio::start(&group, &[]);
    if !a_window_shows(std::slice::from_mut(&mut folio)) {
        return;
    }
    let modules = loaded_modules(folio.pid());
    assert!(modules.iter().any(|m| m == "kernel32.dll"), "{modules:?}");
    assert!(!modules.iter().any(|m| m == "winhttp.dll"), "{modules:?}");
}

#[test]
fn a_folio_started_with_a_file_hands_it_to_the_open_window() {
    let files = make_pdfs("exe-hand-over", &[("x.pdf", &[100.0])]);
    let group = Group::new("hand-over");
    let mut open = Folio::start(&group, &[]);
    if !a_window_shows(std::slice::from_mut(&mut open)) {
        return;
    }

    let mut sender = Folio::start(&group, &files);
    ends_without_a_window(&mut sender);
    wait_until("x.pdf in the open window", Duration::from_secs(15), || {
        open.windows() == ["x.pdf – Folio"]
    });
}

#[test]
fn folios_started_together_with_files_open_one_window() {
    let files = make_pdfs(
        "exe-together",
        &[("p.pdf", &[100.0]), ("q.pdf", &[110.0]), ("r.pdf", &[120.0])],
    );
    let group = Group::new("together");
    // As Explorer does for three selected files: one process per file, at the same moment.
    let mut folios: Vec<Folio> = files
        .iter()
        .map(|file| Folio::start(&group, std::slice::from_ref(file)))
        .collect();
    if !a_window_shows(&mut folios) {
        return;
    }

    let mut ended = Vec::new();
    wait_until("two of the three to end", WINDOW_LIMIT, || {
        ended = folios.iter_mut().map(Folio::has_ended).collect();
        ended.iter().filter(|&&e| e).count() == 2
    });
    let window = &folios[ended.iter().position(|&e| !e).unwrap()];
    wait_until("the one window", WINDOW_LIMIT, || window.windows().len() == 1);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(window.windows().len(), 1, "still one window");
    for (folio, _) in folios.iter_mut().zip(ended).filter(|&(_, e)| e) {
        let status = folio.child.wait().unwrap();
        assert!(
            status.success(),
            "a Folio that handed over its file ended with {status}"
        );
    }
    // The one window opened all three files, not only the last one.
    wait_until("all three files to open", Duration::from_secs(15), || {
        let opened = group.recent_files();
        ["p.pdf", "q.pdf", "r.pdf"]
            .iter()
            .all(|name| opened.iter().any(|o| o == name))
    });
}

#[test]
fn a_folio_started_without_files_opens_a_window_of_its_own() {
    let group = Group::new("own-window");
    let mut first = Folio::start(&group, &[]);
    if !a_window_shows(std::slice::from_mut(&mut first)) {
        return;
    }
    let mut second = Folio::start(&group, &[]);
    wait_until("the second window", WINDOW_LIMIT, || !second.windows().is_empty());
    assert!(!second.has_ended());
    assert_eq!(first.windows(), ["Folio"], "the first window is still open, and empty");
}

/// A copy kept for undo that a power cut left in the temporary folder, holding what the user
/// typed, is deleted when Folio starts next. Other files there stay.
#[test]
fn a_start_deletes_undo_copies_a_power_cut_left_behind() {
    let group = Group::new("sweep");
    let left = group.temp().join("folio-undo-4242-2-0.tmp");
    let other = group.temp().join("notes.tmp");
    std::fs::write(&left, b"%PDF-1.7 typed text").unwrap();
    std::fs::write(&other, b"not Folio's").unwrap();
    let mut folio = Folio::start(&group, &[]);
    if !a_window_shows(std::slice::from_mut(&mut folio)) {
        return;
    }
    wait_until("the left-behind copy to go", WINDOW_LIMIT, || !left.exists());
    assert!(other.exists(), "another program's file stays");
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
/// windows this way. The test ends early, like the other process tests, only when this PC cannot
/// create Folio's OpenGL window (`is_opengl_failure`); a crash, another error or no window fails it.
#[test]
fn folio_survives_a_window_taller_than_the_gpu_can_draw() {
    let group = Group::new("tall-window");
    let mut folios = [Folio::start(&group, &[])];
    if !a_window_shows(&mut folios) {
        return;
    }
    let [folio] = &mut folios;
    wait_until("the main window", WINDOW_LIMIT, || folio.main_window().is_some());
    let window = folio.main_window().expect("the main window is shown");
    // A program can also skip the "size is changing" message Windows sends first.
    for (how, extra) in [("", 0), (" without the changing message", SWP_NOSENDCHANGING)] {
        // SAFETY: `window` is a window of the Folio process this test started and still runs.
        unsafe {
            SetWindowPos(
                window,
                std::ptr::null_mut(),
                60,
                40,
                1300,
                60_000,
                SWP_NOZORDER | SWP_NOACTIVATE | extra,
            )
        };
        std::thread::sleep(Duration::from_secs(2));
        let status = folio.child.try_wait().unwrap();
        assert!(
            status.is_none(),
            "Folio closed ({status:?}) after another program made its window 60,000 pixels tall{how}"
        );
        // The clamp is the GPU's largest picture (16,384 here, at most 32,768 on current GPUs), so
        // the window is well below the 60,000 that was asked for, whatever the display scale.
        let height = client_height(window);
        assert!(
            height <= 40_000,
            "Folio's window is {height} pixels tall; the 60,000 asked for{how} was not limited"
        );
    }
}
