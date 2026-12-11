//! Keeping copies that only undo can reach on disk, not in memory.
//!
//! Each filled-in field or added signature makes a whole copy of the PDF, and undo keeps every
//! copy, so a large form could take gigabytes. A parked copy is written to a temporary file and
//! unloaded; it is loaded again when anything needs it. Windows deletes the file when it is
//! closed, also when Folio ends unexpectedly, so what the user typed is not left behind.

use super::{Library, describe};
use crate::doc::SourceId;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};

impl Library {
    /// Writes source `id` to a temporary file and unloads it. A source that cannot be written
    /// stays loaded.
    pub fn park(&mut self, id: SourceId) {
        let Some(doc) = self.docs.get(&id) else { return };
        // The copy as PDFium has it now, with the looks of filled-in fields it made.
        let Ok(bytes) = doc.save_to_bytes() else { return };
        let Ok(file) = parked_file(id, &bytes) else { return };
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
                Ok(doc) => {
                    self.docs.insert(id, doc);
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

    fn load_parked(&self, file: &mut File) -> Result<pdfium_render::prelude::PdfDocument<'static>, String> {
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(0))
            .and_then(|_| file.read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        self.pdfium
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(|e| describe(&e))
    }
}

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
            .open(dir.join(format!("folio-{pid}-{id}-{n}.tmp")));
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
