//! Decoding images from bytes, with size limits.

use std::io::Cursor;

pub use image::RgbImage;
use image::{ImageReader, Limits};

use crate::{Error, Result};

/// Largest width or height accepted, in pixels.
pub const MAX_SIDE: u32 = 16_384;
/// Default cap on width times height.
pub const DEFAULT_MAX_PIXELS: u64 = 40_000_000;

/// Decodes JPEG, PNG, BMP, WebP, GIF or TIFF bytes into RGB.
///
/// Fails with [`Error::Image`] on unknown formats, corrupt data, empty
/// images, or images larger than `max_pixels` or [`MAX_SIDE`] on a side.
///
/// ```
/// let mut png = Vec::new();
/// image::RgbImage::new(3, 2)
///     .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
///     .unwrap();
/// let img = openbr_core::image::decode(&png, 1_000).unwrap();
/// assert_eq!(img.dimensions(), (3, 2));
/// assert!(openbr_core::image::decode(b"not an image", 1_000).is_err());
/// ```
pub fn decode(bytes: &[u8], max_pixels: u64) -> Result<RgbImage> {
    if bytes.is_empty() {
        return Err(Error::Image("empty input".into()));
    }
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| Error::Image(e.to_string()))?;
    if reader.format().is_none() {
        return Err(Error::Image("unknown image format".into()));
    }
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| Error::Image(e.to_string()))?;
    check_size(w, h, max_pixels)?;

    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| Error::Image(e.to_string()))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    // RGBA16 is the widest buffer a decoder allocates, plus headroom.
    limits.max_alloc = Some(max_pixels.saturating_mul(8).saturating_add(64 << 20));
    reader.limits(limits);
    let img = reader.decode().map_err(|e| Error::Image(e.to_string()))?;
    Ok(img.into_rgb8())
}

fn check_size(w: u32, h: u32, max_pixels: u64) -> Result<()> {
    if w == 0 || h == 0 {
        return Err(Error::Image("image has no pixels".into()));
    }
    if w > MAX_SIDE || h > MAX_SIDE || (w as u64) * (h as u64) > max_pixels {
        return Err(Error::Image(format!(
            "image is {w}x{h}, larger than the limit of {max_pixels} pixels"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageFormat;

    fn encode(img: &RgbImage, fmt: ImageFormat) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), fmt).unwrap();
        out
    }

    #[test]
    fn decodes_png_and_jpeg() {
        let img = RgbImage::from_fn(20, 10, |x, _| image::Rgb([x as u8 * 10, 0, 0]));
        assert_eq!(decode(&encode(&img, ImageFormat::Png), 1000).unwrap(), img);
        let jpg = decode(&encode(&img, ImageFormat::Jpeg), 1000).unwrap();
        assert_eq!(jpg.dimensions(), (20, 10));
    }

    #[test]
    fn rejects_bad_and_oversized_input() {
        assert!(decode(&[], 100).is_err());
        assert!(decode(b"GIF89a\x01", 100).is_err());
        let img = RgbImage::new(20, 10);
        assert!(decode(&encode(&img, ImageFormat::Png), 199).is_err());
        let png = encode(&img, ImageFormat::Png);
        assert!(decode(&png[..png.len() / 2], 1000).is_err());
    }
}
