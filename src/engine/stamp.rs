//! Adding a signature or initials to a page.
//!
//! Like filling a field, this makes a changed copy of the source PDF. A drawn mark goes into
//! the page as lines, so it stays sharp at any zoom and in print; an uploaded one as a picture.

use super::text::ToShown;
use super::{Library, Opened, describe, objects};
use crate::doc::SourceId;
use crate::signers::{Mark, Picture, Strokes};
use crate::text::turn::unturn;
use eframe::egui::{Rect, Vec2, vec2};
use pdfium_render::prelude::*;
use std::sync::Arc;

/// A mark to add to page `index`, at `rect`: points from the top-left corner of the page as
/// shown with its extra clockwise `turns`. The mark is upright there.
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    pub index: u32,
    pub rect: Rect,
    pub turns: u8,
    pub mark: Arc<Mark>,
}

/// The ink of a drawn mark: a dark blue, as most pens write.
const INK: PdfColor = PdfColor::new(20, 30, 90, 255);

/// Maps a point of the mark's box (0 to 1 across and down from its top-left corner) to page
/// space (points, origin at the bottom left, before the page's own rotation).
struct Place {
    rect: Rect,
    turns: u8,
    /// The page's size as shown, before extra turns.
    size: Vec2,
    to_shown: ToShown,
}

impl Place {
    fn point(&self, x: f32, y: f32) -> (PdfPoints, PdfPoints) {
        let turned = self.rect.min + vec2(x * self.rect.width(), y * self.rect.height());
        let shown = unturn(turned, self.size, self.turns);
        let (px, py) = self.to_shown.to_page(shown);
        (PdfPoints::new(px), PdfPoints::new(py))
    }
}

impl Library {
    /// A copy of source `source` with `stamp` added, loaded as a new source.
    pub fn stamp(&mut self, source: SourceId, stamp: &Stamp) -> Result<Opened, String> {
        let bytes = self.source(source)?.save_to_bytes().map_err(|e| describe(&e))?;
        // Adding to the page adds to its list of contents, which other pages may share.
        let bytes = objects::own_page_entries(&bytes).unwrap_or(bytes);
        let doc = self
            .pdfium
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(|e| describe(&e))?;
        let index = PdfPageIndex::try_from(stamp.index).map_err(|_| "Page index is too large.")?;
        let mut page = doc.pages().get(index).map_err(|e| describe(&e))?;
        let place = Place {
            rect: stamp.rect,
            turns: stamp.turns % 4,
            size: vec2(page.width().value, page.height().value),
            to_shown: ToShown::of(&page)?,
        };
        match &*stamp.mark {
            Mark::Strokes(strokes) => add_strokes(&doc, &mut page, strokes, &place)?,
            Mark::Picture(picture) => add_picture(&doc, &mut page, picture, &place)?,
        }
        drop(page);
        let bytes = doc.save_to_bytes().map_err(|e| describe(&e))?;
        drop(doc);
        self.open_bytes(bytes)
    }
}

fn add_strokes<'a>(
    doc: &PdfDocument<'a>,
    page: &mut PdfPage<'a>,
    strokes: &Strokes,
    place: &Place,
) -> Result<(), String> {
    let width = PdfPoints::new((strokes.width * place.rect.height()).max(0.3));
    for line in strokes.lines.iter().filter(|l| !l.is_empty()) {
        let (x, y) = place.point(line[0][0], line[0][1]);
        let mut path = PdfPagePathObject::new(doc, x, y, Some(INK), Some(width), None).map_err(|e| describe(&e))?;
        // A single dot is drawn as a very short line, so its round ends show.
        let rest: Vec<[f32; 2]> = if line.len() == 1 {
            vec![[line[0][0] + 0.0005, line[0][1]]]
        } else {
            line[1..].to_vec()
        };
        for [px, py] in rest {
            let (x, y) = place.point(px, py);
            path.line_to(x, y).map_err(|e| describe(&e))?;
        }
        path.set_line_cap(PdfPageObjectLineCap::Round)
            .map_err(|e| describe(&e))?;
        path.set_line_join(PdfPageObjectLineJoin::Round)
            .map_err(|e| describe(&e))?;
        page.objects_mut().add_path_object(path).map_err(|e| describe(&e))?;
    }
    Ok(())
}

fn add_picture<'a>(
    doc: &PdfDocument<'a>,
    page: &mut PdfPage<'a>,
    picture: &Picture,
    place: &Place,
) -> Result<(), String> {
    let pixels = image::RgbaImage::from_raw(picture.width, picture.height, picture.rgba.clone())
        .ok_or("The picture is damaged.")?;
    let mut object =
        PdfPageImageObject::new(doc, &image::DynamicImage::ImageRgba8(pixels)).map_err(|e| describe(&e))?;
    // A picture fills the unit square of its matrix, from its bottom-left corner.
    let (bottom_left, bottom_right, top_left) = (place.point(0.0, 1.0), place.point(1.0, 1.0), place.point(0.0, 0.0));
    let matrix = PdfMatrix::new(
        (bottom_right.0 - bottom_left.0).value,
        (bottom_right.1 - bottom_left.1).value,
        (top_left.0 - bottom_left.0).value,
        (top_left.1 - bottom_left.1).value,
        bottom_left.0.value,
        bottom_left.1.value,
    );
    // A new object's matrix is the identity, so applying `matrix` sets it.
    object.apply_matrix(matrix).map_err(|e| describe(&e))?;
    page.objects_mut().add_image_object(object).map_err(|e| describe(&e))?;
    Ok(())
}
