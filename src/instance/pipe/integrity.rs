//! Mandatory integrity levels. A program of a lower level, such as a sandboxed one that runs as
//! the same user, can make a pipe that passes the checks of owner and program; a sender must
//! not trust a pipe that a lower level made.

use crate::instance::win::{ok, owned};
use std::io;
use std::os::windows::io::AsRawHandle;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows_sys::Win32::Security::{
    ACE_HEADER, ACL, ACL_REVISION, AddMandatoryAce, GetAce, GetSidSubAuthority, GetSidSubAuthorityCount,
    GetTokenInformation, InitializeAcl, LABEL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SYSTEM_MANDATORY_LABEL_ACE, SetSecurityDescriptorSacl, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The medium integrity level, which objects without a label have, and which a normal program,
/// also an elevated one, gives the objects it makes.
const MEDIUM: u32 = 0x2000;
/// `SYSTEM_MANDATORY_LABEL_ACE_TYPE`, the entry of a label in an access list.
const LABEL_ACE_TYPE: u8 = 0x11;
/// `SYSTEM_MANDATORY_LABEL_NO_WRITE_UP` and `_NO_READ_UP`: a lower level may neither write nor read.
const NO_WRITE_OR_READ_UP: u32 = 0x1 | 0x2;

/// True when the kernel object `handle` has a lower integrity level than this process. An
/// elevated process counts as medium, so it still trusts the pipe of a normal Folio.
pub fn below_ours(handle: HANDLE) -> io::Result<bool> {
    Ok(level_of(handle)? < own_level()?)
}

/// Puts a label of this process's level, in `acl`, on the security `descriptor`, so a program of
/// a lower level cannot write to or read what is made with it. Without it, what an elevated
/// process makes counts as medium, and a normal program of this user could send it files.
pub fn label_with_own_level(descriptor: PSECURITY_DESCRIPTOR, acl: &mut [u64; 16]) -> io::Result<()> {
    // The SID S-1-16-<level>: revision 1, one number, authority 16.
    let sid = [0x1000_0000_0000_0101, u64::from(token_level()?)];
    let acl = acl.as_mut_ptr().cast::<ACL>();
    // SAFETY: the access list is writable for the size given, which holds its header, one label
    // entry and the 12 bytes of the SID; the SID is complete; the descriptor is valid, and the
    // access list outlives its use, which the caller keeps it for.
    unsafe {
        ok(InitializeAcl(
            acl,
            u32::try_from(size_of::<[u64; 16]>()).unwrap_or(0),
            ACL_REVISION,
        ))?;
        ok(AddMandatoryAce(
            acl,
            ACL_REVISION,
            0,
            NO_WRITE_OR_READ_UP,
            sid.as_ptr() as PSID,
        ))?;
        ok(SetSecurityDescriptorSacl(descriptor, 1, acl, 0))
    }
}

/// The level of the process, at most medium.
fn own_level() -> io::Result<u32> {
    token_level().map(|level| level.min(MEDIUM))
}

/// The level of the process.
fn token_level() -> io::Result<u32> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `token` is a valid place for the new handle, which `owned` then closes.
    ok(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) })?;
    let token = owned(token)?;
    let mut buffer = [0u64; 16];
    let mut length = 0;
    // SAFETY: the buffer is writable for the size given, and `length` is a valid place.
    ok(unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            buffer.as_mut_ptr().cast(),
            u32::try_from(size_of_val(&buffer)).unwrap_or(0),
            &raw mut length,
        )
    })?;
    // SAFETY: the call succeeded, so the buffer starts with a TOKEN_MANDATORY_LABEL, and its SID
    // follows in the buffer.
    let level = unsafe { level_in(buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>().read().Label.Sid) };
    level.ok_or_else(|| io::Error::other("no integrity level"))
}

/// The level of the kernel object `handle`: its label, or medium without one.
fn level_of(handle: HANDLE) -> io::Result<u32> {
    label_of(handle).map(|level| level.unwrap_or(MEDIUM))
}

/// The level in the label of the kernel object `handle`, if it has one.
fn label_of(handle: HANDLE) -> io::Result<Option<u32>> {
    let mut sacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the handle is valid, and the places for the answers are valid. On success `sacl`
    // is null or points into `descriptor`, which is freed below.
    let status = unsafe {
        GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            LABEL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut sacl,
            &raw mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(i32::try_from(status).unwrap_or(i32::MAX)));
    }
    // SAFETY: `sacl` is null or valid while `descriptor` lives.
    let level = unsafe { label_in(sacl) };
    // SAFETY: `descriptor` was allocated by `GetSecurityInfo` for us, and is freed once.
    unsafe { LocalFree(descriptor) };
    Ok(level)
}

