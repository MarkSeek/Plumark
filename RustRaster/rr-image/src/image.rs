//! In-memory RGBA bitmaps and alpha masks.

use rr_core::{Color, Result, RrError};

/// RGBA8 bitmap whose pixels are stored as 0xAARRGGBB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

impl RgbaImage {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; (width as usize).saturating_mul(height as usize)],
        }
    }

    pub fn from_rgba(width: u32, height: u32, bytes: &[u8]) -> Result<Self> {
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if bytes.len() != expected {
            return Err(RrError::Raster(format!(
                "RGBA data length mismatch: expected {expected}, got {}",
                bytes.len()
            )));
        }
        let pixels = bytes
            .chunks_exact(4)
            .map(|chunk| Color::rgba(chunk[0], chunk[1], chunk[2], chunk[3]).to_rgba_u32())
            .collect();
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn get(&self, x: u32, y: u32) -> Option<Color> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = y as usize * self.width as usize + x as usize;
        self.pixels
            .get(index)
            .map(|&value| Color::from_rgba_u32(value))
    }

    pub fn set(&mut self, x: u32, y: u32, color: Color) {
        if x >= self.width || y >= self.height {
            return;
        }
        let index = y as usize * self.width as usize + x as usize;
        if let Some(slot) = self.pixels.get_mut(index) {
            *slot = color.to_rgba_u32();
        }
    }

    /// Export as an RGBA8 byte sequence.
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.pixels.len() * 4);
        for &value in &self.pixels {
            let color = Color::from_rgba_u32(value);
            bytes.extend_from_slice(&[color.r, color.g, color.b, color.a]);
        }
        bytes
    }
}

/// Single-channel alpha mask, used for glyph blitting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlphaImage {
    pub width: u32,
    pub height: u32,
    pub mask: Vec<u8>,
}

impl AlphaImage {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            mask: vec![0; (width as usize).saturating_mul(height as usize)],
        }
    }

    pub fn from_mask(width: u32, height: u32, mask: Vec<u8>) -> Result<Self> {
        let expected = (width as usize).saturating_mul(height as usize);
        if mask.len() != expected {
            return Err(RrError::Raster(format!(
                "Mask length mismatch: expected {expected}, got {}",
                mask.len()
            )));
        }
        Ok(Self {
            width,
            height,
            mask,
        })
    }

    pub fn get(&self, x: u32, y: u32) -> u8 {
        if x >= self.width || y >= self.height {
            return 0;
        }
        self.mask[y as usize * self.width as usize + x as usize]
    }
}

/// ClearType three-channel coverage mask, storing 3 bytes per pixel in R, G, B order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LcdImage {
    pub width: u32,
    pub height: u32,
    pub mask: Vec<u8>,
}

impl LcdImage {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            mask: vec![
                0;
                (width as usize)
                    .saturating_mul(height as usize)
                    .saturating_mul(3)
            ],
        }
    }

    pub fn from_mask(width: u32, height: u32, mask: Vec<u8>) -> Result<Self> {
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(3);
        if mask.len() != expected {
            return Err(RrError::Raster(format!(
                "ClearType mask length mismatch: expected {expected}, got {}",
                mask.len()
            )));
        }
        Ok(Self {
            width,
            height,
            mask,
        })
    }

    /// Return the R, G, B coverage values of a pixel; returns all zeros if out of bounds.
    pub fn coverage(&self, x: u32, y: u32) -> (u8, u8, u8) {
        if x >= self.width || y >= self.height {
            return (0, 0, 0);
        }
        let offset = (y as usize * self.width as usize + x as usize) * 3;
        (
            self.mask[offset],
            self.mask[offset + 1],
            self.mask[offset + 2],
        )
    }
}

/// Glyph rasterization result: a grayscale mask, ClearType three-channel mask, or color emoji bitmap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlyphMask {
    Alpha(AlphaImage),
    Lcd(LcdImage),
    Color(RgbaImage),
}

impl GlyphMask {
    pub fn width(&self) -> u32 {
        match self {
            Self::Alpha(image) => image.width,
            Self::Lcd(image) => image.width,
            Self::Color(image) => image.width,
        }
    }

    pub fn height(&self) -> u32 {
        match self {
            Self::Alpha(image) => image.height,
            Self::Lcd(image) => image.height,
            Self::Color(image) => image.height,
        }
    }

    /// Sum of coverage across all channels, used to compare glyph weight and in tests; for color bitmaps, sums alpha.
    pub fn coverage_sum(&self) -> u64 {
        match self {
            Self::Alpha(image) => image.mask.iter().map(|&value| value as u64).sum(),
            Self::Lcd(image) => image.mask.iter().map(|&value| value as u64).sum(),
            Self::Color(image) => image.pixels.iter().map(|&value| (value >> 24) as u64).sum(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AlphaImage, RgbaImage};
    use rr_core::Color;

    #[test]
    fn rgba_roundtrip() {
        let mut image = RgbaImage::new(2, 1);
        image.set(0, 0, Color::rgba(1, 2, 3, 4));
        assert_eq!(image.get(0, 0), Some(Color::rgba(1, 2, 3, 4)));
        assert_eq!(image.get(2, 0), None);
    }

    #[test]
    fn alpha_mask_bounds() {
        let mask = AlphaImage::from_mask(1, 1, vec![128]).unwrap();
        assert_eq!(mask.get(0, 0), 128);
        assert_eq!(mask.get(1, 0), 0);
    }
}
