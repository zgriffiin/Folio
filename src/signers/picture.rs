//! Signature pictures: reading PNG and JPEG files, making the paper transparent, and keeping
//! them as PNG.

use super::Picture;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits, RgbaImage};
use std::io::Cursor;

/// Larger files are refused before they are read.
pub const MAX_FILE: usize = 20 * 1024 * 1024;
/// The longest side kept; a larger picture is made smaller.
const MAX_SIDE: u32 = 1600;
/// The longest side a picture may have before it is made smaller, so a small file cannot ask
/// for a huge amount of memory.
const MAX_DECODE_SIDE: u32 = 12_000;
/// Pixels at least this light (0 to 1) become fully transparent.
const WHITE: f32 = 0.88;
/// Pixels this light or darker keep their own alpha; between this and `WHITE` they fade.
const INK: f32 = 0.78;
/// Pixels with less alpha than this are trimmed away at the edges.
const TRIM_ALPHA: u8 = 8;

/// Reads a PNG or JPEG picture of a signature. Near-white paper becomes transparent, the
/// picture is trimmed to the ink, and a large one is made smaller.
pub fn picture_from_bytes(bytes: &[u8]) -> Result<Picture, String> {
    if bytes.len() > MAX_FILE {
        return Err("The picture is larger than 20 MB.".into());
    }
    let mut image = decode(bytes, None)?.to_rgba8();
    clear_white(&mut image);
    let Some((x, y, w, h)) = ink_box(&image) else {
        return Err("The picture is empty or all white.".into());
    };
    let mut image = imageops::crop_imm(&image, x, y, w, h).to_image();
    if w.max(h) > MAX_SIDE {
        let scale = MAX_SIDE as f32 / w.max(h) as f32;
        let (nw, nh) = (
            ((w as f32 * scale).round() as u32).max(1),
            ((h as f32 * scale).round() as u32).max(1),
        );
        image = imageops::resize(&image, nw, nh, FilterType::Triangle);
    }
    Ok(Picture {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}

/// Decodes a picture, PNG or JPEG unless `only` names one format, turned the way the camera
/// held it.
fn decode(bytes: &[u8], only: Option<ImageFormat>) -> Result<DynamicImage, String> {
    let mut reader = ImageReader::new(Cursor::new(bytes));
    match only {
        Some(format) => reader.set_format(format),
        None => reader = reader.with_guessed_format().map_err(|e| e.to_string())?,
    }
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return Err("Folio can use PNG and JPEG pictures only.".into());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    reader.limits(limits);
    let unreadable = |e: image::ImageError| format!("The picture could not be read. {e}");
    let mut decoder = reader.into_decoder().map_err(unreadable)?;
    let orientation = decoder.orientation().map_err(unreadable)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// The light of a pixel from 0 (black) to 1 (white).
fn luminance(r: u8, g: u8, b: u8) -> f32 {
    (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 255.0
}

/// Makes near-white pixels transparent, keeping any transparency the picture already had.
fn clear_white(image: &mut RgbaImage) {
    for pixel in image.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        let ink = ((WHITE - luminance(r, g, b)) / (WHITE - INK)).clamp(0.0, 1.0);
        pixel.0[3] = a.min((ink * 255.0).round() as u8);
    }
}

/// `(x, y, width, height)` of the pixels that are not (almost) transparent.
fn ink_box(image: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let mut found: Option<(u32, u32, u32, u32)> = None;
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel.0[3] > TRIM_ALPHA {
            let (x0, y0, x1, y1) = found.unwrap_or((x, y, x, y));
            found = Some((x0.min(x), y0.min(y), x1.max(x), y1.max(y)));
        }
    }
    found.map(|(x0, y0, x1, y1)| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

/// The picture as a PNG file.
pub fn to_png(picture: &Picture) -> Result<Vec<u8>, String> {
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            &picture.rgba,
            picture.width,
            picture.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    Ok(png)
}

/// A picture kept as PNG, as it was saved.
pub fn from_png(png: &[u8]) -> Result<Picture, String> {
    let image = decode(png, Some(ImageFormat::Png))?.to_rgba8();
    if image.width() == 0 || image.height() == 0 {
        return Err("A picture is empty.".into());
    }
    Ok(Picture {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    /// A `w` x `h` picture of `paper` with a `ink` rectangle at `(x, y, iw, ih)`.
    fn page(w: u32, h: u32, paper: [u8; 4], ink: [u8; 4], (x, y, iw, ih): (u32, u32, u32, u32)) -> RgbaImage {
        RgbaImage::from_fn(w, h, |px, py| {
            let inside = (x..x + iw).contains(&px) && (y..y + ih).contains(&py);
            Rgba(if inside { ink } else { paper })
        })
    }

    fn encoded(image: &RgbaImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        match format {
            ImageFormat::Jpeg => DynamicImage::ImageRgba8(image.clone())
                .to_rgb8()
                .write_to(&mut bytes, format),
            _ => image.write_to(&mut bytes, format),
        }
        .unwrap();
        bytes.into_inner()
    }

    const WHITE_PAPER: [u8; 4] = [255, 255, 255, 255];
    const BLUE_INK: [u8; 4] = [20, 30, 120, 255];

    #[test]
    fn makes_paper_transparent_and_trims_to_the_ink() {
        // (picture, format, expected size)
        let cases = [
            (
                page(200, 100, WHITE_PAPER, BLUE_INK, (40, 30, 50, 20)),
                ImageFormat::Png,
                (50, 20),
            ),
            // Off-white paper is still paper.
            (
                page(80, 60, [235, 235, 230, 255], BLUE_INK, (10, 10, 30, 5)),
                ImageFormat::Png,
                (30, 5),
            ),
            // Paper that is already transparent stays so; the ink keeps its own alpha.
            (
                page(50, 50, [0, 0, 0, 0], [0, 0, 0, 128], (5, 6, 7, 8)),
                ImageFormat::Png,
                (7, 8),
            ),
            // Too large: made smaller so the longest side is 1600.
            (
                page(3300, 200, WHITE_PAPER, BLUE_INK, (50, 50, 3200, 100)),
                ImageFormat::Png,
                (1600, 50),
            ),
        ];
        for (image, format, (w, h)) in cases {
            let picture = picture_from_bytes(&encoded(&image, format)).unwrap();
            assert_eq!((picture.width, picture.height), (w, h));
            assert_eq!(picture.rgba.len(), (w * h * 4) as usize);
        }
        let ink = page(4, 4, WHITE_PAPER, [0, 0, 0, 128], (1, 1, 2, 2));
        let picture = picture_from_bytes(&encoded(&ink, ImageFormat::Png)).unwrap();
        assert_eq!(picture.rgba[3], 128, "the ink keeps its alpha");
    }

    #[test]
    fn white_fades_out_between_ink_and_paper() {
        // (grey level, alpha)
        let cases = [(255, 0), (225, 0), (215, 94), (199, 255), (0, 255)];
        for (grey, alpha) in cases {
            let mut image = RgbaImage::from_pixel(1, 1, Rgba([grey, grey, grey, 255]));
            clear_white(&mut image);
            let got = image.get_pixel(0, 0).0[3];
            assert!(got.abs_diff(alpha) <= 3, "grey {grey}: alpha {got}, not {alpha}");
        }
    }

    #[test]
    fn reads_a_jpeg() {
        let image = page(120, 60, WHITE_PAPER, [0, 0, 0, 255], (20, 20, 60, 16));
        let picture = picture_from_bytes(&encoded(&image, ImageFormat::Jpeg)).unwrap();
        // JPEG blurs the edges a little.
        assert!((58..=64).contains(&picture.width) && (14..=20).contains(&picture.height));
    }

    #[test]
    fn refuses_what_it_cannot_use() {
        let white = encoded(&page(30, 30, WHITE_PAPER, WHITE_PAPER, (0, 0, 0, 0)), ImageFormat::Png);
        let cases: [(Vec<u8>, &str); 4] = [
            (white, "The picture is empty or all white."),
            (vec![0; MAX_FILE + 1], "The picture is larger than 20 MB."),
            (b"not a picture".to_vec(), "Folio can use PNG and JPEG pictures only."),
            (b"GIF89a__".to_vec(), "Folio can use PNG and JPEG pictures only."),
        ];
        for (bytes, message) in cases {
            assert_eq!(picture_from_bytes(&bytes).unwrap_err(), message);
        }
    }

    #[test]
    fn png_keeps_the_pixels() {
        let picture = Picture {
            width: 3,
            height: 2,
            rgba: (0..24).map(|i| i * 10).collect(),
        };
        assert_eq!(from_png(&to_png(&picture).unwrap()).unwrap(), picture);
    }
}
