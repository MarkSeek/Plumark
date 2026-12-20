//! Glyph mask colorization blitting and ClearType coverage correction.
//!
//! The correction formula comes from the windows-text `RenderingParams::gamma_ratios()` documentation,
//! namely DirectWrite's alpha correction: level blending → contrast → gamma.

use crate::{blend::over_u32, primitives::Rasterizer};
use rr_core::{Color, RectI};
use rr_image::{AlphaImage, LcdImage};

/// System text rendering parameters, read by the platform layer and passed in as plain values; rr-render does not depend on any platform API.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextRenderingParams {
    pub gamma: f32,
    pub enhanced_contrast: f32,
    pub grayscale_enhanced_contrast: f32,
    pub cleartype_level: f32,
    pub cleartype: bool,
    pub pixel_geometry_bgr: bool,
}

/// Horizontal shear for synthetic italics: the higher a glyph is above the baseline, the further it is shifted to the right.
///
/// Like synthetic bold, this only changes where the mask lands, not the advance or the measured text width,
/// so typesetting, cursor, and selection coordinates do not need to be recomputed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphShear {
    /// Number of pixels shifted per pixel above the baseline, i.e. the tangent of the slant angle.
    pub slant: f32,
    /// The y coordinate of this line's text baseline in the target buffer.
    pub baseline_y: i32,
}

impl GlyphShear {
    pub const NONE: Self = Self {
        slant: 0.0,
        baseline_y: 0,
    };

    /// Integer horizontal displacement of a scanline relative to its unsheared position.
    pub fn shift_at(&self, row: i32) -> i32 {
        if self.slant == 0.0 {
            return 0;
        }
        ((self.baseline_y - row) as f32 * self.slant).round() as i32
    }

    /// Minimum and maximum displacement a glyph of `height` pixels may occupy after shearing.
    fn range(&self, y: i32, height: i32) -> (i32, i32) {
        let top = self.shift_at(y);
        let bottom = self.shift_at(y + height - 1);
        (top.min(bottom), top.max(bottom))
    }
}

/// Coverage corrector. `linear()` returns the identity transform, used for A/B comparison.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClearTypeBlend {
    gamma_ratios: [f32; 4],
    enhanced_contrast: f32,
    grayscale_enhanced_contrast: f32,
    cleartype_level: f32,
    pixel_geometry_bgr: bool,
}

impl Default for ClearTypeBlend {
    fn default() -> Self {
        Self::linear()
    }
}

impl ClearTypeBlend {
    /// Build a corrector using Microsoft's published gamma coefficient table for 1.0–2.2.
    pub fn new(params: TextRenderingParams) -> Self {
        Self {
            gamma_ratios: Self::gamma_ratios(params.gamma),
            enhanced_contrast: params.enhanced_contrast,
            grayscale_enhanced_contrast: params.grayscale_enhanced_contrast,
            cleartype_level: params.cleartype_level.clamp(0.0, 1.0),
            pixel_geometry_bgr: params.pixel_geometry_bgr && params.cleartype,
        }
    }

    /// Apply no correction: gamma coefficients are 0, contrast is 0, and level is 1.
    pub fn linear() -> Self {
        Self {
            gamma_ratios: [0.0; 4],
            enhanced_contrast: 0.0,
            grayscale_enhanced_contrast: 0.0,
            cleartype_level: 1.0,
            pixel_geometry_bgr: false,
        }
    }

    /// Microsoft's published alpha correction coefficients, with gamma from 1.0 to 2.2 in steps of 0.1.
    pub fn gamma_ratios(gamma: f32) -> [f32; 4] {
        const TABLE: [[f32; 4]; 13] = [
            [0.0000, 0.0000, 0.0000, 0.0000],   // 1.0
            [0.0166, -0.0807, 0.2227, -0.0751], // 1.1
            [0.0350, -0.1760, 0.4325, -0.1370], // 1.2
            [0.0543, -0.2821, 0.6302, -0.1876], // 1.3
            [0.0739, -0.3963, 0.8167, -0.2287], // 1.4
            [0.0933, -0.5161, 0.9926, -0.2616], // 1.5
            [0.1121, -0.6395, 1.1588, -0.2877], // 1.6
            [0.1300, -0.7649, 1.3159, -0.3080], // 1.7
            [0.1469, -0.8911, 1.4644, -0.3234], // 1.8
            [0.1627, -1.0170, 1.6051, -0.3347], // 1.9
            [0.1773, -1.1420, 1.7385, -0.3426], // 2.0
            [0.1908, -1.2652, 1.8650, -0.3476], // 2.1
            [0.2031, -1.3864, 1.9851, -0.3501], // 2.2
        ];
        if !gamma.is_finite() {
            return [0.0; 4];
        }
        let index = ((gamma * 10.0).round() as i32).clamp(10, 22) as usize - 10;
        TABLE[index]
    }

