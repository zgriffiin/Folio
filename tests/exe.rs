//! Tests of the built folio.exe: it carries its icon and its name, so the taskbar shows
//! "Folio" with the Folio icon, files opened from Windows Explorer go to an open window, and
//! Folio survives other programs resizing its window.
//!
//! The process tests start real Folio windows. Each test uses its own group of Folios
//! (`FOLIO_INSTANCE_GROUP`), so no Folio the user has open ever receives a test file, and each
//! ends only the processes it started. They send no input to any window.
//!
//! A PC without a graphics card, such as a CI runner, may not be able to create Folio's OpenGL
//! window. A process test then ends early and prints "SKIPPED"; see `a_window_shows`.

mod common;

use common::make_pdfs;
use folio::instance::GROUP_VARIABLE;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::UI::Shell::ExtractIconExW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClientRect, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, WS_EX_TOOLWINDOW,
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

/// The group of Folios of one test, and the settings folder they share. Folio adds every file it
/// opens to the recent files in `%APPDATA%\Folio\settings.txt`, and test files must never push
/// out the user's own, so the Folios of a test get a folder of their own, which is deleted when
/// the test ends, also when it fails. Declare it before the Folios, so they end first.
struct Group {
    name: String,
    settings: PathBuf,
}

impl Group {
    /// A group for one test, unique among test runs on this PC.
    fn new(test: &str) -> Self {
        let name = format!("t{}-{test}", std::process::id());
        // A name that is not valid is ignored, and then the Folios would use the user's own group.
        assert!(
            folio::instance::valid_group(&name),
            "{name:?} is not a valid {GROUP_VARIABLE}"
        );
        let settings = std::env::temp_dir().join(format!("folio-exe-settings-{name}"));
        std::fs::create_dir_all(&settings).expect("a settings folder for the test");
        Self { name, settings }
    }

    /// The file names in the recent files of this group, which Folios add when a file opens.
    fn recent_files(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.settings.join("Folio").join("settings.txt")).unwrap_or_default();
        text.lines()
            .filter_map(|line| line.strip_prefix("recent="))
            .filter_map(|path| Path::new(path).file_name()?.to_str().map(str::to_string))
            .collect()
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.settings);
    }
}

/// A Folio this test started. It is ended, by its process handle, when the test ends.
struct Folio {
    child: Child,
    /// What it printed on stderr: Rust prints the error of a `main` that fails there.
    stderr: PathBuf,
}

