//! The message a starting Folio sends to a running one: the files to open.
//!
//! Layout, all numbers little-endian u32: the magic `FOL1`, the number of paths, then for each
//! path its length in UTF-16 units and the units. Paths travel as UTF-16 because a Windows path
//! can hold text that a `String` cannot.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

const MAGIC: &[u8; 4] = b"FOL1";
/// The most paths one message carries.
pub const MAX_PATHS: usize = 1024;
/// The longest path Windows accepts, in UTF-16 units.
pub const MAX_PATH_UNITS: usize = 32_767;
/// The largest message, in bytes. The receiver reads no more than this.
pub const MAX_BYTES: usize = 1 << 20;

/// Why a message was not made or not accepted.
#[derive(Debug, PartialEq, Eq)]
pub enum Invalid {
    TooLarge,
    BadMagic,
    NoPaths,
    TooManyPaths,
    Truncated,
    /// Empty, too long, not absolute, or with a NUL in it.
    BadPath,
    TrailingBytes,
}

/// The message for `paths`, which must be absolute: the receiver runs in another folder.
pub fn encode(paths: &[PathBuf]) -> Result<Vec<u8>, Invalid> {
    check_count(paths.len())?;
    let mut out = Vec::with_capacity(8 + paths.len() * 64);
    out.extend_from_slice(MAGIC);
    push_u32(&mut out, paths.len());
    for path in paths {
        let units: Vec<u16> = path.as_os_str().encode_wide().collect();
        check_path(&units)?;
        push_u32(&mut out, units.len());
        for unit in units {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        if out.len() > MAX_BYTES {
            return Err(Invalid::TooLarge);
        }
    }
    Ok(out)
}

/// The paths in a message, or why it is not a valid one.
pub fn decode(bytes: &[u8]) -> Result<Vec<PathBuf>, Invalid> {
    if bytes.len() > MAX_BYTES {
        return Err(Invalid::TooLarge);
    }
    let mut rest = bytes;
    if take(&mut rest, 4)? != MAGIC {
        return Err(Invalid::BadMagic);
    }
    let count = take_u32(&mut rest)?;
    check_count(count)?;
    let mut paths = Vec::with_capacity(count);
    for _ in 0..count {
        let len = take_u32(&mut rest)?;
        if len == 0 || len > MAX_PATH_UNITS {
            return Err(Invalid::BadPath);
        }
        let units: Vec<u16> = take(&mut rest, len * 2)?
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        check_path(&units)?;
        paths.push(PathBuf::from(OsString::from_wide(&units)));
    }
    if !rest.is_empty() {
        return Err(Invalid::TrailingBytes);
    }
    Ok(paths)
}

fn check_count(count: usize) -> Result<(), Invalid> {
    match count {
        0 => Err(Invalid::NoPaths),
        n if n > MAX_PATHS => Err(Invalid::TooManyPaths),
        _ => Ok(()),
    }
}

fn check_path(units: &[u16]) -> Result<(), Invalid> {
    let absolute = std::path::Path::new(&OsString::from_wide(units)).is_absolute();
    if units.is_empty() || units.len() > MAX_PATH_UNITS || units.contains(&0) || !absolute {
        return Err(Invalid::BadPath);
    }
    Ok(())
}

fn push_u32(out: &mut Vec<u8>, n: usize) {
    // Callers checked `n` against limits far below u32::MAX.
    out.extend_from_slice(&u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes());
}

fn take<'a>(rest: &mut &'a [u8], n: usize) -> Result<&'a [u8], Invalid> {
    if rest.len() < n {
        return Err(Invalid::Truncated);
    }
    let (head, tail) = rest.split_at(n);
    *rest = tail;
    Ok(head)
}

fn take_u32(rest: &mut &[u8]) -> Result<usize, Invalid> {
    let bytes = take(rest, 4)?;
    let n = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    usize::try_from(n).map_err(|_| Invalid::TooLarge)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    /// A message with the right magic, the given count, and one path of `units`.
    fn raw(count: u32, units: &[u16]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
        units.iter().for_each(|u| out.extend_from_slice(&u.to_le_bytes()));
        out
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn paths_survive_the_trip() {
        let unpaired = PathBuf::from(OsString::from_wide(&[u16::from(b'C'), 0x3A, 0x5C, 0xD800, 0x61]));
        let long = PathBuf::from(format!(r"C:\{}", "a".repeat(MAX_PATH_UNITS - 3)));
        let many: Vec<PathBuf> = (0..MAX_PATHS).map(|i| PathBuf::from(format!(r"C:\{i}.pdf"))).collect();
        let cases: Vec<Vec<PathBuf>> = vec![
            paths(&[r"C:\a.pdf"]),
            paths(&[
                r"C:\Users\me\Docs\résumé 1.pdf",
                r"\\server\share\b.pdf",
                r"\\?\C:\c.pdf",
            ]),
            vec![unpaired],
            vec![long],
            many,
        ];
        for case in cases {
            let message = encode(&case).unwrap();
            assert_eq!(decode(&message).unwrap(), case);
        }
    }

    #[test]
    fn bad_paths_are_not_sent() {
        let too_many: Vec<PathBuf> = (0..=MAX_PATHS).map(|i| PathBuf::from(format!(r"C:\{i}.pdf"))).collect();
        let too_long = PathBuf::from(format!(r"C:\{}", "a".repeat(MAX_PATH_UNITS)));
        let cases: Vec<(Vec<PathBuf>, Invalid)> = vec![
            (vec![], Invalid::NoPaths),
            (too_many, Invalid::TooManyPaths),
            (paths(&["relative.pdf"]), Invalid::BadPath),
            (paths(&[r"\no-drive.pdf"]), Invalid::BadPath),
            (paths(&[""]), Invalid::BadPath),
            (paths(&["C:\\a\0b.pdf"]), Invalid::BadPath),
            (vec![too_long], Invalid::BadPath),
        ];
        for (case, expected) in cases {
            assert_eq!(encode(&case), Err(expected), "{case:?}");
        }
    }

    #[test]
    fn malformed_messages_are_refused() {
        let good = encode(&paths(&[r"C:\a.pdf"])).unwrap();
        let mut trailing = good.clone();
        trailing.push(0);
        let mut bad_magic = good.clone();
        bad_magic[0] = b'X';
        let cases: Vec<(Vec<u8>, Invalid)> = vec![
            (vec![], Invalid::Truncated),
            (b"FOL".to_vec(), Invalid::Truncated),
            (bad_magic, Invalid::BadMagic),
            (good[..good.len() - 1].to_vec(), Invalid::Truncated),
            (trailing, Invalid::TrailingBytes),
            (raw(0, &[]), Invalid::NoPaths),
            (raw(u32::MAX, &wide(r"C:\a")), Invalid::TooManyPaths),
            (raw(1, &[]), Invalid::BadPath),
            (raw(1, &wide("a.pdf")), Invalid::BadPath),
            (raw(1, &wide("C:\\a\0")), Invalid::BadPath),
            (raw(2, &wide(r"C:\a")), Invalid::Truncated),
            (vec![0; MAX_BYTES + 1], Invalid::TooLarge),
        ];
        for (bytes, expected) in cases {
            assert_eq!(decode(&bytes), Err(expected), "{:?}", &bytes[..bytes.len().min(16)]);
        }
    }

    #[test]
    fn a_path_length_beyond_the_limit_is_refused_before_it_is_read() {
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(decode(&bytes), Err(Invalid::BadPath));
    }
}
