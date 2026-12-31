//! Text width measurement, sharing one set of glyph metrics between the draw and event phases.

use std::collections::HashMap;

use rr_core::FontId;
use rr_font::FontManager;
use swash::scale::ScaleContext;

use crate::ShaperCache;

/// Actual ink bounds of a math glyph, with coordinates relative to the glyph origin and upward positive.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MathGlyphInk {
    /// Glyph advance, consistent with `measure_math`.
    pub advance: f32,
    /// Rightmost extent of the ink.
    pub right: f32,
    /// Highest point of the ink (distance above the baseline).
    pub top: f32,
    /// Leftmost extent of the ink and its height, used to reconstruct the left end of a radical's hook.
    pub left: f32,
    pub left_y: f32,
    /// Lowest point of the hook and its x coordinate.
    pub bottom: f32,
    pub bottom_x: f32,
    /// Left end of the top horizontal stroke, i.e. where the hook meets the bar.
    pub bar_left: f32,
    /// Thickness of the top horizontal stroke; close to 0 when the top is just a pointed tip.
    pub top_thickness: f32,
    /// Stroke thickness of the hook, used to keep the bar and hook the same weight.
    pub stroke_thickness: f32,
}

/// Measure text width using real glyph advances.
pub trait TextMeasurer {
    fn measure(&mut self, text: &str, font_size: f32, font_id: Option<FontId>) -> f32;

    /// Measure math formula glyph width; defaults to ordinary measurement so test measurers need not implement it.
    fn measure_math(&mut self, text: &str, font_size: f32, _italic: bool) -> f32 {
        self.measure(text, font_size, None)
    }

    /// Measure the ink bounds of a math glyph; returns `None` if no outline is available, so the caller falls back to an estimate.
    fn measure_math_ink(
        &mut self,
        _text: &str,
        _font_size: f32,
        _italic: bool,
    ) -> Option<MathGlyphInk> {
        None
    }
}

/// Measurement implementation reusing the shell's shaper and font manager.
pub struct ShaperMeasurer<'a> {
    fonts: &'a FontManager,
    shaper: &'a mut ShaperCache,
    scale: ScaleContext,
    /// Widths of single-character measurements. The editor measures per character when
    /// wrapping lines, so a memo turns millions of shaping-cache lookups into one map hit.
    char_widths: HashMap<(u32, u32, u64), f32>,
}

impl<'a> ShaperMeasurer<'a> {
    pub fn new(fonts: &'a FontManager, shaper: &'a mut ShaperCache) -> Self {
        Self {
            fonts,
            shaper,
            scale: ScaleContext::default(),
            char_widths: HashMap::new(),
        }
    }

    fn math_font(&self, italic: bool) -> FontId {
        let font = if italic {
            self.fonts
                .find_math_italic()
                .or_else(|| self.fonts.find_math())
        } else {
            self.fonts.find_math()
        };
        font.or_else(|| self.fonts.default_font().ok())
            .unwrap_or(FontId(0))
    }

    fn default_font(&self) -> FontId {
        self.fonts.default_font().unwrap_or(FontId(0))
    }

    fn shape_width(&mut self, text: &str, font_size: f32, font_id: Option<FontId>) -> f32 {
        let fallback = self.default_font();
        let shaped = self
            .shaper
            .shape(text, font_size, font_id.unwrap_or(fallback), self.fonts);
        match shaped {
            Ok(value) => value.width,
            Err(_) => 0.0,
        }
    }
}

