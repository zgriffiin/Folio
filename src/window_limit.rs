//! Keeps Folio's window within the largest picture the GPU can draw.
//!
//! Some OpenGL drivers crash, instead of failing, when the window is larger than they can draw:
//! the Intel driver in issue #27 crashed when another program made the window 16,385 pixels tall.
//! Windows does not apply a window's minimum and maximum sizes to another program's
//! `SetWindowPos`, so winit's size limits cannot prevent it. A size change (a border drag,
//! Snap, maximizing, a display scale change or another program) passes through
//! `WM_WINDOWPOSCHANGING` first, so the limit is applied there. A program can skip that message
//! (`SWP_NOSENDCHANGING`); then the window is made smaller in `WM_WINDOWPOSCHANGED`, before winit
//! hears of the new size.
//!
//! The limit wraps the window's own procedure (`GWLP_WNDPROC`) instead of using `SetWindowSubclass`,
//! because that would load `comctl32.dll`, which Folio does not otherwise load at start-up.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, GWL_EXSTYLE, GWL_STYLE, GWLP_WNDPROC, GetWindowLongW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WINDOWPOS, WM_NCDESTROY, WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING,
    WNDPROC,
};

/// The window procedure that `limit` replaced (0 while none is). Folio has one window, and only
/// its thread reads these two values.
static PREVIOUS: AtomicIsize = AtomicIsize::new(0);
static MAX_SIDE: AtomicUsize = AtomicUsize::new(usize::MAX);

/// Limits the inside of `window` to `max_side` pixels each way. Call it once, from the thread
/// that owns the window.
pub fn limit(window: &impl HasWindowHandle, max_side: usize) {
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    if PREVIOUS.load(Ordering::Relaxed) != 0 {
        return;
    }
    MAX_SIDE.store(max_side, Ordering::Relaxed);
    // SAFETY: the handle is Folio's own live window and this is its thread, so no message reaches
    // the window between the call and the store. `clamp_size` has the signature of a window procedure.
    let previous = unsafe {
        SetWindowLongPtrW(
            handle.hwnd.get() as HWND,
            GWLP_WNDPROC,
            clamp_size as *const () as isize,
        )
    };
    PREVIOUS.store(previous, Ordering::Relaxed);
}

unsafe extern "system" fn clamp_size(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the value is the window procedure that `SetWindowLongPtrW` returned, a function
    // pointer or 0, and 0 becomes `None`.
    let previous: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(PREVIOUS.load(Ordering::Relaxed)) };
    if message == WM_WINDOWPOSCHANGING {
        // SAFETY: for this message `lparam` points to the WINDOWPOS that Windows is about to apply.
        clamp(window, unsafe { &mut *(lparam as *mut WINDOWPOS) });
    } else if message == WM_WINDOWPOSCHANGED {
        // SAFETY: for this message `lparam` points to the WINDOWPOS that Windows has applied.
        let pos = unsafe { &mut *(lparam as *mut WINDOWPOS) };
        // A program that resizes with SWP_NOSENDCHANGING skips the message above, so the window
        // can already be too large. It is made smaller before winit hears of the change.
        if clamp(window, pos) {
            // SAFETY: `window` is the live window whose message is being handled, on its thread.
            unsafe {
                SetWindowPos(
                    window,
                    std::ptr::null_mut(),
                    0,
                    0,
                    pos.cx,
                    pos.cy,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
        }
    } else if message == WM_NCDESTROY {
        // The window's last message: put its own procedure back.
        PREVIOUS.store(0, Ordering::Relaxed);
        // SAFETY: `window` is the live window whose message is being handled, and `previous` is
        // the procedure that was there before this one.
        unsafe {
            SetWindowLongPtrW(
                window,
                GWLP_WNDPROC,
                previous.map_or(0, |procedure| procedure as *const () as isize),
            )
        };
    }
    // SAFETY: passes the message on, unchanged except for the size, to winit's window procedure.
    unsafe { CallWindowProcW(previous, window, message, wparam, lparam) }
}

/// Limits the size in `pos` so the inside of `window` fits the limit. True when it was too large.
fn clamp(window: HWND, pos: &mut WINDOWPOS) -> bool {
    if pos.flags & SWP_NOSIZE != 0 {
        return false;
    }
    let (frame_width, frame_height) = frame_size(window);
    let max_side = i32::try_from(MAX_SIDE.load(Ordering::Relaxed)).unwrap_or(i32::MAX);
    let (width, height) = (
        pos.cx.min(max_side.saturating_add(frame_width)),
        pos.cy.min(max_side.saturating_add(frame_height)),
    );
    let changed = (width, height) != (pos.cx, pos.cy);
    (pos.cx, pos.cy) = (width, height);
    changed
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
