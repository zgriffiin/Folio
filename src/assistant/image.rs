//! Page renders as PNG image blocks for a tool result. Runs on the assistant's thread.

use crate::engine::Bitmap;
use base64::Engine;
use serde_json::{Value, json};

/// Encodes an RGBA render as an RGB PNG; pages are opaque, so the alpha only adds size.
pub fn png(bitmap: &Bitmap) -> Result<Vec<u8>, String> {
    let width = u32::try_from(bitmap.width).map_err(|e| e.to_string())?;
    let height = u32::try_from(bitmap.height).map_err(|e| e.to_string())?;
    let rgb: Vec<u8> = bitmap
        .rgba
        .chunks_exact(4)
        .flat_map(|px| [px[0], px[1], px[2]])
        .collect();
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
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
}
