//! The Windows print dialog. Its `unsafe` code, and that of the print job (`gdi.rs`) and the
//! printer settings (`devmode.rs`), is all of Folio's printing `unsafe` code.

use super::devmode::Owned;
use super::gdi::GdiPrinter;
use super::{Choice, Dialog, Request, Which};
use windows_sys::Win32::Foundation::S_OK;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::UI::Controls::Dialogs::{
    PD_ALLPAGES, PD_COLLATE, PD_NOCURRENTPAGE, PD_NOSELECTION, PD_PAGENUMS, PD_PRINTTOFILE, PD_RESULT_PRINT,
    PD_RETURNDC, PD_SELECTION, PRINTDLGEXW, PRINTPAGERANGE, START_PAGE_GENERAL,
};
use windows_sys::core::HRESULT;

/// The most page ranges the dialog accepts, such as `1-3, 7`.
const MAX_RANGES: usize = 64;

/// The standard Windows print dialog (`PrintDlgExW`).
#[derive(Default)]
pub struct WindowsDialog;

impl Dialog for WindowsDialog {
    fn ask(&mut self, request: &Request) -> Result<Option<Choice>, String> {
        let mut ranges = [PRINTPAGERANGE::default(); MAX_RANGES];
        // No PD_USEDEVMODECOPIESANDCOLLATE: with it, the Copies box is off for a driver that
        // cannot make copies, and `nCopies` is always 1. Without it, the dialog returns the
        // copies and the collate choice in `nCopies` and `PD_COLLATE`.
        let mut flags = PD_ALLPAGES | PD_RETURNDC | PD_NOCURRENTPAGE;
        if !request.has_selection {
            flags |= PD_NOSELECTION;
        }
        let mut dialog = PRINTDLGEXW {
            lStructSize: size_of::<PRINTDLGEXW>() as u32,
            // An HWND is a pointer-sized handle; 0 gives null, which the dialog refuses.
            hwndOwner: std::ptr::with_exposed_provenance_mut(request.owner as usize),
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
        let owned = Owned {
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
        choice(&dialog, &ranges, owned).map(Some)
    }
}

/// What the user chose in a confirmed dialog, and the printer for the job.
fn choice(dialog: &PRINTDLGEXW, ranges: &[PRINTPAGERANGE], mut owned: Owned) -> Result<Choice, String> {
    let mut devmode = owned.devmode()?;
    let copies = split_copies(devmode.copies(), dialog.nCopies, dialog.Flags & PD_COLLATE != 0);
    if !copies.by_driver {
        devmode.one_copy();
    }
    let printer = GdiPrinter::new(owned.take_dc()?, devmode, output(dialog.Flags));
    Ok(Choice {
        which: chosen(dialog, ranges),
        copies: copies.count,
        collate: copies.collate,
        printer: Box::new(printer),
    })
}

/// Where the job goes, as `DOCINFOW.lpszOutput` takes it: with "Print to file" chosen, the
/// `FILE:` port, which asks for the file name; otherwise `None`, the printer itself.
pub(super) fn output(flags: u32) -> Option<Vec<u16>> {
    (flags & PD_PRINTTOFILE != 0).then(|| "FILE:".encode_utf16().chain([0]).collect())
}

/// Who makes the copies, and how Folio makes them when it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Copies {
    pub by_driver: bool,
    /// The copies Folio prints itself, at least 1.
    pub count: u32,
    pub collate: bool,
}

/// A driver that makes copies has them in its settings (`devmode_copies`), and then Folio prints
/// once. Otherwise the settings ask for one copy, and Folio repeats the pages itself, as many
/// times as the dialog's Copies box (`dialog_copies`) says. The copies are never made twice.
pub(super) fn split_copies(devmode_copies: i16, dialog_copies: u32, collate: bool) -> Copies {
    let by_driver = devmode_copies > 1;
    Copies {
        by_driver,
        count: if by_driver { 1 } else { dialog_copies.max(1) },
        collate: !by_driver && collate,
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
