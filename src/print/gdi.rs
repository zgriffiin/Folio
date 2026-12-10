//! A print job on a Windows printer through GDI.

use super::devmode::DevMode;
use super::{NotStarted, Paper, Printer, fit, landscape};
use crate::doc::PageRef;
use crate::engine::Library;
use pdfium_render::prelude::PdfPage;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Foundation::{ERROR_CANCELLED, GetLastError};
use windows_sys::Win32::Graphics::Gdi::{
    CreateDCW, DeleteDC, GetDeviceCaps, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY, PHYSICALHEIGHT, PHYSICALOFFSETX,
    PHYSICALOFFSETY, PHYSICALWIDTH, POSTSCRIPT_PASSTHROUGH, QUERYESCSUPPORT, ResetDCW, SP_USERABORT, SetViewportOrgEx,
    VERTRES,
};
use windows_sys::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, ExtEscape, StartDocW, StartPage};

// PDFium's values from fpdfview.h; pdfium-render does not export them.
/// Draw annotations, as on screen.
const FPDF_ANNOT: i32 = 0x01;
/// Draw for printing: PDFium uses the print appearance of annotations and form fields.
const FPDF_PRINTING: i32 = 0x800;
const FPDF_PRINTMODE_EMF: i32 = 0;
const FPDF_PRINTMODE_POSTSCRIPT3: i32 = 3;

/// A print job on a Windows printer through GDI. PDFium draws each page onto the printer as
/// vectors. The device context, and the job when it did not finish, end when it is dropped.
pub struct GdiPrinter {
    dc: HDC,
    devmode: DevMode,
    /// A file to print into instead of the printer, as `DOCINFOW.lpszOutput` takes it.
    output: Option<Vec<u16>>,
    started: bool,
    /// The paper orientation the device context has now; `None` until a page sets it.
    landscape: Option<bool>,
}

// SAFETY: the device context and the settings are owned by this value alone and used by one
// thread at a time: the dialog makes them and the job starts on the window's thread, and then
// the worker thread takes them over. GDI printer device contexts may be used from any thread.
unsafe impl Send for GdiPrinter {}

impl GdiPrinter {
    /// A job on the printer that `dc` is a device context of. `devmode` holds its settings, and
    /// the driver prints a single copy: when Folio prints several, it repeats the pages.
    pub(super) fn new(dc: HDC, devmode: DevMode, output: Option<Vec<u16>>) -> Self {
        Self {
            dc,
            devmode,
            output,
            started: false,
            landscape: None,
        }
    }

    /// Opens a printer by name with its default settings, printing into `output` when that is
    /// given. For tests and scripted printing; the app asks with `WindowsDialog`.
    pub fn named(name: &str, output: Option<&Path>) -> Result<Self, String> {
        let wide = |text: &std::ffi::OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
        let device = wide(name.as_ref());
        // SAFETY: `device` is a null-terminated wide string that lives through the call; no
        // settings are passed, so the driver uses its defaults.
        let dc = unsafe { CreateDCW(std::ptr::null(), device.as_ptr(), std::ptr::null(), std::ptr::null()) };
        if dc.is_null() {
            return Err(format!("The printer \"{name}\" was not found."));
        }
        Ok(Self::new(dc, DevMode::blank(), output.map(|p| wide(p.as_os_str()))))
    }

    /// Gives the device context the settings. Only between pages.
    fn reset(&mut self) -> Result<(), String> {
        // SAFETY: `dc` is a live printer device context, and `devmode` points to a DEVMODEW
        // with its driver data, which this value owns alone.
        let reset = unsafe { ResetDCW(self.dc, self.devmode.as_ptr()) };
        if reset.is_null() {
            return Err("The printer did not take its settings.".into());
        }
        Ok(())
    }

    /// Turns the paper when a page needs the other orientation. Only between pages.
    fn orient(&mut self, wide: bool) -> Result<(), String> {
        if self.landscape == Some(wide) {
            return Ok(());
        }
        self.devmode.set_landscape(wide);
        self.reset()
            .map_err(|_| "The printer could not turn the paper.".to_string())?;
        self.landscape = Some(wide);
        Ok(())
    }

    fn paper(&self) -> Paper {
        // SAFETY: `dc` is a live printer device context owned by this value.
        let cap = |index: u32| unsafe { GetDeviceCaps(self.dc, index as i32) };
        Paper {
            width: cap(PHYSICALWIDTH),
            height: cap(PHYSICALHEIGHT),
            offset_x: cap(PHYSICALOFFSETX),
            offset_y: cap(PHYSICALOFFSETY),
            printable_width: cap(HORZRES),
            printable_height: cap(VERTRES),
            dpi_x: cap(LOGPIXELSX),
            dpi_y: cap(LOGPIXELSY),
        }
    }

