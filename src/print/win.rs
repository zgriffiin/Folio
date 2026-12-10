//! The Windows side of printing: the print dialog and the GDI print job. All of Folio's printing
//! `unsafe` code lives here.

use super::{Choice, Dialog, Paper, Printer, Request, Which, fit, landscape};
use crate::doc::PageRef;
use crate::engine::Library;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL, S_OK};
use windows_sys::Win32::Graphics::Gdi::{
    CreateDCW, DEVMODEW, DM_ORIENTATION, DMORIENT_LANDSCAPE, DMORIENT_PORTRAIT, DeleteDC, GetDeviceCaps, HDC, HORZRES,
    LOGPIXELSX, LOGPIXELSY, PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY, PHYSICALWIDTH, POSTSCRIPT_PASSTHROUGH,
    QUERYESCSUPPORT, ResetDCW, VERTRES,
};
use windows_sys::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, ExtEscape, StartDocW, StartPage};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows_sys::Win32::UI::Controls::Dialogs::{
    PD_ALLPAGES, PD_COLLATE, PD_NOCURRENTPAGE, PD_NOSELECTION, PD_PAGENUMS, PD_RESULT_PRINT, PD_RETURNDC, PD_SELECTION,
    PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGEXW, PRINTPAGERANGE, START_PAGE_GENERAL,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows_sys::core::HRESULT;

// PDFium's values from fpdfview.h; pdfium-render does not export them.
/// Draw annotations, as on screen.
const FPDF_ANNOT: i32 = 0x01;
/// Draw for printing: PDFium uses the print appearance of annotations and form fields.
const FPDF_PRINTING: i32 = 0x800;
const FPDF_PRINTMODE_EMF: i32 = 0;
const FPDF_PRINTMODE_POSTSCRIPT3: i32 = 3;

/// The most page ranges the dialog accepts, such as `1-3, 7`.
const MAX_RANGES: usize = 64;

/// The standard Windows print dialog (`PrintDlgExW`).
#[derive(Default)]
pub struct WindowsDialog;

impl Dialog for WindowsDialog {
    fn ask(&mut self, request: &Request) -> Result<Option<Choice>, String> {
        let mut ranges = [PRINTPAGERANGE::default(); MAX_RANGES];
        let mut flags = PD_ALLPAGES | PD_RETURNDC | PD_NOCURRENTPAGE | PD_USEDEVMODECOPIESANDCOLLATE;
        if !request.has_selection {
            flags |= PD_NOSELECTION;
        }
        let mut dialog = PRINTDLGEXW {
            lStructSize: size_of::<PRINTDLGEXW>() as u32,
            // SAFETY: takes no arguments; it returns null when this thread has no active window.
            hwndOwner: unsafe { GetActiveWindow() },
            Flags: flags,
            nMaxPageRanges: MAX_RANGES as u32,
            lpPageRanges: ranges.as_mut_ptr(),
            nMinPage: 1,
            nMaxPage: u32::try_from(request.pages).unwrap_or(u32::MAX).max(1),
            nCopies: 1,
            nStartPage: START_PAGE_GENERAL,
            ..Default::default()
        };
        let print_dlg_ex = print_dlg_ex()?;
        // SAFETY: `dialog` is fully set up with its true size, and `lpPageRanges` points to
        // `nMaxPageRanges` ranges that outlive the call. The dialog is modal and runs its own
        // message loop on this (the window's) thread, like the open and save dialogs.
        let result = unsafe { print_dlg_ex(&raw mut dialog) };
        // Owns what the dialog allocated from here on, so it is freed on every path.
        let mut owned = Owned {
            dc: dialog.hDC,
            devmode: dialog.hDevMode,
            devnames: dialog.hDevNames,
        };
        if result != S_OK {
            return Err(format!("The print dialog did not open (error {result:#x})."));
        }
        if dialog.dwResultAction != PD_RESULT_PRINT {
            return Ok(None);
        }
        let which = chosen(&dialog, &ranges);
        let devmode = owned.devmode()?;
        // With PD_USEDEVMODECOPIESANDCOLLATE, a driver that makes copies gets the count in the
        // DEVMODE and the dialog returns one copy for Folio; otherwise Folio repeats the pages.
        let driver_copies = devmode_fields(&devmode).is_some_and(|d| d.dmCopies > 1);
        let printer = GdiPrinter::new(owned.take_dc()?, devmode, None);
        Ok(Some(Choice {
            which,
            copies: if driver_copies { 1 } else { dialog.nCopies.max(1) },
            collate: dialog.Flags & PD_COLLATE != 0,
            printer: Box::new(printer),
        }))
    }
}

type PrintDlgEx = unsafe extern "system" fn(*mut PRINTDLGEXW) -> HRESULT;

/// `PrintDlgExW`, from comdlg32.dll loaded when the dialog first opens, so Folio does not load
/// that library at start-up. It stays loaded afterwards.
pub(super) fn print_dlg_ex() -> Result<PrintDlgEx, String> {
    let failed = || "The print dialog could not be loaded.".to_string();
    let name: Vec<u16> = "comdlg32.dll".encode_utf16().chain([0]).collect();
    // SAFETY: `name` is a null-terminated wide string; the library is looked up in System32 only.
    let module = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        return Err(failed());
    }
    // SAFETY: `module` is loaded and the name is a null-terminated ANSI string.
    let function = unsafe { GetProcAddress(module, c"PrintDlgExW".as_ptr().cast()) }.ok_or_else(failed)?;
    // SAFETY: comdlg32's PrintDlgExW has exactly this signature (commdlg.h).
    Ok(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, PrintDlgEx>(function) })
}