    /// Correct grayscale coverage.
    pub fn correct_gray(&self, coverage: u8, color: Color) -> u8 {
        let mut alpha = coverage as f32 / 255.0;
        let (red, green, blue) = Self::channels(color);
        let lightness = 0.30 * red + 0.59 * green + 0.11 * blue;
        let strength = Self::contrast_strength(lightness);
        let contrast = self.grayscale_enhanced_contrast * strength;
        alpha = Self::contrast(alpha, contrast);
        // Gamma foreground weight for the grayscale path: 0.25R + 0.5G + 0.25B.
        let foreground = 0.25 * red + 0.5 * green + 0.25 * blue;
        alpha = Self::gamma(alpha, foreground, self.gamma_ratios);
        Self::to_byte(alpha)
    }

    /// Correct ClearType three-channel coverage, returning values in the same order as the input (R, G, B).
    pub fn correct_lcd(&self, coverage: (u8, u8, u8), color: Color) -> (u8, u8, u8) {
        // On BGR screens the texture channels are ordered by physical stripe, so swap them back to logical R/G/B first.
        let (red_cov, green_cov, blue_cov) = if self.pixel_geometry_bgr {
            (coverage.2, coverage.1, coverage.0)
        } else {
            coverage
        };
        let mut red = red_cov as f32 / 255.0;
        let mut green = green_cov as f32 / 255.0;
        let mut blue = blue_cov as f32 / 255.0;

        // Level: when the ClearType level is below 1, interpolate toward the average of the three channels.
        if self.cleartype_level < 1.0 {
            let average = (red + green + blue) / 3.0;
            let level = self.cleartype_level;
            red = level * red + (1.0 - level) * average;
            green = level * green + (1.0 - level) * average;
            blue = level * blue + (1.0 - level) * average;
        }

        let (foreground_red, foreground_green, foreground_blue) = Self::channels(color);
        let lightness = 0.30 * foreground_red + 0.59 * foreground_green + 0.11 * foreground_blue;
        let contrast = self.enhanced_contrast * Self::contrast_strength(lightness);
        red = Self::contrast(red, contrast);
        green = Self::contrast(green, contrast);
        blue = Self::contrast(blue, contrast);

        // Gamma: for ClearType, each channel uses that channel's text color value as the foreground weight.
        red = Self::gamma(red, foreground_red, self.gamma_ratios);
        green = Self::gamma(green, foreground_green, self.gamma_ratios);
        blue = Self::gamma(blue, foreground_blue, self.gamma_ratios);
        (
            Self::to_byte(red),
            Self::to_byte(green),
            Self::to_byte(blue),
        )
    }

    fn channels(color: Color) -> (f32, f32, f32) {
        (
            color.r as f32 / 255.0,
            color.g as f32 / 255.0,
            color.b as f32 / 255.0,
        )
    }

    fn contrast_strength(lightness: f32) -> f32 {
        (4.0 * (0.75 - lightness)).clamp(0.0, 1.0)
    }

    /// a' = a(k+1)/(ak+1), which boosts mid-range coverage while leaving the endpoints unchanged.
    fn contrast(alpha: f32, k: f32) -> f32 {
        if k == 0.0 {
            return alpha;
        }
        alpha * (k + 1.0) / (alpha * k + 1.0)
    }

    /// a' = a + a(1-a)((g0*f+g1)*a + g2*f + g3).
    fn gamma(alpha: f32, foreground: f32, ratios: [f32; 4]) -> f32 {
        let polynomial =
            (ratios[0] * foreground + ratios[1]) * alpha + ratios[2] * foreground + ratios[3];
        (alpha + alpha * (1.0 - alpha) * polynomial).clamp(0.0, 1.0)
    }

