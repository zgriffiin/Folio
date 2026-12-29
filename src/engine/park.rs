//! Keeping copies that only undo can reach on disk, not in memory.
//!
//! Each filled-in field or added signature makes a whole copy of the PDF, and undo keeps every
//! copy, so a large form could take gigabytes. A parked copy is written to a temporary file and
//! unloaded; it is loaded again when anything needs it. Windows deletes the file when it is
//! closed, also when Folio ends unexpectedly. Only a power cut or a Windows crash leaves one
//! behind, and the next start of Folio deletes it, so what the user typed does not stay. Only
//! such copies are parked: a PDF the user opened stays loaded, so it never waits to be read.

use super::{Library, Loaded};
use crate::doc::SourceId;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

impl Library {
    /// Writes source `id`, a copy made by a change, to a temporary file and unloads it. A
    /// source that cannot be written, or read back, stays loaded.
    pub fn park(&mut self, id: SourceId) {
        let Some(loaded) = self.docs.get(&id).filter(|_| self.copies.contains(&id)) else {
            return;
        };
        let written = loaded.added_to;
        // The copy as PDFium has it now, with the looks of filled-in fields it made.
        let Ok(bytes) = self.current_bytes(id) else { return };
        let Ok(file) = parked_file(id, &bytes) else { return };
        // The bytes it was loaded from can be loaded again.
        if written && self.pdfium.load_pdf_from_byte_slice(&bytes, None).is_err() {
            return;
        }
        self.docs.remove(&id);
        self.print_copies.get_mut().remove(&id);
        self.parked.insert(id, file);
    }

    /// Loads the parked sources among `ids` again. One that cannot be read stays parked, so a
    /// later try can still load it.
    pub fn wake(&mut self, ids: impl IntoIterator<Item = SourceId>) {
        for id in ids {
            let Some(mut file) = self.parked.remove(&id) else {
                continue;
            };
            match self.load_parked(&mut file) {
                Ok(loaded) => {
                    self.docs.insert(id, loaded);
                }
                Err(_) => {
                    self.parked.insert(id, file);
                }
            }
        }
    }

    /// Whether source `id` is parked.
    pub fn is_parked(&self, id: SourceId) -> bool {
        self.parked.contains_key(&id)
    }

    fn load_parked(&self, file: &mut File) -> Result<Loaded, String> {
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(0))
            .and_then(|_| file.read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        self.load(bytes)
    }
}

/// Starts `sweep_left_behind` once per run of Folio, when its first library starts, on a thread
/// of its own: a temporary folder with many files must not delay the start or drawing.
pub(super) fn sweep_once() {
    static SWEPT: std::sync::Once = std::sync::Once::new();
    SWEPT.call_once(|| {
        std::thread::spawn(|| sweep_left_behind(&std::env::temp_dir()));
    });
}

/// Deletes the files of parked copies that Folios left behind when Windows itself stopped, as in
/// a power cut. The files of running Folios are open, and only for them, so they stay.
fn sweep_left_behind(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        if entry.file_name().to_str().is_some_and(is_parked_name) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether `name` is the name `parked_file` gives: `folio-undo-<pid>-<source>-<n>.tmp`.
fn is_parked_name(name: &str) -> bool {
    let Some(numbers) = name.strip_prefix(PREFIX).and_then(|n| n.strip_suffix(".tmp")) else {
        return false;
    };
    let numbers: Vec<&str> = numbers.split('-').collect();
    numbers.len() == 3
        && numbers
            .iter()
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

const PREFIX: &str = "folio-undo-";

/// A new temporary file holding `bytes`, which only this process can open, and which Windows
/// deletes when it is closed. Windows keeps it in memory while memory is free.
fn parked_file(id: SourceId, bytes: &[u8]) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_DELETE_ON_CLOSE};
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    for n in 0..100 {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .attributes(FILE_ATTRIBUTE_TEMPORARY)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(dir.join(format!("{PREFIX}{pid}-{id}-{n}.tmp")));
        match file {
            Ok(mut file) => {
                file.write_all(bytes)?;
                return Ok(file);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free temporary file name",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    /// Files a Folio left behind go; the file of a running Folio and other files stay.
    #[test]
    fn only_left_behind_parked_files_are_swept() {
        let dir = std::env::temp_dir().join(format!("folio-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let names = [
            "folio-undo-7-2-0.tmp",
            "folio-undo-8-2-0.tmp",
            "folio-undo-7-2.tmp",
            "folio-undo-a-2-0.tmp",
            "folio-7-2-0.tmp",
            "notes.tmp",
        ];
        for name in names {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let open = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(dir.join(names[1]))
            .unwrap();

        sweep_left_behind(&dir);
        let kept = |name: &str| dir.join(name).exists();
        assert!(!kept(names[0]), "left behind");
        assert!(names[1..].iter().all(|name| kept(name)), "open, or not a parked file");
        drop(open);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
