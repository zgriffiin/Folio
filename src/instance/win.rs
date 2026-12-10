//! The Windows calls for handing files to an open Folio. All of this feature's `unsafe` code
//! is here. Handles are kept in `OwnedHandle` or `File`, so they close on every path.

use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_ALL, GENERIC_READ, GENERIC_WRITE, HANDLE, HWND,
    INVALID_HANDLE_VALUE, LPARAM, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, AddAccessAllowedAce, GetLengthSid, GetTokenInformation, InitializeAcl,
    InitializeSecurityDescriptor, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, SetSecurityDescriptorDacl,
    TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientSessionId, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, ReleaseMutex, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindowAsync, WS_EX_TOOLWINDOW,
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn millis(time: Duration) -> u32 {
    u32::try_from(time.as_millis()).unwrap_or(u32::MAX - 1)
}

/// A handle from a call that returns null or `INVALID_HANDLE_VALUE` on failure.
fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle is valid and was just returned to us, so nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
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

/// Room for a token's user and its SID, for an access list with one entry, or for a security
/// descriptor. A SID is at most 68 bytes. u64 keeps the contents aligned.
type Buffer = [u64; 16];

/// The `SECURITY_DESCRIPTOR_REVISION` of the Windows headers.
const SECURITY_DESCRIPTOR_REVISION: u32 = 1;

fn ok(result: i32) -> io::Result<()> {
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The security identifier of the user this process runs as. It points into `buffer`.
fn user_sid(buffer: &mut Buffer) -> io::Result<PSID> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `token` is a valid place for the new handle, which `owned` then closes.
    ok(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) })?;
    let token = owned(token)?;
    let mut length = 0;
    // SAFETY: the buffer is writable for the size given, and `length` is a valid place.
    ok(unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            u32::try_from(size_of_val(buffer)).unwrap_or(0),
            &raw mut length,
        )
    })?;
    // SAFETY: the call succeeded, so the buffer starts with a TOKEN_USER.
    Ok(unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid })
}

/// Fills `acl` with an access list that gives `sid` full access and nobody else any.
fn only(sid: PSID, acl: &mut Buffer) -> io::Result<()> {
    // SAFETY: `sid` is a valid SID.
    let sid_length = unsafe { GetLengthSid(sid) } as usize;
    // The entry's last field is the first 4 bytes of the SID.
    let size = size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>() + sid_length;
    if size > size_of_val(acl) {
        return Err(io::Error::other("user SID too long"));
    }
    let acl = acl.as_mut_ptr().cast::<ACL>();
    // SAFETY: `acl` is writable for `size` bytes, and `sid` is a valid SID.
    unsafe {
        ok(InitializeAcl(acl, u32::try_from(size).unwrap_or(0), ACL_REVISION))?;
        ok(AddAccessAllowedAce(acl, ACL_REVISION, GENERIC_ALL, sid))
    }
}

/// The receiving end of a pipe that only this user, on this PC, can open.
pub struct PipeServer(File);

impl PipeServer {
    /// Creates the pipe `name`. Fails when a pipe of that name exists already, so no other
    /// program can be listening under this Folio's name.
    pub fn create(name: &str) -> io::Result<Self> {
        // Built with the basic calls, not from a security descriptor string: parsing one the
        // first time costs several milliseconds of start-up.
        let (mut user, mut acl, mut descriptor): (Buffer, Buffer, Buffer) = ([0; 16], [0; 16], [0; 16]);
        only(user_sid(&mut user)?, &mut acl)?;
        let descriptor: PSECURITY_DESCRIPTOR = descriptor.as_mut_ptr().cast();
        // SAFETY: the buffer is larger than a SECURITY_DESCRIPTOR; the access list stays alive
        // in `acl` until the pipe is created.
        unsafe {
            ok(InitializeSecurityDescriptor(descriptor, SECURITY_DESCRIPTOR_REVISION))?;
            ok(SetSecurityDescriptorDacl(descriptor, 1, acl.as_ptr().cast(), 0))?;
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(0),
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let name = wide(name);
        // SAFETY: the name and the attributes, with the descriptor and its access list,
        // outlive the call.
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                &raw const attributes,
            )
        };
        Ok(Self(File::from(owned(handle)?)))
    }

    /// Waits for the next sender. The connection ends when the returned value is dropped.
    pub fn accept(&self) -> io::Result<Connection<'_>> {
        // SAFETY: the pipe handle is valid; null means a blocking, not an overlapped, wait.
        let connected = unsafe { ConnectNamedPipe(self.0.as_raw_handle(), std::ptr::null_mut()) } != 0;
        let connection = Connection(&self.0);
        let error = io::Error::last_os_error();
        // A sender that connected before this call is connected too.
        if connected || error.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) {
            return Ok(connection);
        }
        Err(error)
    }
}

/// A sender connected to a `PipeServer`.
pub struct Connection<'a>(&'a File);

impl Connection<'_> {
    pub fn file(&self) -> &File {
        self.0
    }

    /// The session the sender runs in.
    pub fn client_session(&self) -> Option<u32> {
        let mut session = 0;
        // SAFETY: the pipe handle is valid and `session` is a valid place for the answer.
        let ok = unsafe { GetNamedPipeClientSessionId(self.0.as_raw_handle(), &raw mut session) };
        (ok != 0).then_some(session)
    }
}

impl Drop for Connection<'_> {
    /// Lets the sender read the reply, then frees the pipe for the next sender.
    fn drop(&mut self) {
        let handle = self.0.as_raw_handle();
        // SAFETY: the pipe handle is valid; both calls fail harmlessly when the sender left.
        unsafe {
            FlushFileBuffers(handle);
            DisconnectNamedPipe(handle);
        }
    }
}

/// Opens the pipe `name` and checks that process `server` serves it and runs this same
/// folio.exe. Waits once, up to `limit`, while the pipe is busy with another sender.
pub fn connect(name: &str, server: u32, limit: Duration) -> io::Result<File> {
    let name = wide(name);
    let mut waited = false;
    let pipe = loop {
        // SAFETY: the name is NUL-terminated. Identification-level security keeps the server
        // from acting as this user.
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                std::ptr::null_mut(),
            )
        };
        match owned(handle) {
            Ok(pipe) => break pipe,
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && !waited => {
                waited = true;
                // SAFETY: the name is NUL-terminated.
                if unsafe { WaitNamedPipeW(name.as_ptr(), millis(limit)) } == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Err(error) => return Err(error),
        }
    };
    let mut pid = 0;
    // SAFETY: the pipe handle is valid and `pid` is a valid place for the answer.
    let ok = unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &raw mut pid) };
    if ok == 0 || pid != server || program(pid)? != program(std::process::id())? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "another program serves this pipe",
        ));
    }
    Ok(File::from(pipe))
}

/// The full path of the program that process `pid` runs.
fn program(pid: u32) -> io::Result<Vec<u16>> {
    // SAFETY: no pointers; the handle, if any, is closed by `owned`.
    let process = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    let mut path = vec![0u16; 32_768];
    let mut len = u32::try_from(path.len()).unwrap_or(0);
    // SAFETY: `path` is writable for `len` units, and `len` is a valid place for the answer.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            process.as_raw_handle(),
            PROCESS_NAME_WIN32,
            path.as_mut_ptr(),
            &raw mut len,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    path.truncate(usize::try_from(len).unwrap_or(0));
    Ok(path)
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
