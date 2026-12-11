//! The pipes that carry files to an open Folio, and the checks that a pipe is Folio's own.
//! Part of this feature's `unsafe` code: the other part is in `win` and `pipe/overlapped`.

mod integrity;
mod overlapped;
#[cfg(test)]
mod tests;

pub use overlapped::Pipe;

use super::win::{millis, ok, owned, session_id, wide};
use std::io;
use std::os::windows::io::AsRawHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_SUCCESS, GENERIC_ALL, GENERIC_READ, GENERIC_WRITE, HANDLE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, AddAccessAllowedAce, EqualSid, GetLengthSid, GetTokenInformation,
    InitializeAcl, InitializeSecurityDescriptor, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, SetSecurityDescriptorDacl, TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TokenOwner, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows_sys::Win32::System::Pipes::{
    CreateNamedPipeW, GetNamedPipeClientSessionId, GetNamedPipeServerProcessId, GetNamedPipeServerSessionId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};

/// Room for a token's user and its SID, for an access list with one entry, or for a security
/// descriptor. A SID is at most 68 bytes. u64 keeps the contents aligned.
type Buffer = [u64; 16];

/// The `SECURITY_DESCRIPTOR_REVISION` of the Windows headers.
const SECURITY_DESCRIPTOR_REVISION: u32 = 1;

/// A security identifier of this process's token, which points into `buffer`: `TokenUser`
/// gives the user it runs as; `TokenOwner` gives the owner of the objects it makes, which is
/// the administrators group, not the user, for an administrator with full rights.
fn token_sid(class: TOKEN_INFORMATION_CLASS, buffer: &mut Buffer) -> io::Result<PSID> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `token` is a valid place for the new handle, which `owned` then closes.
    ok(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) })?;
    let token = owned(token)?;
    let mut length = 0;
    // SAFETY: the buffer is writable for the size given, and `length` is a valid place.
    ok(unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            buffer.as_mut_ptr().cast(),
            u32::try_from(size_of_val(buffer)).unwrap_or(0),
            &raw mut length,
        )
    })?;
    // SAFETY: the call succeeded, so the buffer starts with a TOKEN_USER or a TOKEN_OWNER,
    // and both start with the SID.
    Ok(unsafe { *buffer.as_ptr().cast::<PSID>() })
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

/// True when the kernel object `handle` is owned by one of `sids`.
fn owned_by(handle: HANDLE, sids: &[PSID]) -> io::Result<bool> {
    let mut owner: PSID = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the handle is valid, and the two places for the answers are valid. On success
    // `owner` points into `descriptor`, which is freed below.
    let status = unsafe {
        GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &raw mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(i32::try_from(status).unwrap_or(i32::MAX)));
    }
    // SAFETY: all SIDs are valid, `owner` while `descriptor` lives.
    let same = !owner.is_null() && sids.iter().any(|&sid| unsafe { EqualSid(owner, sid) } != 0);
    // SAFETY: `descriptor` was allocated by `GetSecurityInfo` for us, and is freed once.
    unsafe { LocalFree(descriptor) };
    Ok(same)
}

/// The receiving end of a pipe that only this user, on this PC, can open.
pub struct PipeServer(Pipe);

