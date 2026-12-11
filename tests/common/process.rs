//! Helpers for the tests that start the built folio.exe (`tests/exe.rs`).
//!
//! Each test uses its own group of Folios (`FOLIO_INSTANCE_GROUP`) and its own settings folder
//! (`APPDATA`), so no Folio and no settings of the user are touched, and each test ends only the
//! processes it started. They send no input to any window.
//!
//! A PC without a graphics card, such as a CI runner, may not be able to create Folio's OpenGL
//! window. A process test then ends early and prints "SKIPPED"; see `a_window_shows`.

use folio::instance::GROUP_VARIABLE;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    WS_EX_TOOLWINDOW,
};

/// The group of Folios of one test, and the settings folder they share. Folio adds every file it
/// opens to the recent files in `%APPDATA%\Folio\settings.txt`, and test files must never push
/// out the user's own, so the Folios of a test get a folder of their own, which is deleted when
/// the test ends, also when it fails. Declare it before the Folios, so they end first.
pub struct Group {
    name: String,
    settings: PathBuf,
}

impl Group {
    /// A group for one test, unique among test runs on this PC.
    pub fn new(test: &str) -> Self {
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

    /// The temporary folder of this group's Folios, which is also their settings folder.
    pub fn temp(&self) -> &Path {
        &self.settings
    }

    /// The file names in the recent files of this group, which Folios add when a file opens.
    pub fn recent_files(&self) -> Vec<String> {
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
pub struct Folio {
    pub child: Child,
    /// What it printed on stderr: Rust prints the error of a `main` that fails there.
    stderr: PathBuf,
}

impl Folio {
    pub fn start(group: &Group, files: &[PathBuf]) -> Self {
        static STARTED: AtomicUsize = AtomicUsize::new(0);
        let stderr = group
            .settings
            .join(format!("stderr-{}.txt", STARTED.fetch_add(1, Ordering::Relaxed)));
        let child = Command::new(env!("CARGO_BIN_EXE_folio"))
            .args(files)
            .env(GROUP_VARIABLE, &group.name)
            .env("APPDATA", &group.settings)
            .env("TEMP", &group.settings)
            .env("TMP", &group.settings)
            .stderr(std::fs::File::create(&stderr).expect("a file for the error output"))
            .spawn()
            .expect("folio.exe starts");
        Self { child, stderr }
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn has_ended(&mut self) -> bool {
        self.child.try_wait().expect("the process can be asked").is_some()
    }

    /// The titles of this process's visible top-level windows.
    pub fn windows(&self) -> Vec<String> {
        visible_windows()
            .into_iter()
            .filter(|&(_, pid)| pid == self.pid())
            .map(|(window, _)| title(window))
            .collect()
    }

    /// The main window of this process, the visible one with a title that ends with "Folio".
    pub fn main_window(&self) -> Option<HWND> {
        visible_windows()
            .into_iter()
            .find(|&(window, pid)| pid == self.pid() && title(window).ends_with("Folio"))
            .map(|(window, _)| window)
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
pub fn is_opengl_failure(code: Option<i32>, stderr: &str) -> bool {
    let variants = ["NoGlutinConfigs(", "Glutin(", "OpenGL("];
    match code {
        Some(1) => variants.iter().any(|v| {
            stderr
                .trim_start()
                .strip_prefix("Error: ")
                .is_some_and(|e| e.starts_with(v))
        }),
        Some(101) => stderr
            .lines()
            .zip(stderr.lines().skip(1))
            .any(|(place, message)| is_opengl_panic(place, message)),
        _ => false,
    }
}

/// True for the panics of eframe's `glow_integration.rs` that a missing or broken OpenGL causes:
/// no matching configuration (`expect`, line 1247), and the `Result::unwrap`s that make the
/// OpenGL context current (lines 1156 to 1162). `place` is the line "... panicked at
/// file:line:column:", and `message` the line after it. Other panics in that file, such as a
/// missing viewport or an `Option::unwrap`, are bugs.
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

/// Waits until one of `folios` shows a window; true then. False, after saying so on the real
/// error output (a passing test's own output is not shown), when the first Folio to end did
/// so with the exit of a failed OpenGL window (`is_opengl_failure`): the test cannot run on this PC. Any
/// other end without a window, such as a crash, and a wait that is too long, fail the test.
/// A Folio that ended after it handed its files over is no failure.
pub fn a_window_shows(folios: &mut [Folio]) -> bool {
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
pub fn wait_until(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Long enough for a debug build to open its window on a slow CI machine.
pub const WINDOW_LIMIT: Duration = Duration::from_secs(30);

/// Waits until `sender` ends, checking that it never shows a window. It must end well before
/// a window would show for the user.
pub fn ends_without_a_window(sender: &mut Folio) {
    wait_until("the second Folio to end", Duration::from_secs(15), || {
        assert!(sender.windows().is_empty(), "the second Folio showed a window");
        sender.has_ended()
    });
    let status = sender.child.wait().unwrap();
    assert!(status.success(), "ended with {status}");
}
