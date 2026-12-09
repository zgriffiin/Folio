//! PDFium access: loading source PDFs, rendering pages, and building the saved PDF.
//!
//! [`Library`] is synchronous and owns every loaded PDF. The app runs it on one worker
//! thread (see `worker.rs`), so the UI never waits for PDFium.

mod text;

use crate::doc::{PageRef, SourceId};
use pdfium_render::prelude::*;
use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Page size in points (1/72 inch), as the page is shown before any extra rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

impl PageSize {
    /// The size after `turns` extra clockwise quarter turns.
    pub fn turned(self, turns: u8) -> Self {
        if turns % 2 == 1 {
            Self {
                width: self.height,
                height: self.width,
            }
        } else {
            self
        }
    }
}

/// The longest side of a render, in pixels. The page shape comes from an untrusted PDF, so a
/// thin page could otherwise ask for a bitmap of gigabytes. Also the largest GPU texture
/// side that is common.
pub(crate) const MAX_RENDER_SIDE: u32 = 16384;

/// A rendered page as RGBA pixels.
pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// A loaded source PDF.
pub struct Opened {
    pub id: SourceId,
    pub sizes: Vec<PageSize>,
}

static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();

/// Folders searched for pdfium.dll: next to the program, then (in development builds)
/// the copy that scripts/get-pdfium.ps1 fetched.
fn library_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        dirs.push(dir);
    }
    if cfg!(debug_assertions) {
        dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("deps/pdfium/bin"));
    }
    dirs
}

fn pdfium() -> Result<&'static Pdfium, String> {
    PDFIUM
        .get_or_init(|| {
            let found = library_dirs()
                .into_iter()
                .map(|dir| Pdfium::pdfium_platform_library_name_at_path(&dir))
                .find(|path| path.exists())
                .ok_or("pdfium.dll was not found next to Folio.")?;
            let bindings =
                Pdfium::bind_to_library(&found).map_err(|e| format!("Could not load {}: {e}", found.display()))?;
            Ok(Pdfium::new(bindings))
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn describe(error: &PdfiumError) -> String {
    match error {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            "This PDF is password protected. Password-protected files are not supported yet.".into()
        }
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError) => {
            "This file is not a valid PDF, or it is damaged.".into()
        }
        other => format!("PDFium error: {other:?}"),
    }
}

fn quarter_turns(rotation: PdfPageRenderRotation) -> u8 {
    match rotation {
        PdfPageRenderRotation::None => 0,
        PdfPageRenderRotation::Degrees90 => 1,
        PdfPageRenderRotation::Degrees180 => 2,
        PdfPageRenderRotation::Degrees270 => 3,
    }
}

fn rotation(turns: u8) -> PdfPageRenderRotation {
    match turns % 4 {
        1 => PdfPageRenderRotation::Degrees90,
        2 => PdfPageRenderRotation::Degrees180,
        3 => PdfPageRenderRotation::Degrees270,
        _ => PdfPageRenderRotation::None,
    }
}

/// All loaded source PDFs.
pub struct Library {
    pdfium: &'static Pdfium,
    docs: HashMap<SourceId, PdfDocument<'static>>,
    next_id: SourceId,
}

