//! How a page fits the paper: its orientation, scale and place on the sheet.

use crate::engine::PageSize;

/// The sheet as the printer driver reports it (`GetDeviceCaps`), in printer pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    /// The whole sheet (`PHYSICALWIDTH`, `PHYSICALHEIGHT`).
    pub width: i32,
    pub height: i32,
    /// Where the printable area starts on the sheet (`PHYSICALOFFSETX`, `PHYSICALOFFSETY`).
    pub offset_x: i32,
    pub offset_y: i32,
    /// The printable area (`HORZRES`, `VERTRES`). Drawing positions count from its corner.
    pub printable_width: i32,
    pub printable_height: i32,
    /// Pixels per inch (`LOGPIXELSX`, `LOGPIXELSY`).
    pub dpi_x: i32,
    pub dpi_y: i32,
}

/// Where a page is drawn, in printer pixels from the corner of the printable area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// The size against the page's own size: 1.0 prints it at its real size.
    pub scale: f32,
}

/// Whether a page of this size, as shown, prints on landscape paper. Square pages print upright.
pub fn landscape(page: PageSize) -> bool {
    page.width > page.height
}

/// The largest size of `page` (as shown) that fits the printable area, keeping its proportions,
/// centered on the sheet as far as the printable area allows.
pub fn fit(page: PageSize, paper: &Paper) -> Fit {
    // The page at its real size, in printer pixels. A page has no zero side, but its size comes
    // from an untrusted PDF.
    let full_width = (page.width.max(0.01) / 72.0) * paper.dpi_x as f32;
    let full_height = (page.height.max(0.01) / 72.0) * paper.dpi_y as f32;
    let scale = (paper.printable_width as f32 / full_width).min(paper.printable_height as f32 / full_height);
    let width = ((full_width * scale).round() as i32).clamp(1, paper.printable_width.max(1));
    let height = ((full_height * scale).round() as i32).clamp(1, paper.printable_height.max(1));
    let place = |sheet: i32, offset: i32, printable: i32, size: i32| {
        ((sheet - size) / 2 - offset).clamp(0, (printable - size).max(0))
    };
    Fit {
        x: place(paper.width, paper.offset_x, paper.printable_width, width),
        y: place(paper.height, paper.offset_y, paper.printable_height, height),
        width,
        height,
        scale,
    }
}