impl TextMeasurer for ShaperMeasurer<'_> {
    fn measure(&mut self, text: &str, font_size: f32, font_id: Option<FontId>) -> f32 {
        if text.chars().count() == 1 {
            let character = text.chars().next().expect("one char");
            let key = (
                character as u32,
                font_size.to_bits(),
                font_id.unwrap_or(self.default_font()).0,
            );
            if let Some(width) = self.char_widths.get(&key) {
                return *width;
            }
            let width = self.shape_width(text, font_size, font_id);
            self.char_widths.insert(key, width);
            return width;
        }
        self.shape_width(text, font_size, font_id)
    }

    fn measure_math(&mut self, text: &str, font_size: f32, italic: bool) -> f32 {
        let font = self.math_font(italic);
        match self.shaper.shape(text, font_size, font, self.fonts) {
            Ok(value) => value.width,
            Err(_) => 0.0,
        }
    }

    fn measure_math_ink(
        &mut self,
        text: &str,
        font_size: f32,
        italic: bool,
    ) -> Option<MathGlyphInk> {
        let font = self.math_font(italic);
        let shaped = self.shaper.shape(text, font_size, font, self.fonts).ok()?;
        let glyph = shaped.glyphs.first()?;
        let face = self.fonts.face(glyph.font_id)?;
        let mut scaler = self
            .scale
            .builder(face.swash())
            .size(font_size)
            .hint(false)
            .build();
        let outline = scaler.scale_outline(glyph.glyph_id)?;
        let bounds = outline.bounds();
        if bounds.is_empty() {
            return None;
        }
        // Separate the top bar from the other strokes: take only points near the highest point, excluding the diagonal below.
        let threshold = bounds.max.y - bounds.height() * 0.2;
        let bar_points: Vec<_> = outline
            .points()
            .iter()
            .filter(|point| point.y >= threshold)
            .collect();
        let bar_left = bar_points
            .iter()
            .map(|point| point.x)
            .fold(bounds.max.x, f32::min);
        let bar_bottom = bar_points
            .iter()
            .map(|point| point.y)
            .fold(bounds.max.y, f32::min);
        let top_thickness = (bounds.max.y - bar_bottom).max(0.0);
        // The two ends of the hook: the left end uses the highest y among the leftmost outline points, the lowest uses the midpoint of the bottom two points.
        let left = bounds.min.x;
        let left_y = outline
            .points()
            .iter()
            .filter(|point| point.x <= left + 0.35)
            .map(|point| point.y)
            .fold(f32::MIN, f32::max);
        let bottom = bounds.min.y;
        let bottom_points: Vec<_> = outline
            .points()
            .iter()
            .filter(|point| point.y <= bottom + 0.35)
            .collect();
        let bottom_x = bottom_points.iter().map(|point| point.x).sum::<f32>()
            / bottom_points.len().max(1) as f32;
        // The antialiased stroke keeps a subpixel line width, slightly thinner than the glyph's own short bar to avoid a heavy-looking radical.
        let stroke_thickness = (top_thickness * 0.85).max(0.8);
        Some(MathGlyphInk {
            advance: shaped.width,
            right: glyph.x + bounds.max.x,
            top: glyph.y + bounds.max.y,
            left: glyph.x + left,
            left_y: glyph.y + left_y,
            bottom: glyph.y + bottom,
            bottom_x: glyph.x + bottom_x,
            bar_left: glyph.x + bar_left,
            top_thickness,
            stroke_thickness,
        })
    }
}

/// Fallback measurement when no fonts are available, keeping caller logic testable.
pub struct ApproxMeasurer;

impl TextMeasurer for ApproxMeasurer {
    fn measure(&mut self, text: &str, font_size: f32, _font_id: Option<FontId>) -> f32 {
        text.chars()
            .map(|character| {
                if character == ' ' {
                    font_size * 0.22
                } else if character.is_ascii_uppercase() {
                    font_size * 0.72
                } else if "iljtfr.,:;'".contains(character) {
                    font_size * 0.42
                } else if character.is_ascii() {
                    font_size * 0.58
                } else {
                    font_size
                }
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approx_measurer_is_monotonic() {
        let mut measurer = ApproxMeasurer;
        assert!(measurer.measure("abcd", 13.0, None) > measurer.measure("a", 13.0, None));
    }

    #[test]
    fn sqrt_ink_reports_top_bar_geometry() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let mut cache = crate::ShaperCache::new();
        let mut measurer = ShaperMeasurer::new(&manager, &mut cache);
        let Some(ink) = measurer.measure_math_ink("√", 20.0, false) else {
            return;
        };
        assert!(ink.advance > 0.0 && ink.right > 0.0 && ink.top > 0.0);
        assert!(
            ink.top_thickness > 0.0 && ink.bar_left < ink.right,
            "the top of the radical glyph should have a short horizontal stroke: {ink:?}"
        );
        assert!(
            ink.stroke_thickness > 0.0 && ink.stroke_thickness < ink.top_thickness,
            "the stroke width should be slightly thinner than the glyph's own short horizontal stroke: {ink:?}"
        );
        assert!(
            ink.left < ink.bottom_x
                && ink.bottom_x < ink.bar_left
                && ink.left_y > 0.0
                && ink.bottom < 0.0,
            "should recover the left and right endpoints and the lowest point of the hook: {ink:?}"
        );
    }
}
