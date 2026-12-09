//! Wrapping small secrets (the API key) so only this Windows user can unwrap them.

use std::fmt;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

/// Why a secret could not be wrapped or unwrapped. It never holds the secret.
#[derive(Debug)]
pub struct ProtectError {
    action: &'static str,
    detail: String,
}

impl fmt::Display for ProtectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "could not {} the secret: {}", self.action, self.detail)
    }
}

impl std::error::Error for ProtectError {}

pub trait KeyProtector {
    fn protect(&self, secret: &[u8]) -> Result<Vec<u8>, ProtectError>;
    fn unprotect(&self, wrapped: &[u8]) -> Result<Vec<u8>, ProtectError>;
}

/// Extra input to DPAPI, so a blob made for another program does not unwrap here.
const ENTROPY: &[u8] = b"Folio DPAPI v1";

/// Windows DPAPI for the current user, with no user interface.
#[derive(Clone, Copy, Debug, Default)]
pub struct DpapiProtector;

fn blob(bytes: &[u8], action: &'static str) -> Result<CRYPT_INTEGER_BLOB, ProtectError> {
    let len = u32::try_from(bytes.len()).map_err(|_| ProtectError {
        action,
        detail: "the secret is too large".into(),
    })?;
    Ok(CRYPT_INTEGER_BLOB {
        cbData: len,
        pbData: bytes.as_ptr().cast_mut(),
    })
}

/// Copies the bytes of a DPAPI output blob, then frees the blob.
///
/// # Safety
/// `out` must come from a successful DPAPI call.
unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    // SAFETY: DPAPI filled `out` with `cbData` readable bytes at `pbData`.
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    // SAFETY: DPAPI allocated `pbData` with LocalAlloc; it is freed once, here.
    unsafe { LocalFree(out.pbData.cast()) };
    bytes
}

fn failed(action: &'static str) -> ProtectError {
    ProtectError {
        action,
        detail: std::io::Error::last_os_error().to_string(),
    }
}

impl KeyProtector for DpapiProtector {
    fn protect(&self, secret: &[u8]) -> Result<Vec<u8>, ProtectError> {
        let input = blob(secret, "wrap")?;
        let entropy = blob(ENTROPY, "wrap")?;
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: `input` and `entropy` point to slices that live through the call, the other
        // pointers are null as the documentation allows, and `out` is a valid out-pointer.
        let done = unsafe {
            CryptProtectData(
                &input,
                std::ptr::null(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if done == 0 {
            return Err(failed("wrap"));
        }
        // SAFETY: the call above succeeded.
        Ok(unsafe { take(out) })
    }

    fn unprotect(&self, wrapped: &[u8]) -> Result<Vec<u8>, ProtectError> {
        let input = blob(wrapped, "unwrap")?;
        let entropy = blob(ENTROPY, "unwrap")?;
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: as in `protect`; the description output is not wanted, so it is null.
        let done = unsafe {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if done == 0 {
            return Err(failed("unwrap"));
        }
        // SAFETY: the call above succeeded.
        Ok(unsafe { take(out) })
    }
}

/// A protector for tests: it only scrambles the bytes with one byte, and offers no security.
/// Two protectors with different bytes cannot unwrap each other's output.
#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub struct TestProtector(pub u8);

#[cfg(test)]
impl KeyProtector for TestProtector {
    fn protect(&self, secret: &[u8]) -> Result<Vec<u8>, ProtectError> {
        let mut wrapped = vec![self.0];
        wrapped.extend(secret.iter().map(|b| b ^ self.0));
        Ok(wrapped)
    }

    fn unprotect(&self, wrapped: &[u8]) -> Result<Vec<u8>, ProtectError> {
        match wrapped.split_first() {
            Some((tag, rest)) if *tag == self.0 => Ok(rest.iter().map(|b| b ^ self.0).collect()),
            _ => Err(ProtectError {
                action: "unwrap",
                detail: "wrong protector".into(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip_hides_the_secret() {
        let secret = b"0123456789abcdef0123456789abcdef";
        let wrapped = DpapiProtector.protect(secret).unwrap();
        assert!(!wrapped.windows(secret.len()).any(|w| w == secret));
        assert_eq!(DpapiProtector.unprotect(&wrapped).unwrap(), secret);
    }

    #[test]
    fn dpapi_refuses_a_damaged_blob() {
        let mut wrapped = DpapiProtector.protect(b"secret").unwrap();
        let last = wrapped.len() - 1;
        wrapped[last] ^= 0xFF;
        assert!(DpapiProtector.unprotect(&wrapped).is_err());
        assert!(DpapiProtector.unprotect(b"junk").is_err());
    }
}
