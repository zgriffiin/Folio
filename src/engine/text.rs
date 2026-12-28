//! Reading a page's text, and making PDFs with text for tests.

use super::{Library, PageSize, describe, rotation};
use crate::doc::SourceId;
use crate::text::{PageText, TextChar};
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};
use pdfium_render::prelude::*;

/// Maps PDF page space (points, origin at the bottom left, before the page's own rotation)
/// to points from the top-left corner of the page as shown.
pub(super) struct ToShown {
    origin: Pos2,
    x: Vec2,
    y: Vec2,
}

impl ToShown {
    /// PDFium converts page points to the pixels of a render. Three points of a large render
    /// give the exact mapping, with the page's crop box and rotation applied.
    pub(super) fn of(page: &PdfPage) -> Result<Self, String> {
        const SCALE: f32 = 16.0;
        let (w, h) = (page.width().value, page.height().value);
        let (pw, ph) = ((w * SCALE).round().max(1.0), (h * SCALE).round().max(1.0));
        let config = PdfRenderConfig::new().set_target_size(pw as Pixels, ph as Pixels);
        let shown = |x: f32, y: f32| {
            page.points_to_pixels(PdfPoints::new(x), PdfPoints::new(y), &config)
                .map(|(dx, dy)| pos2(dx as f32 * w / pw, dy as f32 * h / ph))
                .map_err(|e| describe(&e))
        };
        let origin = shown(0.0, 0.0)?;
        Ok(Self {
            origin,
            x: (shown(1000.0, 0.0)? - origin) / 1000.0,
            y: (shown(0.0, 1000.0)? - origin) / 1000.0,
        })
    }

    fn point(&self, x: PdfPoints, y: PdfPoints) -> Pos2 {
        self.origin + self.x * x.value + self.y * y.value
    }

    /// [`Self::point`] for plain numbers.
    pub(super) fn at(&self, x: f32, y: f32) -> Pos2 {
        self.point(PdfPoints::new(x), PdfPoints::new(y))
    }

    /// The opposite of [`Self::point`]: page space from points from the top-left as shown.
    pub(super) fn to_page(&self, p: Pos2) -> (f32, f32) {
        let d = p - self.origin;
        let det = self.x.x * self.y.y - self.x.y * self.y.x;
        if det.abs() < f32::EPSILON {
            return (0.0, 0.0);
        }
        (
            (d.x * self.y.y - d.y * self.y.x) / det,
            (self.x.x * d.y - self.x.y * d.x) / det,
        )
    }

    pub(super) fn rect(&self, r: PdfRect) -> Rect {
        Rect::from_two_pos(self.point(r.left(), r.bottom()), self.point(r.right(), r.top()))
    }
}

impl Library {
    /// The text of a page, in reading order. Boxes are in points from the top-left corner of
    /// the page as shown, before any extra rotation.
    pub fn text(&self, source: SourceId, index: u32) -> Result<PageText, String> {
        let index = PdfPageIndex::try_from(index).map_err(|_| "Page index is too large.")?;
        let page = self.source(source)?.pages().get(index).map_err(|e| describe(&e))?;
        let to_shown = ToShown::of(&page)?;
        let text = page.text().map_err(|e| describe(&e))?;
        let chars = text.chars();
        let units = chars.iter().map(|c| {
            let generated = c.is_generated().unwrap_or(false);
            let rect = match c.loose_bounds() {
                Ok(r) if !generated => to_shown.rect(r),
                _ => Rect::NOTHING,
            };
            (c.unicode_value(), rect, c.is_hyphen().unwrap_or(false))
        });
        Ok(PageText::new(
            decode_utf16(units),
            vec2(page.width().value, page.height().value),
        ))
    }

    /// Makes a PDF with text in Helvetica, for tests. Each page lists `(x, y, size, text)`
    /// items, where `(x, y)` starts the baseline, in points from the top-left corner. Every
    /// page gets the rotation `turns`.
    pub fn text_pdf(&self, size: PageSize, turns: u8, pages: &[&[(f32, f32, f32, &str)]]) -> Result<Vec<u8>, String> {
        let mut out = self.pdfium.create_new_pdf().map_err(|e| describe(&e))?;
        let font = out.fonts_mut().helvetica();
        for items in pages {
            let paper = PdfPagePaperSize::new_custom(PdfPoints::new(size.width), PdfPoints::new(size.height));
            let mut page = out.pages_mut().create_page_at_end(paper).map_err(|e| describe(&e))?;
            for &(x, y, font_size, text) in *items {
                page.objects_mut()
                    .create_text_object(
                        PdfPoints::new(x),
                        PdfPoints::new(size.height - y),
                        text,
                        font,
                        PdfPoints::new(font_size),
                    )
                    .map_err(|e| describe(&e))?;
            }
            page.set_rotation(rotation(turns));
        }
        out.save_to_bytes().map_err(|e| describe(&e))
    }
}

/// Turns PDFium's characters, as `(value, box, hyphen)`, into text. On Windows PDFium gives a
/// character above U+FFFF (emoji, math letters) as two UTF-16 halves; those become one
/// character with a box around both. A half without its partner is dropped.
fn decode_utf16(units: impl IntoIterator<Item = (u32, Rect, bool)>) -> Vec<TextChar> {
    let mut chars = Vec::new();
    let mut high: Option<(u32, Rect)> = None;
    for (value, rect, hyphen) in units {
        let (value, rect) = match (high.take(), value) {
            (_, 0xD800..=0xDBFF) => {
                high = Some((value, rect));
                continue;
            }
            (Some((h, first)), 0xDC00..=0xDFFF) => {
                (0x10000 + ((h - 0xD800) << 10) + (value - 0xDC00), first.union(rect))
            }
            _ => (value, rect),
        };
        if let Some(ch) = char::from_u32(value) {
            chars.push(TextChar { ch, rect, hyphen });
        }
    }
    chars
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_the_utf16_halves_of_a_character() {
        let at = |x: f32| Rect::from_min_size(pos2(x, 0.0), vec2(5.0, 10.0));
        let (high, low) = (0xD83D, 0xDE00); // U+1F600
        let cases: &[(&str, &[u32], &str)] = &[
            ("plain text", &[0x61, 0x62], "ab"),
            ("a pair", &[0x61, high, low, 0x62], "a\u{1F600}b"),
            ("two pairs", &[high, low, high, low], "\u{1F600}\u{1F600}"),
            ("a high half alone", &[0x61, high, 0x62], "ab"),
            ("a low half alone", &[0x61, low, 0x62], "ab"),
            ("a high half at the end", &[0x61, high], "a"),
        ];
        for &(name, values, expected) in cases {
            let units = values.iter().enumerate().map(|(i, &v)| (v, at(5.0 * i as f32), false));
            let chars = decode_utf16(units);
            let text: String = chars.iter().map(|c| c.ch).collect();
            assert_eq!(text, expected, "{name}");
        }
        // The joined character covers the boxes of both halves.
        let chars = decode_utf16([(high, at(0.0), false), (low, at(5.0), false)]);
        assert_eq!(chars[0].rect, at(0.0).union(at(5.0)));
    }
}