/// The pages the user chose in a confirmed dialog. The dialog checked the ranges' text and
/// their limits; Folio checks them again (`print::positions`).
fn chosen(dialog: &PRINTDLGEXW, ranges: &[PRINTPAGERANGE]) -> Which {
    if dialog.Flags & PD_SELECTION != 0 {
        Which::Selection
    } else if dialog.Flags & PD_PAGENUMS != 0 {
        let count = (dialog.nPageRanges as usize).min(ranges.len());
        Which::Ranges(ranges[..count].iter().map(|r| (r.nFromPage, r.nToPage)).collect())
    } else {
        Which::All
    }
}

/// What `PrintDlgExW` allocated: freed when dropped.
struct Owned {
    dc: HDC,
    devmode: HGLOBAL,
    devnames: HGLOBAL,
}

impl Owned {
    fn take_dc(&mut self) -> Result<HDC, String> {
        let dc = std::mem::replace(&mut self.dc, std::ptr::null_mut());
        if dc.is_null() {
            return Err("The printer could not be prepared.".into());
        }
        Ok(dc)
    }

    /// A copy of the printer settings, in 4-byte units so the copy is aligned like a DEVMODEW.
    fn devmode(&self) -> Result<Vec<u32>, String> {
        let missing = || "The printer settings could not be read.".to_string();
        if self.devmode.is_null() {
            return Err(missing());
        }
        // SAFETY: `devmode` is the movable memory that the dialog allocated for a DEVMODEW;
        // locking it gives its address until the unlock below.
        let locked = unsafe { GlobalLock(self.devmode) }.cast::<DEVMODEW>();
        if locked.is_null() {
            return Err(missing());
        }
        // SAFETY: the memory holds a DEVMODEW of `dmSize` bytes followed by `dmDriverExtra`
        // bytes of driver data, as the dialog wrote it; only those bytes are copied.
        let copy = unsafe {
            let size = usize::from((*locked).dmSize) + usize::from((*locked).dmDriverExtra);
            let mut copy = vec![0u32; size.div_ceil(4).max(size_of::<DEVMODEW>() / 4)];
            std::ptr::copy_nonoverlapping(locked.cast::<u8>(), copy.as_mut_ptr().cast::<u8>(), size);
            GlobalUnlock(self.devmode);
            copy
        };
        Ok(copy)
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: each handle is null or was allocated by the dialog for this caller, and is
        // freed once, here.
        unsafe {
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            for memory in [self.devmode, self.devnames] {
                if !memory.is_null() {
                    GlobalFree(memory);
                }
            }
        }
    }
}

/// The DEVMODEW at the start of a copy of the printer settings.
fn devmode_fields(devmode: &[u32]) -> Option<windows_sys::Win32::Graphics::Gdi::DEVMODEW_0_0> {
    if devmode.len() * 4 < size_of::<DEVMODEW>() {
        return None;
    }
    // SAFETY: the buffer is at least one DEVMODEW long and 4-byte aligned, which is enough
    // for a DEVMODEW; printer settings always use the printer part of the union.
    Some(unsafe { (*devmode.as_ptr().cast::<DEVMODEW>()).Anonymous1.Anonymous1 })
}

/// A print job on a Windows printer through GDI. PDFium draws each page onto the printer as
/// vectors. The device context, and the job when it did not finish, end when it is dropped.
pub struct GdiPrinter {
    dc: HDC,
    devmode: Vec<u32>,
    /// A file to print into instead of the printer, as `DOCINFOW.lpszOutput` takes it.
    output: Option<Vec<u16>>,
    started: bool,
    /// The paper orientation the device context has now; `None` until a page sets it.
    landscape: Option<bool>,
}

// SAFETY: the device context and the settings are owned by this value alone and used by one
// thread at a time: the dialog makes them on the window's thread, and the worker thread
// takes them over. GDI printer device contexts may be used from any thread.
unsafe impl Send for GdiPrinter {}

