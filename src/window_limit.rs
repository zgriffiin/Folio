//! Keeps Folio's window within the largest picture the GPU can draw.
//!
//! Some OpenGL drivers crash, instead of failing, when the window is larger than they can draw:
//! the Intel driver in issue #27 crashed when another program made the window 16,385 pixels tall.
//! Windows does not apply a window's minimum and maximum sizes to another program's
//! `SetWindowPos`, so winit's size limits cannot prevent it. Every size change (a border drag,
//! Snap, maximizing, a display scale change or another program) passes through
//! `WM_WINDOWPOSCHANGING` first, so the limit is applied there.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, GetWindowLongW, SWP_NOSIZE, WINDOWPOS, WM_WINDOWPOSCHANGING,
};

/// Limits the inside of `window` to `max_side` pixels each way. Call it once, from the thread
/// that owns the window.
pub fn limit(window: &impl HasWindowHandle, max_side: usize) {
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: the handle is Folio's own live window and this is its thread. `clamp_size` gets
    // `max_side` as its reference data and needs nothing else.
    unsafe { SetWindowSubclass(handle.hwnd.get() as HWND, Some(clamp_size), 1, max_side) };
}

unsafe extern "system" fn clamp_size(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    max_side: usize,
) -> LRESULT {
    if message == WM_WINDOWPOSCHANGING {
        // SAFETY: for this message `lparam` points to the WINDOWPOS that Windows is about to apply.
        let pos = unsafe { &mut *(lparam as *mut WINDOWPOS) };
        if pos.flags & SWP_NOSIZE == 0 {
            let (frame_width, frame_height) = frame_size(window);
            let max_side = i32::try_from(max_side).unwrap_or(i32::MAX);
            pos.cx = pos.cx.min(max_side.saturating_add(frame_width));
            pos.cy = pos.cy.min(max_side.saturating_add(frame_height));
        }
    }
    // SAFETY: passes the message on, unchanged except for the size, to winit's window procedure.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// The width and height that the border and title bar add to the inside of `window`, at the
/// window's current display scale.
fn frame_size(window: HWND) -> (i32, i32) {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `window` is the live window whose message is being handled, and `rect` outlives
    // the call.
    unsafe {
        let style = GetWindowLongW(window, GWL_STYLE) as u32;
        let ex_style = GetWindowLongW(window, GWL_EXSTYLE) as u32;
        AdjustWindowRectExForDpi(&mut rect, style, 0, ex_style, GetDpiForWindow(window));
    }
    (rect.right - rect.left, rect.bottom - rect.top)
}