/// The level in the label of the access list `sacl`, if it is not null and has a label.
///
/// # Safety
/// `sacl` must be null or point to a valid access list.
unsafe fn label_in(sacl: *const ACL) -> Option<u32> {
    if sacl.is_null() {
        return None;
    }
    // SAFETY: `sacl` is a valid access list; `GetAce` gives pointers to its entries, and an entry
    // of the label type is a SYSTEM_MANDATORY_LABEL_ACE, with its SID at `SidStart`.
    unsafe {
        (0..u32::from((*sacl).AceCount)).find_map(|index| {
            let mut entry = std::ptr::null_mut();
            if GetAce(sacl, index, &raw mut entry) == 0 || (*entry.cast::<ACE_HEADER>()).AceType != LABEL_ACE_TYPE {
                return None;
            }
            // A label whose level cannot be read counts as the lowest: Windows treats such a
            // label (S-1-16 with no number) as no higher than low.
            Some(level_in(&raw mut (*entry.cast::<SYSTEM_MANDATORY_LABEL_ACE>()).SidStart as PSID).unwrap_or(0))
        })
    }
}

/// The level that a label's `sid` states: its last number.
///
/// # Safety
/// `sid` must point to a valid SID.
unsafe fn level_in(sid: PSID) -> Option<u32> {
    // SAFETY: `sid` is a valid SID; the count is read before the number it counts.
    unsafe {
        let count = u32::from(*GetSidSubAuthorityCount(sid));
        (count > 0).then(|| *GetSidSubAuthority(sid, count - 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::win::wide;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows_sys::Win32::Security::Authorization::SetSecurityInfo;
    use windows_sys::Win32::Security::{ACL_REVISION, AddMandatoryAce, InitializeAcl};
    use windows_sys::Win32::System::Threading::CreateEventW;

    /// A named event, which stands in for a pipe: any named kernel object can have a label.
    fn event() -> std::os::windows::io::OwnedHandle {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let name = wide(&format!(
            r"Local\Folio.unit-level-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        // SAFETY: null attributes; the name is NUL-terminated; a manual-reset event that starts
        // not signaled.
        owned(unsafe { CreateEventW(std::ptr::null(), 1, 0, name.as_ptr()) }).unwrap()
    }

    /// Gives `handle` a label of `level`, as a sandboxed program does to what it makes.
    fn label(handle: HANDLE, level: u32) {
        // The SID S-1-16-<level>: revision 1, one number, authority 16.
        label_sid(handle, &[0x1000_0000_0000_0101, u64::from(level)]);
    }

    /// Gives `handle` a label with the SID in `sid`.
    fn label_sid(handle: HANDLE, sid: &[u64]) {
        let mut acl = [0u64; 16];
        let acl_ptr = acl.as_mut_ptr().cast::<ACL>();
        // SAFETY: the access list is writable for the size given, and the SID is complete. Both
        // outlive the calls.
        unsafe {
            assert_ne!(InitializeAcl(acl_ptr, 128, ACL_REVISION), 0);
            assert_ne!(AddMandatoryAce(acl_ptr, ACL_REVISION, 0, 1, sid.as_ptr() as PSID), 0);
            let status = SetSecurityInfo(
                handle,
                SE_KERNEL_OBJECT,
                LABEL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
                acl_ptr,
            );
            assert_eq!(status, ERROR_SUCCESS);
        }
    }

    /// A Folio's pipe has the Folio's own level, so an elevated Folio takes no files from a
    /// normal program, which Windows then does not let write to it.
    #[test]
    fn a_folio_pipe_is_labelled_with_the_folio_s_own_level() {
        let name = format!(r"\\.\pipe\Folio.unit-{}-label", std::process::id());
        let server = crate::instance::pipe::PipeServer::create(&name).unwrap();
        assert_eq!(label_of(server.0.raw()).unwrap(), Some(token_level().unwrap()));
    }

    #[test]
    fn an_object_with_a_lower_level_than_this_process_is_below_it() {
        let own = own_level().unwrap();
        assert!(own >= MEDIUM, "this test needs a normal program, not a sandboxed one");
        let plain = event();
        assert_eq!(
            level_of(plain.as_raw_handle()).unwrap(),
            MEDIUM,
            "no label means medium"
        );
        assert!(!below_ours(plain.as_raw_handle()).unwrap());

        let low = event();
        label(low.as_raw_handle(), 0x1000);
        assert_eq!(level_of(low.as_raw_handle()).unwrap(), 0x1000);
        assert!(below_ours(low.as_raw_handle()).unwrap(), "a lower level is turned away");

        let same = event();
        label(same.as_raw_handle(), own);
        assert!(!below_ours(same.as_raw_handle()).unwrap(), "the same level is trusted");

        // S-1-16 with no number: Windows lets a sandboxed program set it, and treats it as no
        // higher than low, so it must not count as "no label".
        let bare = event();
        label_sid(bare.as_raw_handle(), &[0x1000_0000_0000_0001]);
        assert!(
            below_ours(bare.as_raw_handle()).unwrap(),
            "a label without a level is turned away"
        );
    }
}
