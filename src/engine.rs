//! PDFium access: loading source PDFs, rendering pages, and building the saved PDF.
//!
//! [`Library`] is synchronous and owns every loaded PDF. The app runs it on one worker
//! thread (see `worker.rs`), so the UI never waits for PDFium.

mod build;
pub mod form;
pub mod markup;
mod objects;
mod park;
mod print;
pub mod spots;
mod stamp;
mod text;

pub use form::{Change, Field, FieldKind, Fill, FillValue};
pub use markup::{MadeMarkup, Markup, MarkupChange, MarkupJob, MarkupKind, NewMarkup, Shape, Way};
pub use spots::{Spot, SpotKind, fit};
pub use stamp::Stamp;

use crate::doc::{PageRef, SourceId};
use crate::fsutil::write_marked;
use pdfium_render::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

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
    /// The PDF has form fields.
    pub form: bool,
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

fn page_sizes(doc: &PdfDocument<'_>) -> Result<Vec<PageSize>, String> {
    let sizes = doc.pages().page_sizes().map_err(|e| describe(&e))?;
    let size = |r: &PdfRect| PageSize {
        width: r.width().value,
        height: r.height().value,
    };
    Ok(sizes.iter().map(size).collect())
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

/// A loaded PDF, and the bytes that PDFium reads it from.
struct Loaded {
    /// Before `bytes`, so that it is dropped first: it reads from them.
    doc: PdfDocument<'static>,
    bytes: Arc<Vec<u8>>,
    /// PDFium has put something in the PDF that `bytes` do not have.
    added_to: bool,
}

/// All loaded source PDFs.
pub struct Library {
    pdfium: &'static Pdfium,
    docs: HashMap<SourceId, Loaded>,
    next_id: SourceId,
    /// Copies of source PDFs that a print job prints form pages from (`print.rs`).
    print_copies: RefCell<HashMap<SourceId, PdfDocument<'static>>>,
    /// Windows' "downloaded from the internet" mark of the file each source came from, which a
    /// file saved from its pages gets too.
    marks: HashMap<SourceId, Vec<u8>>,
    /// Sources that only undo can reach, kept in temporary files (`park.rs`).
    parked: HashMap<SourceId, std::fs::File>,
    /// Sources made by a change, the only ones that are parked.
    copies: std::collections::HashSet<SourceId>,
}

impl Library {
    pub fn new() -> Result<Self, String> {
        park::sweep_once();
        Ok(Self {
            pdfium: pdfium()?,
            docs: HashMap::new(),
            next_id: 1,
            print_copies: RefCell::default(),
            marks: HashMap::new(),
            parked: HashMap::new(),
            copies: std::collections::HashSet::new(),
        })
    }

    /// Loads a PDF from a file. The file is read into memory, so it is not locked and can be
    /// saved over.
    pub fn open(&mut self, path: &Path) -> Result<Opened, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("Could not read the file: {e}"))?;
        let opened = self.open_bytes(bytes)?;
        self.keep_mark(opened.id, path);
        Ok(opened)
    }

    /// Keeps the "downloaded from the internet" mark of `path`, the file source `id` came from.
    pub fn keep_mark(&mut self, id: SourceId, path: &Path) {
        if let Some(mark) = crate::fsutil::internet_mark(path) {
            self.marks.insert(id, mark);
        }
    }

    /// Gives source `to`, made from source `from`, the mark of `from`.
    fn pass_mark(&mut self, from: SourceId, to: SourceId) {
        if let Some(mark) = self.marks.get(&from).cloned() {
            self.marks.insert(to, mark);
        }
    }

    pub fn open_bytes(&mut self, bytes: Vec<u8>) -> Result<Opened, String> {
        let loaded = self.load(bytes)?;
        let sizes = page_sizes(&loaded.doc)?;
        let form = loaded.doc.form().is_some();
        let id = self.next_id;
        self.next_id += 1;
        self.docs.insert(id, loaded);
        Ok(Opened { id, sizes, form })
    }

    fn load(&self, bytes: Vec<u8>) -> Result<Loaded, String> {
        let bytes = Arc::new(bytes);
        // SAFETY: the bytes stay where they are and as they are for as long as an `Arc` holds them,
        // because nothing changes what is in it. `Loaded` holds one longer than its `doc`.
        let shared: &'static [u8] = unsafe { std::slice::from_raw_parts(bytes.as_ptr(), bytes.len()) };
        let doc = self
            .pdfium
            .load_pdf_from_byte_slice(shared, None)
            .map_err(|e| describe(&e))?;
        Ok(Loaded {
            doc,
            bytes,
            added_to: false,
        })
    }

    /// The bytes of source `id` as it is now.
    fn current_bytes(&self, id: SourceId) -> Result<Arc<Vec<u8>>, String> {
        match self.docs.get(&id) {
            Some(loaded) if !loaded.added_to => Ok(loaded.bytes.clone()),
            _ => self.source(id)?.save_to_bytes().map(Arc::new).map_err(|e| describe(&e)),
        }
    }

    /// The page sizes of source `id`.
    fn sizes(&self, id: SourceId) -> Result<Vec<PageSize>, String> {
        page_sizes(self.source(id)?)
    }

    pub fn close(&mut self, id: SourceId) {
        self.docs.remove(&id);
        self.print_copies.get_mut().remove(&id);
        self.marks.remove(&id);
        self.parked.remove(&id);
        self.copies.remove(&id);
    }

    fn source(&self, id: SourceId) -> Result<&PdfDocument<'static>, String> {
        self.docs
            .get(&id)
            .map(|loaded| &loaded.doc)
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
    /// When a page comes from a file downloaded from the internet, the new file gets that mark;
    /// of several, the strictest, the mark of a file saved over included.
    pub fn save(&self, pages: &[PageRef], path: &Path) -> Result<(), String> {
        let bytes = self.build(pages)?;
        let target = crate::fsutil::internet_mark(path);
        let marks = pages.iter().filter_map(|p| self.marks.get(&p.source));
        let mark = crate::fsutil::strictest(marks.chain(&target).map(Vec::as_slice));
        write_marked(path, &bytes, mark).map_err(|e| format!("Could not save {}: {e}", path.display()))
    }
}
