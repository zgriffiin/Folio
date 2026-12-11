//! The Windows calls the update check needs: HTTPS requests (WinHTTP, which uses the system
//! proxy settings), SHA-256 (BCrypt), and starting a program or opening a web page (Shell).

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::time::Instant;
use windows_sys::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx};
use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Milliseconds to find the server and to connect, and to wait for each part of an answer.
const CONNECT_TIMEOUT: i32 = 15_000;
const RECEIVE_TIMEOUT: i32 = 30_000;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn last_error(what: &str) -> String {
    format!("{what} failed ({}).", std::io::Error::last_os_error())
}

/// Loads winhttp.dll from System32. folio.exe loads it only at its first call (`build.rs`), and
/// Windows would look for it in the usual places, the program's folder first; once this copy is
/// loaded, that first call uses it.
fn load_winhttp() -> Result<(), String> {
    let name = wide("winhttp.dll");
    // SAFETY: `name` is a NUL-terminated wide string; the library is looked up in System32 only.
    // The handle is not freed, so the library stays loaded for the calls that follow.
    let module = unsafe { LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        return Err(last_error("Loading WinHTTP"));
    }
    Ok(())
}

/// A WinHTTP handle, closed when dropped, so every path closes it.
struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void, what: &str) -> Result<Self, String> {
        if handle.is_null() {
            Err(last_error(what))
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from WinHTTP, is not null, and is closed only here.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Splits `https://host/path` into the host and the path. Ports, user names and other
/// schemes are refused; the URLs Folio asks for have none.
fn split_https(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let slash = rest.find('/')?;
    let (host, path) = rest.split_at(slash);
    let host_ok = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    host_ok.then_some((host, path))
}

/// Loads WinHTTP and starts a session with Folio's name and the time limits above.
fn open_session() -> Result<Handle, String> {
    load_winhttp()?;
    let agent = wide(concat!("Folio/", env!("CARGO_PKG_VERSION")));
    // SAFETY: `agent` is NUL-terminated and outlives the call; the handle is checked before use
    // and closed by `Handle`.
    unsafe {
        let session = Handle::new(
            WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0),
            "Starting WinHTTP",
        )?;
        if WinHttpSetTimeouts(
            session.0,
            CONNECT_TIMEOUT,
            CONNECT_TIMEOUT,
            CONNECT_TIMEOUT,
            RECEIVE_TIMEOUT,
        ) == 0
        {
            return Err(last_error("Setting time limits"));
        }
        Ok(session)
    }
}

/// Gets `url` over HTTPS and returns the body of a `200 OK` answer. Redirects are followed,
/// but never from HTTPS to HTTP. A body longer than `limit` bytes is refused. The body is
/// not read after `deadline`; the time limits above also end a stalled connection.
pub fn get(url: &str, limit: usize, deadline: Instant) -> Result<Vec<u8>, String> {
    let (host, path) = split_https(url).ok_or_else(|| format!("Not an HTTPS address: {url}"))?;
    let (host, path, verb) = (wide(host), wide(path), wide("GET"));
    let session = open_session()?;
    // SAFETY: every string is NUL-terminated and outlives the call that reads it; each handle
    // is checked before use and closed by `Handle` (the request first, the session last).
    unsafe {
        let connection = Handle::new(
            WinHttpConnect(session.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0),
            "Connecting",
        )?;
        let request = Handle::new(
            WinHttpOpenRequest(
                connection.0,
                verb.as_ptr(),
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            ),
            "Making the request",
        )?;
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0 {
            return Err(last_error("Sending the request"));
        }
        if WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(last_error("Receiving the answer"));
        }
        let status = status_code(&request)?;
        if status != 200 {
            return Err(format!("The server answered {status}."));
        }
        read_body(&request, limit, deadline)
    }
}

/// The HTTP status code of a request whose answer has arrived.
unsafe fn status_code(request: &Handle) -> Result<u32, String> {
    let mut status: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the buffer is a u32 and `size` says so; no header name or index is used.
    let ok = unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &raw mut size,
            null_mut(),
        )
    };
    if ok == 0 {
        Err(last_error("Reading the answer"))
    } else {
        Ok(status)
    }
}

/// Reads the whole body, up to `limit` bytes, before `deadline`.
unsafe fn read_body(request: &Handle, limit: usize, deadline: Instant) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        if Instant::now() >= deadline {
            return Err("The download took too long.".into());
        }
        let mut read: u32 = 0;
        // SAFETY: WinHTTP writes at most `chunk.len()` bytes into `chunk` and says how many.
        let ok = unsafe { WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &raw mut read) };
        if ok == 0 {
            return Err(last_error("Downloading"));
        }
        let read = (read as usize).min(chunk.len());
        if read == 0 {
            return Ok(body);
        }
        if body.len() + read > limit {
            return Err("The download is larger than expected.".into());
        }
        body.extend_from_slice(&chunk[..read]);
    }
}

/// The SHA-256 of `bytes`.
pub fn sha256(bytes: &[u8]) -> Result<[u8; 32], String> {
    let length = u32::try_from(bytes.len()).map_err(|_| "The download is too large.".to_string())?;
    let mut hash = [0u8; 32];
    // SAFETY: the input and output buffers are valid for the lengths given; the SHA-256
    // pseudo-handle needs no opening or closing.
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            bytes.as_ptr(),
            length,
            hash.as_mut_ptr(),
            32,
        )
    };
    if status == 0 {
        Ok(hash)
    } else {
        Err(format!("Checking the download failed ({status:#x})."))
    }
}

/// Opens a file or a web page as Explorer would: a program starts, a page opens in the
/// browser. `arguments` go to a program.
pub fn shell_open(target: &str, arguments: Option<&str>) -> Result<(), String> {
    let (verb, target) = (wide("open"), wide(target));
    let arguments = arguments.map(wide);
    // SAFETY: COM is set up for this thread as the Shell asks; a second call on the same
    // thread only returns S_FALSE. The strings are NUL-terminated and outlive the call.
    let result = unsafe {
        CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
        let arguments = arguments.as_ref().map_or(null(), |a| a.as_ptr());
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            arguments,
            null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW returns a number above 32 when it worked.
    if result as isize > 32 {
        Ok(())
    } else {
        Err(format!("Windows could not start it (error {}).", result as isize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_https_addresses() {
        let cases = [
            (
                "https://api.github.com/repos/x/releases/latest",
                Some(("api.github.com", "/repos/x/releases/latest")),
            ),
            ("https://github.com/a/b?c=d", Some(("github.com", "/a/b?c=d"))),
            ("http://github.com/a", None),
            ("https://github.com", None),
            ("https://github.com:444/a", None),
            ("https://user@github.com/a", None),
            ("https:///a", None),
        ];
        for (url, expected) in cases {
            assert_eq!(split_https(url), expected, "{url}");
        }
    }

    #[test]
    fn hashes_with_sha256() {
        let hex = |hash: [u8; 32]| hash.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(
            hex(sha256(b"abc").unwrap()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(sha256(b"").unwrap()),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