impl Library {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            pdfium: pdfium()?,
            docs: HashMap::new(),
            next_id: 1,
        })
    }

    /// Loads a PDF from a file. The file is read into memory, so it is not locked and can be
    /// saved over.
    pub fn open(&mut self, path: &Path) -> Result<Opened, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("Could not read the file: {e}"))?;
        self.open_bytes(bytes)
    }

    pub fn open_bytes(&mut self, bytes: Vec<u8>) -> Result<Opened, String> {
        let doc = self
            .pdfium
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(|e| describe(&e))?;
        let sizes = doc
            .pages()
            .page_sizes()
            .map_err(|e| describe(&e))?
            .iter()
            .map(|r| PageSize {
                width: r.width().value,
                height: r.height().value,
            })
            .collect();
        let id = self.next_id;
        self.next_id += 1;
        self.docs.insert(id, doc);
        Ok(Opened { id, sizes })
    }

    pub fn close(&mut self, id: SourceId) {
        self.docs.remove(&id);
    }

    fn source(&self, id: SourceId) -> Result<&PdfDocument<'static>, String> {
        self.docs
            .get(&id)
            .ok_or_else(|| "The source PDF is no longer loaded.".to_string())
    }

    /// Renders a page at the given pixel width, with its extra rotation applied.
    pub fn render(&self, page: PageRef, width: u32) -> Result<Bitmap, String> {
        let page_index = PdfPageIndex::try_from(page.index).map_err(|_| "Page index is too large.")?;
        let pdf_page = self
            .source(page.source)?
            .pages()
            .get(page_index)
            .map_err(|e| describe(&e))?;
        let size = PageSize {
            width: pdf_page.width().value,
            height: pdf_page.height().value,
        }
        .turned(page.turns);
        let width = width.max(1);
        let height = ((width as f32) * size.height / size.width).round().max(1.0) as u32;
        if width.max(height) > MAX_RENDER_SIDE {
            return Err("The page is too thin or too wide to draw.".into());
        }
        // PDFium sizes the bitmap before rotating, so it is given the unrotated size.
        let (w, h) = if page.turns % 2 == 1 {
            (height, width)
        } else {
            (width, height)
        };
        let config = PdfRenderConfig::new()
            .set_target_size(w as Pixels, h as Pixels)
            .rotate(rotation(page.turns), true)
            .render_form_data(true)
            .render_annotations(true);
        let bitmap = pdf_page.render_with_config(&config).map_err(|e| describe(&e))?;
        Ok(Bitmap {
            width: bitmap.width() as usize,
            height: bitmap.height() as usize,
            rgba: bitmap.as_rgba_bytes(),
        })
    }

    /// Builds a new PDF from the page list and returns its bytes.
    pub fn build(&self, pages: &[PageRef]) -> Result<Vec<u8>, String> {
        let mut out = self.pdfium.create_new_pdf().map_err(|e| describe(&e))?;
        for run in runs(pages) {
            let first = run[0];
            let start = PdfPageIndex::try_from(first.index).map_err(|_| "Page index is too large.")?;
            let end = start + (run.len() as PdfPageIndex - 1);
            let at = out.pages().len();
            out.pages_mut()
                .copy_page_range_from_document(self.source(first.source)?, start..=end, at)
                .map_err(|e| describe(&e))?;
        }
        for (i, page) in pages.iter().enumerate().filter(|(_, p)| p.turns != 0) {
            let mut pdf_page = out.pages().get(i as PdfPageIndex).map_err(|e| describe(&e))?;
            let own = pdf_page.rotation().map_err(|e| describe(&e))?;
            pdf_page.set_rotation(rotation(quarter_turns(own) + page.turns));
        }
        out.save_to_bytes().map_err(|e| describe(&e))
    }

    /// Makes a PDF of blank pages with the given sizes.
    pub fn blank_pdf(&self, sizes: &[PageSize]) -> Result<Vec<u8>, String> {
        let mut out = self.pdfium.create_new_pdf().map_err(|e| describe(&e))?;
        for size in sizes {
            let paper = PdfPagePaperSize::new_custom(PdfPoints::new(size.width), PdfPoints::new(size.height));
            out.pages_mut().create_page_at_end(paper).map_err(|e| describe(&e))?;
        }
        out.save_to_bytes().map_err(|e| describe(&e))
    }

    /// Builds the PDF and writes it to `path` without ever leaving a half-written file there.
    pub fn save(&self, pages: &[PageRef], path: &Path) -> Result<(), String> {
        let bytes = self.build(pages)?;
        write_atomically(path, &bytes).map_err(|e| format!("Could not save {}: {e}", path.display()))
    }
}

/// Splits the page list into runs of consecutive pages from the same source, so each run is
/// one PDFium import.
fn runs(pages: &[PageRef]) -> Vec<&[PageRef]> {
    let mut result = Vec::new();
    let mut start = 0;
    for i in 1..=pages.len() {
        let breaks =
            i == pages.len() || pages[i].source != pages[i - 1].source || pages[i].index != pages[i - 1].index + 1;
        if breaks {
            result.push(&pages[start..i]);
            start = i;
        }
    }
    result
}

/// Writes to a new temporary file in the same folder, flushes it to disk, then replaces the
/// target with it.
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let (temp, mut file) = create_temp(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    let Err(error) = replace(path, &temp) else {
        return Ok(());
    };
    if !path.exists() {
        // A failed replace may have moved the target away; the temporary file may be the only
        // copy, so it stays.
        let message = format!("{error} The saved document is in {}", temp.display());
        return Err(io::Error::new(error.kind(), message));
    }
    let _ = std::fs::remove_file(&temp);
    Err(error)
}

