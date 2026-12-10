//! PDFium access: loading source PDFs, rendering pages, and building the saved PDF.
//!
//! [`Library`] is synchronous and owns every loaded PDF. The app runs it on one worker
//! thread (see `worker.rs`), so the UI never waits for PDFium.

mod text;

use crate::doc::{PageRef, SourceId};
use crate::fsutil::write_atomically;
use pdfium_render::prelude::*;
use std::collections::HashMap;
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

    /// Loads a page of a source PDF.
    pub(crate) fn pdf_page(&self, page: PageRef) -> Result<PdfPage<'_>, String> {
        let page_index = PdfPageIndex::try_from(page.index).map_err(|_| "Page index is too large.")?;
        self.source(page.source)?
            .pages()
            .get(page_index)
            .map_err(|e| describe(&e))
    }

    /// Calls `print` with the page to print. PDFium's printing leaves out form fields, which
    /// the screen shows, so a page with form fields is printed from a copy in a new PDF, with
    /// the fields drawn into the page as they print. The source PDF is not changed.
    pub(crate) fn with_print_page<R>(&self, page: PageRef, print: impl FnOnce(&PdfPage<'_>) -> R) -> Result<R, String> {
        let pdf_page = self.pdf_page(page)?;
        let has_fields = pdf_page
            .annotations()
            .iter()
            .any(|a| a.annotation_type() == PdfPageAnnotationType::Widget);
        if !has_fields {
            return Ok(print(&pdf_page));
        }
        drop(pdf_page);
        let index = PdfPageIndex::try_from(page.index).map_err(|_| "Page index is too large.")?;
        let mut copy = self.pdfium.create_new_pdf().map_err(|e| describe(&e))?;
        copy.pages_mut()
            .copy_page_from_document(self.source(page.source)?, index, 0)
            .map_err(|e| describe(&e))?;
        let mut copied = copy.pages().get(0).map_err(|e| describe(&e))?;
        copied.flatten().map_err(|e| describe(&e))?;
        Ok(print(&copied))
    }

    /// PDFium's own functions, for printing (`print/win.rs`).
    pub(crate) fn bindings(&self) -> &'static dyn PdfiumLibraryBindings {
        self.pdfium.bindings()
    }

    /// Renders a page at the given pixel width, with its extra rotation applied.
    pub fn render(&self, page: PageRef, width: u32) -> Result<Bitmap, String> {
        let pdf_page = self.pdf_page(page)?;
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