impl Folio {
    fn start(group: &Group, files: &[PathBuf]) -> Self {
        static STARTED: AtomicUsize = AtomicUsize::new(0);
        let stderr = group
            .settings
            .join(format!("stderr-{}.txt", STARTED.fetch_add(1, Ordering::Relaxed)));
        let child = Command::new(env!("CARGO_BIN_EXE_folio"))
            .args(files)
            .env(GROUP_VARIABLE, &group.name)
            .env("APPDATA", &group.settings)
            .stderr(std::fs::File::create(&stderr).expect("a file for the error output"))
            .spawn()
            .expect("folio.exe starts");
        Self { child, stderr }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn has_ended(&mut self) -> bool {
        self.child.try_wait().expect("the process can be asked").is_some()
    }

    /// The titles of this process's visible top-level windows.
    fn windows(&self) -> Vec<String> {
        visible_windows()
            .into_iter()
            .filter(|&(_, pid)| pid == self.pid())
            .map(|(window, _)| title(window))
            .collect()
    }
}

impl Drop for Folio {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// True when a Folio that ended with `code` and printed `stderr` could not create the OpenGL
/// window it needs, as on a PC without a graphics card (a CI runner). Then eframe's error
/// ends `main`, which makes Rust print `Error: {error:?}` and exit with code 1. eframe 0.37 can
/// also panic (exit code 101) at the places `is_opengl_panic` names. A crash ends with a code of
/// 0xC0000000 or more, and other errors and panics are no OpenGL failure.
fn is_opengl_failure(code: Option<i32>, stderr: &str) -> bool {
    let variants = ["NoGlutinConfigs(", "Glutin(", "OpenGL("];
    match code {
        Some(1) => variants
            .iter()
            .any(|v| stderr.strip_prefix("Error: ").is_some_and(|e| e.starts_with(v))),
        Some(101) => stderr
            .lines()
            .zip(stderr.lines().skip(1))
            .any(|(place, message)| is_opengl_panic(place, message)),
        _ => false,
    }
}

/// True for the panics of eframe's `glow_integration.rs` that a missing or broken OpenGL causes:
/// no matching configuration (`expect`, line 1247), and the `unwrap`s that make the OpenGL
/// context current (lines 1156 to 1162). `place` is the line "... panicked at file:line:column:",
/// and `message` the line after it. Other panics in that file, such as a missing viewport, are bugs.
fn is_opengl_panic(place: &str, message: &str) -> bool {
    let Some((_, place)) = place.split_once(" panicked at ") else {
        return false;
    };
    let mut parts = place.trim_end_matches(':').rsplitn(3, ':');
    let (_column, line, file) = (parts.next(), parts.next(), parts.next());
    let (Some(line), Some(file)) = (line.and_then(|l| l.parse::<u32>().ok()), file) else {
        return false;
    };
    file.ends_with("glow_integration.rs")
        && (message == "failed to find a matching configuration for creating glutin config"
            || ((1156..=1162).contains(&line) && message.starts_with("called `Result::unwrap()` on an `Err` value")))
}

#[test]
fn only_the_error_exit_for_a_failed_opengl_window_is_told_from_a_crash() {
    let file = r"C:\Users\x\.cargo\registry\src\index\eframe-0.37.0\src\native\glow_integration.rs";
    let panic_at = |file: &str, line: u32, message: &str| {
        format!("thread 'main' (7) panicked at {file}:{line}:14:\n{message}\nnote: run with RUST_BACKTRACE=1\n")
    };
    let no_config = "failed to find a matching configuration for creating glutin config";
    let unwrap = "called `Result::unwrap()` on an `Err` value: Error { raw_code: None }";
    let cases = [
        (
            Some(1),
            "Error: NoGlutinConfigs(ConfigTemplate { .. }, \"no\")".to_string(),
            true,
        ),
        (Some(1), "Error: Glutin(Error { .. })\n".to_string(), true),
        (Some(1), "Error: OpenGL(\"shader\")".to_string(), true),
        // eframe can also stop with a panic (exit code 101) when OpenGL fails.
        (Some(101), panic_at(file, 1247, no_config), true),
        (Some(101), panic_at(file, 1156, unwrap), true),
        (Some(101), panic_at(file, 1158, unwrap), true),
        (Some(101), panic_at(file, 1162, unwrap), true),
        (Some(101), panic_at(file, 1163, unwrap), false),
        (Some(101), panic_at(file, 1247, unwrap), false),
        (Some(101), panic_at(file, 1380, "viewport doesn't exist"), false),
        (Some(101), panic_at(r"src\app.rs", 1247, no_config), false),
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
        (Some(1), "Error: Winit(OsError)".to_string(), false),
        (Some(1), String::new(), false),
        (
            Some(0xC000_0005_u32 as i32),
            "Error: NoGlutinConfigs(".to_string(),
            false,
        ),
        (Some(0xC000_0409_u32 as i32), String::new(), false),
        (Some(0), String::new(), false),
        (None, String::new(), false),
    ];
    for (code, stderr, expected) in cases {
        assert_eq!(is_opengl_failure(code, &stderr), expected, "{code:?} {stderr:?}");
    }
}

/// Waits until one of `folios` shows a window; true then. False, after saying so on the real
/// error output (a passing test's own output is not shown), when the first Folio to end did
/// so with the exit of a failed OpenGL window (`is_opengl_failure`): the test cannot run on this PC. Any
/// other end without a window, such as a crash, and a wait that is too long, fail the test.
/// A Folio that ended after it handed its files over is no failure.
fn a_window_shows(folios: &mut [Folio]) -> bool {
    let deadline = Instant::now() + WINDOW_LIMIT;
    loop {
        for folio in folios.iter_mut() {
            if !folio.windows().is_empty() {
                return true;
            }
            let Some(status) = folio.child.try_wait().expect("the process can be asked") else {
                continue;
            };
            if status.success() {
                continue;
            }
            let stderr = std::fs::read_to_string(&folio.stderr).unwrap_or_default();
            if !is_opengl_failure(status.code(), &stderr) {
                panic!("Folio ended with {status} before it showed a window: {stderr}");
            }
            let _ = writeln!(
                std::io::stderr(),
                "SKIPPED: this PC cannot create the OpenGL window Folio needs ({status}, {})",
                stderr.trim_end()
            );
            return false;
        }
        assert!(Instant::now() < deadline, "timed out waiting for a window");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn visible_windows() -> Vec<(HWND, u32)> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> i32 {
        // SAFETY: `list` is the vector passed to EnumWindows below, alive during the call.
        unsafe {
            // Tool windows, such as the hidden helper window of the window library, are
            // not windows the user works in.
            let tool = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0;
            if IsWindowVisible(window) != 0 && !tool {
                let mut pid = 0;
                GetWindowThreadProcessId(window, &raw mut pid);
                (*(list as *mut Vec<(HWND, u32)>)).push((window, pid));
            }
        }
        1
    }
    let mut list: Vec<(HWND, u32)> = Vec::new();
    // SAFETY: `add` only uses the pointer to `list` while EnumWindows runs.
    unsafe { EnumWindows(Some(add), &raw mut list as LPARAM) };
    list
}

fn title(window: HWND) -> String {
    let mut text = [0u16; 512];
    // SAFETY: the buffer is writable for the length given.
    let len = unsafe { GetWindowTextW(window, text.as_mut_ptr(), 512) };
    String::from_utf16_lossy(&text[..usize::try_from(len).unwrap_or(0)])
}

/// Checks `done` every 20 ms until it is true; fails after `limit`.
fn wait_until(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Long enough for a debug build to open its window on a slow CI machine.
const WINDOW_LIMIT: Duration = Duration::from_secs(30);

/// Waits until `sender` ends, checking that it never shows a window. It must end well before
/// a window would show for the user.
fn ends_without_a_window(sender: &mut Folio) {
    wait_until("the second Folio to end", Duration::from_secs(15), || {
        assert!(sender.windows().is_empty(), "the second Folio showed a window");
        sender.has_ended()
    });
    let status = sender.child.wait().unwrap();
    assert!(status.success(), "ended with {status}");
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

#[test]
fn only_opengl_failures_are_told_apart_from_other_endings() {
    let panic_at = |line: u32, message: &str| {
        format!("thread 'main' panicked at C:\\eframe-0.37.0\\src\\native\\glow_integration.rs:{line}:30:\n{message}")
    };
    let cases = [
        (
            Some(1),
            "Error: NoGlutinConfigs(ConfigTemplate { .. }, ..)".to_string(),
            true,
        ),
        (Some(1), "\nError: Glutin(Error { .. })".to_string(), true),
        (Some(1), "Error: OpenGL(PainterError)".to_string(), true),
        (Some(1), "Error: Winit(OsError)".to_string(), false),
        (Some(1), "Error: WinitEventLoop(NotSupported)".to_string(), false),
        (Some(1), "Error: AppCreation(\"a Glutin( thing\")".to_string(), false),
        (Some(1), String::new(), false),
        (Some(0), "Error: Glutin(Error)".to_string(), false),
        (
            Some(101),
            panic_at(
                1247,
                "failed to find a matching configuration for creating glutin config",
            ),
            true,
        ),
        (
            Some(101),
            panic_at(1156, "called `Result::unwrap()` on an `Err` value: ..."),
            true,
        ),
        (
            Some(101),
            panic_at(1162, "called `Result::unwrap()` on an `Err` value: ..."),
            true,
        ),
        (Some(101), panic_at(1380, "viewport doesn't exist"), false),
        (
            Some(101),
            "thread 'main' panicked at src/doc.rs:10:5:\nindex out of bounds".to_string(),
            false,
        ),
        (Some(101), String::new(), false),
        (Some(0xC000_0005_u32 as i32), "Error: Glutin(Error)".to_string(), false),
        (Some(-1073741819), "Error: NoGlutinConfigs(".to_string(), false),
        (None, "Error: Glutin(Error)".to_string(), false),
    ];
    for (code, errors, expected) in cases {
        assert_eq!(is_opengl_failure(code, &errors), expected, "{code:?}: {errors}");
    }
}

/// The window of the Folio that this test started, once Folio has shown it. Returns `None` (the
/// test then has nothing to check) only when Folio ended with an OpenGL failure (see
/// `is_opengl_failure`). A crash (an exit code of 0xC0000000 or more), another panic or error, or
/// a Folio that shows no window fails the test.
fn window_or_skip(folio: &mut Running, scratch: &Scratch) -> Option<HWND> {
    match find_window(folio) {
        Shown::Window(window) => Some(window),
        Shown::Ended(status) if is_opengl_failure(status.code(), &scratch.errors()) => {
            eprintln!(
                "SKIPPED: this computer cannot run Folio's OpenGL drawing: {}",
                scratch.errors()
            );
            None
        }
        Shown::Ended(status) => panic!(
            "Folio ended with exit code {:X?} before it showed a window: {}",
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
