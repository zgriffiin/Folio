//! Page renders as PNG image blocks for a tool result. Runs on the assistant's thread.

use crate::engine::{Bitmap, PageSize};
use base64::Engine;
use serde_json::{Value, json};

/// Encodes an RGBA render as a PNG without alpha, since pages are opaque: grayscale when no
/// pixel has colour, which makes text pages about a third of the size, and RGB otherwise.
pub fn png(bitmap: &Bitmap) -> Result<Vec<u8>, String> {
    let width = u32::try_from(bitmap.width).map_err(|e| e.to_string())?;
    let height = u32::try_from(bitmap.height).map_err(|e| e.to_string())?;
    let pixels = bitmap.rgba.chunks_exact(4);
    let gray = pixels.clone().all(|px| px[0] == px[1] && px[1] == px[2]);
    let (color, data): (_, Vec<u8>) = if gray {
        (png::ColorType::Grayscale, pixels.map(|px| px[0]).collect())
    } else {
        (
            png::ColorType::Rgb,
            pixels.flat_map(|px| [px[0], px[1], px[2]]).collect(),
        )
    };
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&data).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// The longest side of a page image, in pixels: the most the API uses without scaling it down.
const VIEW_BOX: f32 = 1568.0;

/// The width to render a page of `size` (in points, as shown) so that it fits the box.
pub fn fit_width(size: PageSize) -> u32 {
    let scale = VIEW_BOX / size.width.max(size.height).max(1.0);
    // At most the box: the cast cannot overflow.
    (size.width * scale).floor().max(1.0) as u32
}

/// An image content block.
pub fn block(png: &[u8]) -> Value {
    json!({
        "type": "image",
        "source": {
            "type": "base64",
            "media_type": "image/png",
            "data": base64::engine::general_purpose::STANDARD.encode(png),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_render_becomes_a_png_block() {
        let bitmap = Bitmap {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 255, 255],
        };
        let png = png(&bitmap).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let block = block(&png);
        assert_eq!(block["source"]["media_type"], "image/png");
        let data = block["source"]["data"].as_str().unwrap();
        let decoded = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
        assert_eq!(decoded, png);
    }

    #[test]
    fn a_page_image_fits_a_box_whatever_the_page_shape() {
        let size = |width, height| PageSize { width, height };
        let cases = [
            (size(100.0, 1600.0), 98),
            (size(1600.0, 100.0), 1568),
            (size(612.0, 792.0), 1211),
            (size(792.0, 612.0), 1568),
            (size(1.0, 100_000.0), 1),
        ];
        for (page, width) in cases {
            assert_eq!(fit_width(page), width, "{page:?}");
        }
    }

    #[test]
    fn a_page_without_colour_becomes_a_grayscale_png() {
        // Byte 25 of a PNG is its colour type: 0 is grayscale, 2 is RGB.
        let gray = Bitmap {
            width: 2,
            height: 1,
            rgba: vec![10, 10, 10, 255, 200, 200, 200, 255],
        };
        assert_eq!(png(&gray).unwrap()[25], 0);
        let colour = Bitmap {
            width: 2,
            height: 1,
            rgba: vec![10, 10, 10, 255, 200, 0, 200, 255],
        };
        assert_eq!(png(&colour).unwrap()[25], 2);
    }
}
