//! Reads and writes on a pipe that stop at a deadline, so a peer that never reads or never
//! writes costs a few seconds, not the thread. The calls are overlapped: each starts, waits on
//! an event for the time left, and is cancelled when the time is up.

use crate::instance::win::{millis, owned};
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::time::Instant;
use windows_sys::Win32::Foundation::{
    ERROR_IO_PENDING, ERROR_OPERATION_ABORTED, ERROR_PIPE_CONNECTED, HANDLE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, DisconnectNamedPipe};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

/// A pipe handle opened for overlapped calls, with the event its calls wait on. One call at
/// a time: the methods take `&mut self`.
pub struct Pipe {
    handle: OwnedHandle,
    event: OwnedHandle,
}

impl Pipe {
    /// Takes a pipe handle that was opened with `FILE_FLAG_OVERLAPPED`.
    pub fn new(handle: OwnedHandle) -> io::Result<Self> {
        // SAFETY: null attributes and name; a manual-reset event that starts not signaled.
        let event = owned(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) })?;
        Ok(Self { handle, event })
    }

    pub fn raw(&self) -> HANDLE {
        self.handle.as_raw_handle()
    }

    /// Reads up to `buf.len()` bytes; fails with `TimedOut` when `deadline` passes first.
    pub fn read(&mut self, buf: &mut [u8], deadline: Instant) -> io::Result<usize> {
        let (handle, len) = (self.raw(), u32::try_from(buf.len()).unwrap_or(u32::MAX));
        self.run(left(deadline), |overlapped| {
            // SAFETY: `buf` stays valid until `run` returns, and `run` returns only when the
            // call has ended. The byte count comes from `GetOverlappedResult`.
            unsafe { ReadFile(handle, buf.as_mut_ptr(), len, std::ptr::null_mut(), overlapped) }
        })
    }

    /// Reads exactly `buf.len()` bytes before `deadline`.
    pub fn read_exact(&mut self, mut buf: &mut [u8], deadline: Instant) -> io::Result<()> {
        while !buf.is_empty() {
            match self.read(buf, deadline)? {
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                n => buf = &mut buf[n..],
            }
        }
        Ok(())
    }

    /// Writes all of `buf` before `deadline`.
    pub fn write_all(&mut self, mut buf: &[u8], deadline: Instant) -> io::Result<()> {
        while !buf.is_empty() {
            let (handle, len) = (self.raw(), u32::try_from(buf.len()).unwrap_or(u32::MAX));
            let written = self.run(left(deadline), |overlapped| {
                // SAFETY: `buf` stays valid until `run` returns, and `run` returns only when
                // the call has ended.
                unsafe { WriteFile(handle, buf.as_ptr(), len, std::ptr::null_mut(), overlapped) }
            })?;
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            buf = &buf[written..];
        }
        Ok(())
    }

    /// Waits, without a limit, for a sender to connect to this server pipe.
    pub fn wait_for_sender(&mut self) -> io::Result<()> {
        let handle = self.raw();
        // SAFETY: the pipe handle is valid. A sender that connected before this call is
        // connected too: `run` treats that answer as success.
        self.run(INFINITE, |overlapped| unsafe { ConnectNamedPipe(handle, overlapped) })
            .map(drop)
    }

    /// Ends the connection to the sender, which frees this server pipe for the next one.
    pub fn disconnect(&self) {
        // SAFETY: the pipe handle is valid; this fails harmlessly when nobody is connected.
        unsafe { DisconnectNamedPipe(self.raw()) };
    }

    /// Runs one overlapped call, started by `start`, and waits at most `wait` milliseconds for
    /// it. Returns the number of bytes it moved.
    fn run(&mut self, wait: u32, start: impl FnOnce(*mut OVERLAPPED) -> i32) -> io::Result<usize> {
        let mut overlapped = OVERLAPPED {
            hEvent: self.event.as_raw_handle(),
            ..Default::default()
        };
        let handle = self.raw();
        let mut timed_out = false;
        if start(&raw mut overlapped) == 0 {
            let error = io::Error::last_os_error();
            match u32::try_from(error.raw_os_error().unwrap_or(0)) {
                Ok(ERROR_IO_PENDING) => {}
                Ok(ERROR_PIPE_CONNECTED) => return Ok(0),
                _ => return Err(error),
            }
            // SAFETY: the event handle is valid.
            if unsafe { WaitForSingleObject(self.event.as_raw_handle(), wait) } != WAIT_OBJECT_0 {
                timed_out = true;
                // SAFETY: cancels the call started above, which `overlapped` identifies. If it
                // ended meanwhile, this does nothing.
                unsafe { CancelIoEx(handle, &raw const overlapped) };
            }
        }
        let mut moved = 0;
        // SAFETY: this waits until the call has ended, finished or cancelled, so the kernel no
        // longer uses `overlapped` or the caller's buffer when it returns.
        if unsafe { GetOverlappedResult(handle, &raw const overlapped, &raw mut moved, 1) } != 0 {
            return Ok(moved as usize);
        }
        let error = io::Error::last_os_error();
        if timed_out && error.raw_os_error() == Some(ERROR_OPERATION_ABORTED as i32) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Err(error)
    }
}

/// The milliseconds until `deadline`.
fn left(deadline: Instant) -> u32 {
    millis(deadline.saturating_duration_since(Instant::now()))
}