    /// Prints one page, with `turns` extra clockwise quarter turns, fitted to the paper.
    fn print_page(&mut self, library: &Library, pdf_page: &PdfPage<'_>, turns: u8) -> Result<(), String> {
        let size = crate::engine::PageSize {
            width: pdf_page.width().value,
            height: pdf_page.height().value,
        }
        .turned(turns);
        self.orient(landscape(size))?;
        // SAFETY: `dc` is a live printer device context with a started job.
        if unsafe { StartPage(self.dc) } <= 0 {
            return Err("The printer stopped taking pages.".into());
        }
        let at = fit(size, &self.paper());
        let handle = library.bindings().get_handle_from_page(pdf_page);
        // PDFium draws some pages (with image masks or see-through parts) as a picture the size
        // of the page, and puts that picture at the origin, whatever position it is given. So
        // the origin is moved to where the page goes, and the page is drawn at the origin.
        // SAFETY: `dc` is inside a started page; `handle` is the page `pdf_page` holds, alive
        // through the call. PDFium runs on this (the worker) thread only.
        unsafe {
            SetViewportOrgEx(self.dc, at.x, at.y, std::ptr::null_mut());
            library.bindings().FPDF_RenderPage(
                windows::Win32::Graphics::Gdi::HDC(self.dc),
                handle,
                0,
                0,
                at.width,
                at.height,
                i32::from(turns % 4),
                FPDF_ANNOT | FPDF_PRINTING,
            );
            SetViewportOrgEx(self.dc, 0, 0, std::ptr::null_mut());
        }
        // SAFETY: as for StartPage.
        if unsafe { EndPage(self.dc) } <= 0 {
            return Err("The printer stopped taking pages.".into());
        }
        Ok(())
    }

    /// True when the driver takes PostScript, as Chromium checks it.
    fn is_postscript(&self) -> bool {
        let escape = POSTSCRIPT_PASSTHROUGH as i32;
        // SAFETY: QUERYESCSUPPORT reads one i32, the escape asked about, and writes nothing.
        let supported = unsafe {
            ExtEscape(
                self.dc,
                QUERYESCSUPPORT as i32,
                size_of::<i32>() as i32,
                (&raw const escape).cast(),
                0,
                std::ptr::null_mut(),
            )
        };
        supported > 0
    }
}

impl Printer for GdiPrinter {
    fn begin(&mut self, name: &str) -> Result<(), NotStarted> {
        // The dialog's device context may carry the copies the user asked for. Settings for one
        // copy go in before the job starts, so a driver that makes copies does not repeat Folio's.
        self.reset().map_err(NotStarted::Failed)?;
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let info = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: name.as_ptr(),
            lpszOutput: self.output.as_ref().map_or(std::ptr::null(), |o| o.as_ptr()),
            ..Default::default()
        };
        // SAFETY: `info` and the strings it points to live through the call.
        let job = unsafe { StartDocW(self.dc, &raw const info) };
        if job <= 0 {
            // SAFETY: takes no arguments; read at once, before another call changes it.
            let error = unsafe { GetLastError() };
            return Err(if job == SP_USERABORT || error == ERROR_CANCELLED {
                NotStarted::Cancelled
            } else {
                NotStarted::Failed("The printer did not accept the job.".into())
            });
        }
        self.started = true;
        Ok(())
    }

    fn prepare(&mut self, library: &Library) {
        let mode = if self.is_postscript() {
            FPDF_PRINTMODE_POSTSCRIPT3
        } else {
            FPDF_PRINTMODE_EMF
        };
        // SAFETY: sets a PDFium option; PDFium is used on this (the worker) thread only.
        unsafe { library.bindings().FPDF_SetPrintMode(mode) };
    }

    fn page(&mut self, library: &Library, page: PageRef) -> Result<(), String> {
        library.with_print_page(page, |pdf_page| self.print_page(library, pdf_page, page.turns))?
    }

    fn finish(&mut self) -> Result<(), String> {
        self.started = false;
        // SAFETY: `dc` is a live printer device context with a started job.
        if unsafe { EndDoc(self.dc) } <= 0 {
            // The job is still open; drop what the printer got.
            // SAFETY: as for EndDoc.
            unsafe { AbortDoc(self.dc) };
            return Err("The printer did not finish the job.".into());
        }
        Ok(())
    }

    fn abort(&mut self) {
        if std::mem::take(&mut self.started) {
            // SAFETY: `dc` is a live printer device context with a started job.
            unsafe { AbortDoc(self.dc) };
        }
    }
}

impl Drop for GdiPrinter {
    fn drop(&mut self) {
        self.abort();
        // SAFETY: this value owns `dc` and deletes it once, here.
        unsafe { DeleteDC(self.dc) };
    }
}