/// Creates a temporary file in the folder of `path`. Its name is short and does not depend on
/// the target's name, so it fits wherever the target fits. Creation is exclusive, so a file
/// that someone placed at the name is never written through or deleted; the next name is
/// tried instead. No one else can open the file while it is written.
fn create_temp(path: &Path) -> io::Result<(PathBuf, std::fs::File)> {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = path.parent().unwrap_or(Path::new(""));
    for n in 0..100 {
        let temp = dir.join(format!(".folio-{}-{n}.tmp", std::process::id()));
        // `replace` moves the old version to the backup name, so that name must be free too.
        if std::fs::symlink_metadata(temp.with_extension("old")).is_ok() {
            continue;
        }
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&temp);
        match file {
            Ok(file) => return Ok((temp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free temporary file name",
    ))
}

/// Moves `temp` over `target`. An existing target is replaced with `ReplaceFileW`, which keeps
/// the target's permissions and alternate data streams, such as Windows' "downloaded from the
/// internet" mark, so other PDF readers still treat the file with care.
/// Permissions or streams that cannot be carried over do not stop the save; the file then
/// gets the folder's permissions, as a plain rename would give it.
///
/// The old version is moved to a backup name first, so it is never deleted before the new
/// file is in place: on most failures both files keep their names.
fn replace(target: &Path, temp: &Path) -> io::Result<()> {
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_SYMLINK_NOT_SUPPORTED, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        REPLACEFILE_IGNORE_ACL_ERRORS, REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
    };

    let backup = temp.with_extension("old");
    let (target_w, temp_w, backup_w) = (verbatim(target)?, verbatim(temp)?, verbatim(&backup)?);
    // SAFETY: the three names are NUL-terminated UTF-16 strings that live until the call
    // returns, and the exclude and reserved arguments are null.
    let replaced = unsafe {
        ReplaceFileW(
            target_w.as_ptr(),
            temp_w.as_ptr(),
            backup_w.as_ptr(),
            REPLACEFILE_IGNORE_MERGE_ERRORS | REPLACEFILE_IGNORE_ACL_ERRORS,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if replaced != 0 {
        // The backup is the version the user just saved over.
        let _ = std::fs::remove_file(&backup);
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error().and_then(|code| u32::try_from(code).ok()) {
        // There is no file to replace yet, or the target is a link, which a rename replaces
        // as before.
        Some(ERROR_FILE_NOT_FOUND | ERROR_SYMLINK_NOT_SUPPORTED) => std::fs::rename(temp, target),
        // The old version was moved to the backup name, but the new file was not moved in.
        Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2) => finish_or_restore(target, temp, &backup, error),
        // Any other failure leaves both files under their own names.
        _ => Err(error),
    }
}

/// Moves the new file in after a half-done replace, or else moves the old version back.
fn finish_or_restore(target: &Path, temp: &Path, backup: &Path, error: io::Error) -> io::Result<()> {
    if std::fs::rename(temp, target).is_ok() {
        let _ = std::fs::remove_file(backup);
        return Ok(());
    }
    if std::fs::rename(backup, target).is_err() {
        let message = format!("{error} The original file is in {}", backup.display());
        return Err(io::Error::new(error.kind(), message));
    }
    Err(error)
}

/// `path` as an absolute, NUL-terminated `\\?\` path, so a Windows call accepts it beyond 260
/// characters, as the standard library's own file calls do.
fn verbatim(path: &Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Prefix};

    let absolute = std::path::absolute(path)?;
    let wide: Vec<u16> = absolute.as_os_str().encode_wide().collect();
    // `\\server\share\…` becomes `\\?\UNC\server\share\…`; `C:\…` becomes `\\?\C:\…`.
    let (prefix, skip) = match absolute.components().next() {
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)) => (r"\\?\", 0),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..)) => (r"\\?\UNC", 1),
        _ => ("", 0),
    };
    Ok(prefix
        .encode_utf16()
        .chain(wide[skip..].iter().copied())
        .chain([0])
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_paths_keep_drive_and_network_paths_apart() {
        let cases = [
            (r"C:\docs\a.pdf", r"\\?\C:\docs\a.pdf"),
            (r"C:\docs\..\a.pdf", r"\\?\C:\a.pdf"),
            (r"\\server\share\a.pdf", r"\\?\UNC\server\share\a.pdf"),
            (r"\\?\C:\docs\a.pdf", r"\\?\C:\docs\a.pdf"),
        ];
        for (path, expected) in cases {
            let wide = verbatim(Path::new(path)).unwrap();
            assert_eq!(String::from_utf16(&wide).unwrap(), format!("{expected}\0"), "{path}");
        }
    }
}