    fn to_byte(alpha: f32) -> u8 {
        (alpha * 255.0 + 0.5).clamp(0.0, 255.0) as u8
    }
}

impl Rasterizer<'_> {
    /// Colorize the glyph mask with `color` and blend it onto the target pixels; `shear` is used for synthetic italics.
    pub fn blit_alpha_mask(
        &mut self,
        x: i32,
        y: i32,
        mask: &AlphaImage,
        color: Color,
        blend: &ClearTypeBlend,
        shear: GlyphShear,
    ) {
        let width = mask.width as i32;
        let height = mask.height as i32;
        if width == 0 || height == 0 {
            return;
        }
        let (min_shift, max_shift) = shear.range(y, height);
        let rect = RectI::new(x + min_shift, y, width + max_shift - min_shift, height);
        let Some(clipped) = self.clip.current().intersection(rect) else {
            return;
        };
        for row in clipped.y..clipped.bottom() {
            let shift = shear.shift_at(row);
            for column in clipped.x..clipped.right() {
                let source_column = column - x - shift;
                if source_column < 0 || source_column >= width {
                    continue;
                }
                let raw = mask.get(source_column as u32, (row - y) as u32);
                if raw == 0 {
                    continue;
                }
                let alpha = blend.correct_gray(raw, color);
                let source = color.with_alpha(alpha);
                let index = row as usize * self.target.width as usize + column as usize;
                if let Some(&dst) = self.target.pixels.get(index) {
                    let blended = over_u32(dst, source);
                    if let Some(slot) = self.target.pixels.get_mut(index) {
                        *slot = blended;
                    }
                }
            }
        }
        self.damage.add(clipped);
    }

    /// Blend the ClearType three-channel coverage mask channel by channel onto XRGB8 target pixels; `shear` is used for synthetic italics.
    pub fn blit_lcd_mask(
        &mut self,
        x: i32,
        y: i32,
        mask: &LcdImage,
        color: Color,
        blend: &ClearTypeBlend,
        shear: GlyphShear,
    ) {
        let width = mask.width as i32;
        let height = mask.height as i32;
        if width == 0 || height == 0 {
            return;
        }
        let (min_shift, max_shift) = shear.range(y, height);
        let rect = RectI::new(x + min_shift, y, width + max_shift - min_shift, height);
        let Some(clipped) = self.clip.current().intersection(rect) else {
            return;
        };
        let text_alpha = color.a as u16;
        for row in clipped.y..clipped.bottom() {
            let shift = shear.shift_at(row);
            for column in clipped.x..clipped.right() {
                let source_column = column - x - shift;
                if source_column < 0 || source_column >= width {
                    continue;
                }
                let raw = mask.coverage(source_column as u32, (row - y) as u32);
                let (red, green, blue) = blend.correct_lcd(raw, color);
                let red = (red as u16 * text_alpha / 255) as u8;
                let green = (green as u16 * text_alpha / 255) as u8;
                let blue = (blue as u16 * text_alpha / 255) as u8;
                if red == 0 && green == 0 && blue == 0 {
                    continue;
                }
                let index = row as usize * self.target.width as usize + column as usize;
                if let Some(&dst) = self.target.pixels.get(index) {
                    let dst = Color::from_xrgb_u32(dst);
                    let blended = Color::rgb(
                        over_channel(dst.r, color.r, red),
                        over_channel(dst.g, color.g, green),
                        over_channel(dst.b, color.b, blue),
                    )
                    .to_xrgb_u32();
                    if let Some(slot) = self.target.pixels.get_mut(index) {
                        *slot = blended;
                    }
                }
            }
        }
        self.damage.add(clipped);
    }
}

