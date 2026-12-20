//! Color types and blending helpers.

/// 8-bit RGBA color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::new(r, g, b, 255)
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::new(r, g, b, a)
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self::new(self.r, self.g, self.b, a)
    }

    /// Convert to the XRGB u32 required by softbuffer (0x00RRGGBB; the top 8 bits must be 0).
    pub fn to_xrgb_u32(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | self.b as u32
    }

    /// Parse a color from an XRGB u32, setting alpha to 255.
    pub fn from_xrgb_u32(value: u32) -> Self {
        Self::rgb(
            ((value >> 16) & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            (value & 0xff) as u8,
        )
    }

    /// Parse a color from an RGBA u32 (0xAARRGGBB).
    pub fn from_rgba_u32(value: u32) -> Self {
        Self::new(
            ((value >> 16) & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            (value & 0xff) as u8,
            ((value >> 24) & 0xff) as u8,
        )
    }

    /// Convert to an RGBA u32 (0xAARRGGBB), the inverse of `from_rgba_u32`.
    pub fn to_rgba_u32(self) -> u32 {
        ((self.a as u32) << 24) | ((self.r as u32) << 16) | ((self.g as u32) << 8) | self.b as u32
    }

    /// Scale a color by the given alpha (integer approximation, used for glyph mask colorization).
    pub fn modulate_alpha(self, alpha: u8) -> Self {
        let a = (self.a as u16 * alpha as u16 / 255) as u8;
        Self::with_alpha(self, a)
    }
}

/// 32-bit color with premultiplied RGB, for internal rasterization blending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PremultipliedColor {
    pub r: u16,
    pub g: u16,
    pub b: u16,
    pub a: u8,
}

impl PremultipliedColor {
    pub fn from_color(color: Color) -> Self {
        let a = color.a as u16;
        Self {
            r: color.r as u16 * a / 255,
            g: color.g as u16 * a / 255,
            b: color.b as u16 * a / 255,
            a: color.a,
        }
    }

    pub fn to_color(self) -> Color {
        if self.a == 0 {
            return Color::TRANSPARENT;
        }
        let a = self.a as u16;
        Color::new(
            (self.r * 255 / a).min(255) as u8,
            (self.g * 255 / a).min(255) as u8,
            (self.b * 255 / a).min(255) as u8,
            self.a,
        )
    }
}
