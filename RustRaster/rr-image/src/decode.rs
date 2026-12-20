//! Image decoding entry point: converts common formats such as PNG/JPEG/WebP into RGBA8 bitmaps.

use std::io::Cursor;

use image::{ImageFormat, ImageReader};
use rr_core::{Result, RrError};

use crate::image::RgbaImage;

/// Decode an encoded image in memory into an RGBA8 bitmap.
pub fn decode(bytes: &[u8]) -> Result<RgbaImage> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| RrError::Raster(format!("Image format detection failed: {error}")))?;
    let decoded = reader
        .decode()
        .map_err(|error| RrError::Raster(format!("Image decoding failed: {error}")))?;
    let rgba = decoded.to_rgba8();
    RgbaImage::from_rgba(rgba.width(), rgba.height(), rgba.as_raw())
}

/// Encode an RGBA8 bitmap as PNG; reused when saving clipboard images to disk.
pub fn encode_png(width: u32, height: u32, bytes: &[u8]) -> Result<Vec<u8>> {
    let source = image::RgbaImage::from_raw(width, height, bytes.to_vec()).ok_or_else(|| {
        RrError::Raster(format!(
            "PNG encoding data length mismatch: {width}x{height} needs {} bytes, got {}",
            width as usize * height as usize * 4,
            bytes.len()
        ))
    })?;
    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(source)
        .write_to(&mut output, ImageFormat::Png)
        .map_err(|error| RrError::Raster(format!("PNG encoding failed: {error}")))?;
    Ok(output.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_and_encode_png_roundtrip() {
        let encoded = encode_png(1, 1, &[10, 20, 30, 255]).expect("png encode");
        let decoded = decode(&encoded).expect("png decode");
        assert_eq!((decoded.width, decoded.height), (1, 1));
        assert_eq!(decoded.to_rgba(), vec![10, 20, 30, 255]);
    }
}
