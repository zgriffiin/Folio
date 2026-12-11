//! The printer settings (a DEVMODEW) and the memory that the print dialog allocated for them.

use std::mem::offset_of;
use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL};
use windows_sys::Win32::Graphics::Gdi::{
    DEVMODEW, DM_COLLATE, DM_COPIES, DM_ORIENTATION, DMCOLLATE_FALSE, DMORIENT_LANDSCAPE, DMORIENT_PORTRAIT, DeleteDC,
    HDC,
};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

/// A copy of printer settings: a DEVMODEW, then the driver's own data. It is kept in 4-byte
/// units, so it is aligned like a DEVMODEW, and always holds at least one whole DEVMODEW.
pub struct DevMode(Vec<u32>);

impl DevMode {
    /// Settings with only their size set; the driver keeps its defaults for the rest.
    pub fn blank() -> Self {
        let mut mode = Self(vec![0; size_of::<DEVMODEW>() / 4]);
        mode.fields_mut().dmSize = size_of::<DEVMODEW>() as u16;
        mode
    }

    /// Copies the settings out of `block`, the memory that holds them. `None` when the block is
    /// smaller than its settings say they are, so nothing is read beyond it.
    pub fn from_block(block: &[u8]) -> Option<Self> {
        let size_at = |at: usize| Some(usize::from(u16::from_ne_bytes(block.get(at..at + 2)?.try_into().ok()?)));
        let size = size_at(offset_of!(DEVMODEW, dmSize))? + size_at(offset_of!(DEVMODEW, dmDriverExtra))?;
        let bytes = block.get(..size)?;
        let mut words = vec![0u32; size.div_ceil(4).max(size_of::<DEVMODEW>() / 4)];
        for (word, chunk) in words.iter_mut().zip(bytes.chunks(4)) {
            let mut four = [0u8; 4];
            four[..chunk.len()].copy_from_slice(chunk);
            *word = u32::from_ne_bytes(four);
        }
        Some(Self(words))
    }

    fn fields(&self) -> &DEVMODEW {
        // SAFETY: `self.0` holds at least one DEVMODEW, aligned for it (see the type's
        // description); every bit pattern is valid for the integers and arrays in it.
        unsafe { &*self.0.as_ptr().cast::<DEVMODEW>() }
    }

    fn fields_mut(&mut self) -> &mut DEVMODEW {
        // SAFETY: as for `fields`; this value is borrowed mutably, so nothing else reads it.
        unsafe { &mut *self.0.as_mut_ptr().cast::<DEVMODEW>() }
    }

    /// The copies the driver will make, as the dialog left them in the settings.
    pub fn copies(&self) -> i16 {
        // SAFETY: printer settings use the printer part of the union; all its fields are
        // integers, so any bits are valid.
        unsafe { self.fields().Anonymous1.Anonymous1.dmCopies }
    }

    /// Makes the driver print one copy, not collated, so that Folio's own repeats are the only
    /// copies.
    pub fn one_copy(&mut self) {
        let fields = self.fields_mut();
        fields.dmFields |= DM_COPIES | DM_COLLATE;
        fields.dmCollate = DMCOLLATE_FALSE;
        fields.Anonymous1.Anonymous1.dmCopies = 1;
    }

    /// Turns the paper to landscape or portrait.
    pub fn set_landscape(&mut self, wide: bool) {
        let fields = self.fields_mut();
        fields.dmFields |= DM_ORIENTATION;
        let orientation = if wide { DMORIENT_LANDSCAPE } else { DMORIENT_PORTRAIT } as i16;
        fields.Anonymous1.Anonymous1.dmOrientation = orientation;
    }

    /// The settings for `ResetDCW`: a DEVMODEW followed by the driver's data, as the dialog
    /// wrote them.
    pub fn as_ptr(&self) -> *const DEVMODEW {
        self.0.as_ptr().cast()
    }
}

/// What `PrintDlgExW` allocated: freed when dropped.
pub struct Owned {
    pub dc: HDC,
    pub devmode: HGLOBAL,
    pub devnames: HGLOBAL,
}

impl Owned {
    pub fn take_dc(&mut self) -> Result<HDC, String> {
        let dc = std::mem::replace(&mut self.dc, std::ptr::null_mut());
        if dc.is_null() {
            return Err("The printer could not be prepared.".into());
        }
        Ok(dc)
    }

    /// A copy of the printer settings.
    pub fn devmode(&self) -> Result<DevMode, String> {
        let missing = || "The printer settings could not be read.".to_string();
        if self.devmode.is_null() {
            return Err(missing());
        }
        // SAFETY: `devmode` is the movable memory that the dialog allocated for the settings;
        // locking it gives its address until the unlock below.
        let locked = unsafe { GlobalLock(self.devmode) }.cast::<u8>();
        if locked.is_null() {
            return Err(missing());
        }
        // SAFETY: a locked block is readable for as many bytes as `GlobalSize` reports. The
        // slice ends before the unlock, and nothing writes the block meanwhile.
        let copy = unsafe {
            let block = std::slice::from_raw_parts(locked, GlobalSize(self.devmode));
            let copy = DevMode::from_block(block);
            GlobalUnlock(self.devmode);
            copy
        };
        copy.ok_or_else(missing)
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