impl GdiPrinter {
    fn new(dc: HDC, devmode: Vec<u32>, output: Option<Vec<u16>>) -> Self {
        Self {
            dc,
            devmode,
            output,
            started: false,
            landscape: None,
        }
    }

    /// Opens a printer by name with its default settings, printing into `output` when that is
    /// given. For tests and scripted printing; the app asks with [`WindowsDialog`].
    pub fn named(name: &str, output: Option<&Path>) -> Result<Self, String> {
        let wide = |text: &std::ffi::OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
        let device = wide(name.as_ref());
        let mut devmode = vec![0u32; size_of::<DEVMODEW>().div_ceil(4)];
        // SAFETY: the buffer is one DEVMODEW long and aligned for it. Only the size and the
        // orientation are set; the driver keeps its defaults for the rest.
        unsafe {
            let fields = &mut *devmode.as_mut_ptr().cast::<DEVMODEW>();
            fields.dmSize = size_of::<DEVMODEW>() as u16;
        }
        // SAFETY: `device` is a null-terminated wide string that lives through the call; no
        // settings are passed, so the driver uses its defaults.
        let dc = unsafe { CreateDCW(std::ptr::null(), device.as_ptr(), std::ptr::null(), std::ptr::null()) };
        if dc.is_null() {
            return Err(format!("The printer \"{name}\" was not found."));
        }
        Ok(Self::new(dc, devmode, output.map(|p| wide(p.as_os_str()))))
    }

    /// Turns the paper when a page needs the other orientation. Only between pages.
    fn orient(&mut self, wide: bool) -> Result<(), String> {
        if self.landscape == Some(wide) {
            return Ok(());
        }
        // SAFETY: `devmode` holds at least one aligned DEVMODEW (see `devmode()` and `named`),
        // and this value owns it alone.
        let reset = unsafe {
            let fields = &mut *self.devmode.as_mut_ptr().cast::<DEVMODEW>();
            fields.dmFields |= DM_ORIENTATION;
            fields.Anonymous1.Anonymous1.dmOrientation =
                if wide { DMORIENT_LANDSCAPE } else { DMORIENT_PORTRAIT } as i16;
            ResetDCW(self.dc, self.devmode.as_ptr().cast::<DEVMODEW>())
        };
        if reset.is_null() {
            return Err("The printer could not turn the paper.".into());
        }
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
    fn start(&mut self, library: &Library, name: &str) -> Result<(), String> {
        let mode = if self.is_postscript() {
            FPDF_PRINTMODE_POSTSCRIPT3
        } else {
            FPDF_PRINTMODE_EMF
        };
        // SAFETY: sets a PDFium option; PDFium is used on this (the worker) thread only.
        unsafe { library.bindings().FPDF_SetPrintMode(mode) };
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let info = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: name.as_ptr(),
            lpszOutput: self.output.as_ref().map_or(std::ptr::null(), |o| o.as_ptr()),
            ..Default::default()
        };
        // SAFETY: `info` and the strings it points to live through the call.
        if unsafe { StartDocW(self.dc, &raw const info) } <= 0 {
            return Err("The printer did not accept the job.".into());
        }
        self.started = true;
        Ok(())
    }

    fn page(&mut self, library: &Library, page: PageRef) -> Result<(), String> {
        let pdf_page = library.pdf_page(page)?;
        let size = crate::engine::PageSize {
            width: pdf_page.width().value,
            height: pdf_page.height().value,
        }
        .turned(page.turns);
        self.orient(landscape(size))?;
        // SAFETY: `dc` is a live printer device context with a started job.
        if unsafe { StartPage(self.dc) } <= 0 {
            return Err("The printer stopped taking pages.".into());
        }
        let at = fit(size, &self.paper());
        let handle = library.bindings().get_handle_from_page(&pdf_page);
        // SAFETY: `handle` is the page loaded above, alive until `pdf_page` drops after this
        // call; `dc` is inside a started page. PDFium runs on this (the worker) thread only.
        unsafe {
            library.bindings().FPDF_RenderPage(
                windows::Win32::Graphics::Gdi::HDC(self.dc),
                handle,
                at.x,
                at.y,
                at.width,
                at.height,
                i32::from(page.turns % 4),
                FPDF_ANNOT | FPDF_PRINTING,
            );
        }
        // SAFETY: as for StartPage.
        if unsafe { EndPage(self.dc) } <= 0 {
            return Err("The printer stopped taking pages.".into());
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), String> {
        self.started = false;
        // SAFETY: `dc` is a live printer device context with a started job.
        if unsafe { EndDoc(self.dc) } <= 0 {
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