fn over_channel(dst: u8, src: u8, coverage: u8) -> u8 {
    let coverage = coverage as u16;
    ((src as u16 * coverage + dst as u16 * (255 - coverage)) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::{ClearTypeBlend, GlyphShear, Rasterizer, TextRenderingParams};
    use crate::buffer::PixelTarget;
    use rr_core::{Color, RectI};
    use rr_image::{AlphaImage, LcdImage};

    #[test]
    fn blit_lcd_mask_blends_channels_independently() {
        let mut pixels = vec![Color::WHITE.to_xrgb_u32(); 2];
        let mut rasterizer = Rasterizer::new(PixelTarget::new(2, 1, &mut pixels));
        let mask = LcdImage::from_mask(2, 1, vec![255, 0, 0, 0, 0, 255]).unwrap();
        rasterizer.blit_lcd_mask(
            0,
            0,
            &mask,
            Color::BLACK,
            &ClearTypeBlend::linear(),
            GlyphShear::NONE,
        );
        assert_eq!(
            rasterizer.target.get(0, 0),
            Some(Color::rgb(0, 255, 255).to_xrgb_u32())
        );
        assert_eq!(
            rasterizer.target.get(1, 0),
            Some(Color::rgb(255, 255, 0).to_xrgb_u32())
        );
        assert_eq!(rasterizer.damage.rect(), RectI::new(0, 0, 2, 1));
    }

    #[test]
    fn gamma_one_ratios_are_zero() {
        assert_eq!(ClearTypeBlend::gamma_ratios(1.0), [0.0; 4]);
        let ratios = ClearTypeBlend::gamma_ratios(1.8);
        assert!((ratios[0] - 0.1469).abs() < 1e-4);
        assert!((ratios[1] + 0.8911).abs() < 1e-4);
        assert!((ratios[2] - 1.4644).abs() < 1e-4);
        assert!((ratios[3] + 0.3234).abs() < 1e-4);
    }

    #[test]
    fn contrast_raises_mid_coverage_with_gamma_one() {
        let blend = ClearTypeBlend::new(TextRenderingParams {
            gamma: 1.0,
            enhanced_contrast: 1.0,
            grayscale_enhanced_contrast: 1.0,
            cleartype_level: 1.0,
            cleartype: true,
            pixel_geometry_bgr: false,
        });
        let corrected = blend.correct_lcd((128, 128, 128), Color::BLACK);
        assert!(
            corrected.0 > 128,
            "gamma=1.0 should boost contrast for mid-level coverage: {corrected:?}"
        );
        assert_eq!(corrected.0, blend.correct_gray(128, Color::BLACK));
    }

    #[test]
    fn bgr_swaps_red_and_blue_coverage() {
        let blend = ClearTypeBlend::new(TextRenderingParams {
            gamma: 1.0,
            enhanced_contrast: 0.0,
            grayscale_enhanced_contrast: 0.0,
            cleartype_level: 1.0,
            cleartype: true,
            pixel_geometry_bgr: true,
        });
        assert_eq!(
            blend.correct_lcd((200, 100, 50), Color::BLACK),
            (50, 100, 200)
        );
        assert_eq!(
            ClearTypeBlend::linear().correct_lcd((200, 100, 50), Color::BLACK),
            (200, 100, 50)
        );
    }

    #[test]
    fn glyph_shear_shifts_rows_above_the_baseline() {
        let shear = GlyphShear {
            slant: 0.5,
            baseline_y: 2,
        };
        assert_eq!(shear.shift_at(2), 0);
        assert_eq!(shear.shift_at(1), 1);
        assert_eq!(shear.shift_at(0), 1);
        assert_eq!(shear.range(0, 3), (0, 1));
        assert_eq!(GlyphShear::NONE.shift_at(0), 0);
    }

    #[test]
    fn blit_alpha_mask_shears_top_row_to_the_right() {
        let mut pixels = vec![Color::WHITE.to_xrgb_u32(); 6];
        let mut rasterizer = Rasterizer::new(PixelTarget::new(3, 2, &mut pixels));
        let mask = AlphaImage::from_mask(1, 2, vec![255, 255]).unwrap();
        rasterizer.blit_alpha_mask(
            0,
            0,
            &mask,
            Color::BLACK,
            &ClearTypeBlend::linear(),
            GlyphShear {
                slant: 1.0,
                baseline_y: 1,
            },
        );
        assert_eq!(
            rasterizer.target.get(0, 0),
            Some(Color::WHITE.to_xrgb_u32())
        );
        assert_eq!(
            rasterizer.target.get(1, 0),
            Some(Color::BLACK.to_xrgb_u32())
        );
        assert_eq!(
            rasterizer.target.get(0, 1),
            Some(Color::BLACK.to_xrgb_u32())
        );
        assert_eq!(
            rasterizer.target.get(2, 1),
            Some(Color::WHITE.to_xrgb_u32())
        );
    }
}
