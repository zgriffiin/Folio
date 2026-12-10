//! The Windows calls for handing files to an open Folio, other than those for pipes (see
//! `pipe`): sessions, the launch mutex, and windows. Handles are kept in `OwnedHandle`, so they
//! close on every path.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::Duration;
use windows_sys::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindowAsync, WS_EX_TOOLWINDOW,
};

pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

pub(super) fn millis(time: Duration) -> u32 {
    u32::try_from(time.as_millis()).unwrap_or(u32::MAX - 1)
}

/// A handle from a call that returns null or `INVALID_HANDLE_VALUE` on failure.
pub(super) fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle is valid and was just returned to us, so nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Turns the result of a call that returns 0 on failure into an error.
pub(super) fn ok(result: i32) -> io::Result<()> {
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The Windows session (the user's sign-in on this PC) this process runs in.
pub fn session_id() -> u32 {
    let mut session = 0;
    // SAFETY: `session` is a valid place for the answer. On failure it stays 0.
    unsafe { ProcessIdToSessionId(std::process::id(), &raw mut session) };
    session
}

/// A named mutex held by this thread until dropped. Folios started at the same moment take it
/// in turn, so they agree on one window.
/// Not `Send`: only the thread that took the mutex may release it.
pub struct LaunchLock(OwnedHandle, std::marker::PhantomData<*const ()>);

impl LaunchLock {
    /// Waits up to `limit` for the mutex `name`; `None` when it could not be taken in time.
    pub fn acquire(name: &str, limit: Duration) -> Option<Self> {
        let name = wide(name);
        // SAFETY: `name` is NUL-terminated and outlives the call; null security attributes
        // give the default security.
        let handle = owned(unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) }).ok()?;
        // SAFETY: the handle is a valid mutex handle.
        let waited = unsafe { WaitForSingleObject(handle.as_raw_handle(), millis(limit)) };
        // An abandoned mutex is ours too: the Folio that held it ended without letting go.
        (waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED).then_some(Self(handle, std::marker::PhantomData))
    }
}

impl Drop for LaunchLock {
    fn drop(&mut self) {
        // SAFETY: this thread owns the mutex (taken in `acquire`); the handle closes after.
        unsafe { ReleaseMutex(self.0.as_raw_handle()) };
    }
}

/// The visible top-level windows, other than tool windows, and their processes, top-most first: the window the user
/// used last comes before the ones under it.
fn visible_windows() -> Vec<(HWND, u32)> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> i32 {
        // SAFETY: `list` is the vector passed to EnumWindows below, alive and not otherwise
        // borrowed during the call; `window` is a window handle Windows just gave us.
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

/// The processes with visible windows, in the order of their top-most window.
pub fn window_owners() -> Vec<u32> {
    let mut owners: Vec<u32> = Vec::new();
    for (_, pid) in visible_windows() {
        if !owners.contains(&pid) {
            owners.push(pid);
        }
    }
    owners
}

/// Lets process `pid` bring its window to the front, as this process, started by the user,
/// may do.
pub fn allow_foreground(pid: u32) {
    // SAFETY: no pointers; a failure only means the window stays where it is.
    unsafe { AllowSetForegroundWindow(pid) };
}

/// Restores this process's window if it is minimized, and brings it to the front.
pub fn bring_own_window_to_front() {
    let own = std::process::id();
    let Some((window, _)) = visible_windows().into_iter().find(|&(_, pid)| pid == own) else {
        return;
    };
    // SAFETY: `window` is a window handle of this process. ShowWindowAsync does not wait for
    // the window's thread, so this thread never blocks on it.
    unsafe {
        if IsIconic(window) != 0 {
            ShowWindowAsync(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
}