impl PipeServer {
    /// Creates the pipe `name`. Fails when a pipe of that name exists already, so no other
    /// program can be listening under this Folio's name.
    pub fn create(name: &str) -> io::Result<Self> {
        // Built with the basic calls, not from a security descriptor string: parsing one the
        // first time costs several milliseconds of start-up.
        let (mut user, mut acl, mut descriptor): (Buffer, Buffer, Buffer) = ([0; 16], [0; 16], [0; 16]);
        let mut label: Buffer = [0; 16];
        only(token_sid(TokenUser, &mut user)?, &mut acl)?;
        let descriptor: PSECURITY_DESCRIPTOR = descriptor.as_mut_ptr().cast();
        // SAFETY: the buffer is larger than a SECURITY_DESCRIPTOR; the access lists stay alive
        // in `acl` and `label` until the pipe is created.
        unsafe {
            ok(InitializeSecurityDescriptor(descriptor, SECURITY_DESCRIPTOR_REVISION))?;
            ok(SetSecurityDescriptorDacl(descriptor, 1, acl.as_ptr().cast(), 0))?;
        }
        integrity::label_with_own_level(descriptor, &mut label)?;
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
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                &raw const attributes,
            )
        };
        Pipe::new(owned(handle)?).map(Self)
    }

    /// Waits for the next sender. The connection ends when the returned value is dropped.
    pub fn accept(&mut self) -> io::Result<Connection<'_>> {
        loop {
            match self.0.wait_for_sender() {
                Ok(()) => return Ok(Connection(&mut self.0)),
                Err(error) => {
                    // A sender that opened the pipe and left before this call leaves it closing:
                    // every later call fails, and every new sender finds it busy, until it is
                    // disconnected. That is also right after any other failure.
                    self.0.disconnect();
                    if error.raw_os_error() != Some(ERROR_NO_DATA as i32) {
                        return Err(error);
                    }
                }
            }
        }
    }
}

/// A sender connected to a `PipeServer`.
pub struct Connection<'a>(&'a mut Pipe);

impl Connection<'_> {
    pub fn pipe(&mut self) -> &mut Pipe {
        self.0
    }

    /// The session the sender runs in.
    pub fn client_session(&self) -> Option<u32> {
        let mut session = 0;
        // SAFETY: the pipe handle is valid and `session` is a valid place for the answer.
        let ok = unsafe { GetNamedPipeClientSessionId(self.0.raw(), &raw mut session) };
        (ok != 0).then_some(session)
    }

    /// Gives the sender until `deadline` to read what was written and close its end, which
    /// ends this read. Ending the connection earlier could drop the reply unread.
    pub fn wait_for_close(&mut self, deadline: Instant) {
        let mut sink = [0u8; 64];
        while self.0.read(&mut sink, deadline).is_ok_and(|n| n > 0) {}
    }
}

impl Drop for Connection<'_> {
    /// Frees the pipe for the next sender.
    fn drop(&mut self) {
        self.0.disconnect();
    }
}

/// Opens the pipe `name` and checks that it is Folio's own pipe: served by process `server`,
/// which runs this same folio.exe, in this session, as `served_by_us` says. Waits once, up to `limit`,
/// while the pipe is busy with another sender.
pub fn connect(name: &str, server: u32, limit: Duration) -> io::Result<Pipe> {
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
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION | FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        match owned(handle) {
            Ok(pipe) => break Pipe::new(pipe)?,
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
    if !served_by_us(&pipe, server)? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "another program serves this pipe",
        ));
    }
    Ok(pipe)
}

/// True when `pipe` is served by process `server`, which runs this same folio.exe in this
/// session, made as this user (or with this process's own object owner), at an integrity level
/// not lower than ours. The pipe name alone proves none of that: it is the same on the whole
/// PC, and other users can make pipes with any name.
fn served_by_us(pipe: &Pipe, server: u32) -> io::Result<bool> {
    let (mut pid, mut session) = (0, 0);
    // SAFETY: the pipe handle is valid and the two places for the answers are valid.
    let known = unsafe {
        GetNamedPipeServerProcessId(pipe.raw(), &raw mut pid) != 0
            && GetNamedPipeServerSessionId(pipe.raw(), &raw mut session) != 0
    };
    if !known || pid != server || session != session_id() || !runs_this_program(pid) {
        return Ok(false);
    }
    // The pipe is owned by who made it: this user, or, when an administrator with full rights
    // made it, the owner this process gives its own objects. A program of a lower integrity
    // level, such as a sandboxed one, can make a pipe as this user too; its label says so.
    let (mut user, mut owner): (Buffer, Buffer) = ([0; 16], [0; 16]);
    let sids = [token_sid(TokenUser, &mut user)?, token_sid(TokenOwner, &mut owner)?];
    Ok(owned_by(pipe.raw(), &sids)? && !integrity::below_ours(pipe.raw())?)
}

/// True when process `pid` runs the same folio.exe as this process.
pub fn runs_this_program(pid: u32) -> bool {
    program(pid).is_ok_and(|other| program(std::process::id()).is_ok_and(|own| own == other))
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
