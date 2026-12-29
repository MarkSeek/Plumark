//! Glyph alpha mask atlas and cache.

use rr_core::{FontId, Result, RrError};
use rr_font::{FontFace, FontManager};
use rr_image::{AlphaImage, GlyphMask, LcdImage, RgbaImage};
use rr_render::ClearTypeBlend;
use std::collections::HashMap;
use swash::scale::image::Content;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::Transform;

#[cfg(windows)]
use crate::directwrite::DwContext;

/// Glyph mask cache limit; when exceeded, the whole table is cleared to avoid unbounded growth from DPI/font-size changes.
const ATLAS_CACHE_LIMIT: usize = 4096;
/// Slight emboldening of regular glyphs to avoid looking too thin at small sizes.
const GLYPH_EMBOLDEN_RATIO: f32 = 0.006;
/// Each synthetic weight step expands the outline proportionally to the physical font size;
/// weight 6 (standard bold) matches the 0.013 ratio, while heavier heading weights grow further.
const WEIGHT_EMBOLDEN_STEP: f32 = 0.00117;
pub(crate) const STANDARD_BOLD_WEIGHT: u8 = 6;
/// Synthetic weights 7..=9 (H1..=H3 headings) always use swash outline emboldening,
/// regardless of DPI or platform backend, avoiding the blur of DirectWrite bold simulation
/// plus bitmap dilation on low-DPI Windows.
pub const SWASH_EMBOLDEN_MIN_WEIGHT: u8 = 7;

/// Whether a synthetic weight must be rasterized through swash outline emboldening at any DPI.
pub const fn uses_swash_embolden(weight: u8) -> bool {
    weight >= SWASH_EMBOLDEN_MIN_WEIGHT
}
const BOLD_EMBOLDEN_MIN: f32 = 0.2;
const BOLD_EMBOLDEN_MAX: f32 = 0.5;
/// DPI scaling at or above this value is treated as high DPI: all platforms use swash grayscale rendering,
/// and DirectWrite is never initialized on Windows, avoiding subpixel color fringing and system blending differences.
pub const HIGH_DPI_THRESHOLD: f32 = 1.5;
/// Tangent of the synthetic italic slant angle (about 11.3°). The transform is applied before outline rasterization,
/// so the mask retains its original antialiasing and does not develop stair-step edges from per-scanline shifting.
pub const ITALIC_SHEAR: f32 = 0.2;

fn embolden_strength(size_px: u32, weight: u8) -> f32 {
    let size = size_px as f32;
    if weight == 0 {
        return size * GLYPH_EMBOLDEN_RATIO;
    }
    let strength = size * (GLYPH_EMBOLDEN_RATIO + WEIGHT_EMBOLDEN_STEP * weight as f32);
    if weight >= STANDARD_BOLD_WEIGHT {
        strength.clamp(BOLD_EMBOLDEN_MIN, BOLD_EMBOLDEN_MAX)
    } else {
        strength.min(BOLD_EMBOLDEN_MAX)
    }
}

/// Glyph cache key: font, glyph id, physical pixel font size, synthetic weight (0..=9), and whether synthetic italics are needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub font_id: FontId,
    pub glyph_id: u16,
    pub size_px: u32,
    pub weight: u8,
    pub oblique: bool,
}

/// A rasterized glyph mask and its offset relative to the baseline.
#[derive(Debug, Clone)]
pub struct GlyphBitmap {
    pub left: i32,
    pub top: i32,
    pub mask: GlyphMask,
}

/// Spread glyph coverage into neighboring pixels to synthesize intermediate weights on the
/// DirectWrite path, where bold simulation only offers an on/off switch.
#[cfg(windows)]
fn embolden_bitmap(bitmap: &mut GlyphBitmap, weight: u8) {
    let spread = match weight {
        0 => return,
        1..=5 => 0.08 * weight as f32,
        _ => 0.15 * (weight - STANDARD_BOLD_WEIGHT) as f32,
    };
    if spread <= 0.0 {
        return;
    }
    let (width, height, channels, src) = match &bitmap.mask {
        GlyphMask::Alpha(image) => (image.width, image.height, 1usize, image.mask.as_slice()),
        GlyphMask::Lcd(image) => (image.width, image.height, 3usize, image.mask.as_slice()),
        GlyphMask::Color(_) => return,
    };
    if width == 0 || height == 0 {
        return;
    }
    let padded_w = width + 2;
    let padded_h = height + 2;
    let mut padded = vec![0u8; padded_w as usize * padded_h as usize * channels];
    for y in 0..height {
        for x in 0..width {
            let from = (y as usize * width as usize + x as usize) * channels;
            let to = ((y + 1) as usize * padded_w as usize + (x + 1) as usize) * channels;
            padded[to..to + channels].copy_from_slice(&src[from..from + channels]);
        }
    }
    let mut out = vec![0u8; padded.len()];
    for y in 0..padded_h {
        for x in 0..padded_w {
            for c in 0..channels {
                let idx = (y as usize * padded_w as usize + x as usize) * channels + c;
                let mut best = padded[idx] as f32;
                for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    if nx >= 0 && nx < padded_w as i32 && ny >= 0 && ny < padded_h as i32 {
                        let neighbor = padded
                            [(ny as usize * padded_w as usize + nx as usize) * channels + c]
                            as f32
                            * spread;
                        best = best.max(neighbor);
                    }
                }
                out[idx] = best.round() as u8;
            }
        }
    }
    bitmap.mask = if channels == 1 {
        GlyphMask::Alpha(AlphaImage::from_mask(padded_w, padded_h, out).expect("mask size matches"))
    } else {
        GlyphMask::Lcd(LcdImage::from_mask(padded_w, padded_h, out).expect("mask size matches"))
    };
    bitmap.left -= 1;
    bitmap.top += 1;
}

/// Cache masks by font/size/glyph; on a hit, text drawing only needs a blit.
/// H1..=H3 weights (7..=9) always use swash outline emboldening and grayscale masks with
/// linear blending, regardless of DPI. Low-DPI Windows uses DirectWrite ClearType masks
/// for the remaining weights; high DPI and non-Windows use swash for everything.
pub struct GlyphAtlas {
    scale_context: ScaleContext,
    cache: HashMap<GlyphKey, GlyphBitmap>,
    #[cfg(windows)]
    directwrite: Option<DwContext>,
    #[cfg(windows)]
    directwrite_attempted: bool,
    dpi_scale: f32,
    blend: ClearTypeBlend,
}

impl Default for GlyphAtlas {
    fn default() -> Self {
        Self {
            scale_context: ScaleContext::default(),
            cache: HashMap::new(),
            // DirectWrite is lazily initialized: dwrite.dll is never loaded at high DPI.
            #[cfg(windows)]
            directwrite: None,
            #[cfg(windows)]
            directwrite_attempted: false,
            dpi_scale: 1.0,
            blend: ClearTypeBlend::linear(),
        }
    }
}

impl GlyphAtlas {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current DPI scale factor.
    pub fn dpi_scale(&self) -> f32 {
        self.dpi_scale
    }

    /// Whether in high-DPI mode: in this mode all platforms use swash rendering.
    pub fn is_high_dpi(&self) -> bool {
        self.dpi_scale >= HIGH_DPI_THRESHOLD
    }

    /// Update the DPI scale factor; after a change, clear the cache and reselect the backend and blending parameters.
    pub fn set_dpi_scale(&mut self, scale: f32) {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        if (self.dpi_scale - scale).abs() <= f32::EPSILON {
            return;
        }
        self.dpi_scale = scale;
        self.clear();
        #[cfg(windows)]
        if self.is_high_dpi() {
            // When returning to high DPI, release the context created at low DPI and never try to initialize it again.
            self.directwrite = None;
            self.blend = ClearTypeBlend::linear();
        } else {
            self.ensure_directwrite();
        }
        #[cfg(not(windows))]
        {
            self.blend = ClearTypeBlend::linear();
        }
    }

    /// Currently active coverage correction parameters. Low-DPI Windows initializes DirectWrite on demand to read system parameters.
    pub fn blend(&mut self) -> ClearTypeBlend {
        #[cfg(windows)]
        if !self.is_high_dpi() {
            self.ensure_directwrite();
        }
        self.blend
    }

    /// Coverage correction for glyphs drawn with `weight`.
    /// Swash-emboldened heading weights use grayscale masks blended linearly at every DPI,
    /// without initializing DirectWrite.
    pub fn blend_for_weight(&mut self, weight: u8) -> ClearTypeBlend {
        if uses_swash_embolden(weight) || self.is_high_dpi() {
            ClearTypeBlend::linear()
        } else {
            self.blend()
        }
    }

    #[cfg(windows)]
    fn ensure_directwrite(&mut self) {
        if self.directwrite_attempted && self.directwrite.is_some() {
            return;
        }
        self.directwrite_attempted = true;
        self.directwrite = DwContext::new();
        self.blend = self
            .directwrite
            .as_ref()
            .map(DwContext::blend)
            .unwrap_or_else(ClearTypeBlend::linear);
    }

    pub fn get_or_render(&mut self, manager: &FontManager, key: GlyphKey) -> Result<&GlyphBitmap> {
        if self.cache.contains_key(&key) {
            return Ok(self.cache.get(&key).expect("cache hit should be present"));
        }
        if self.cache.len() >= ATLAS_CACHE_LIMIT {
            self.clear();
        }
        let bitmap = self.render(manager, key)?;
        self.cache.insert(key, bitmap);
        Ok(self
            .cache
            .get(&key)
            .expect("inserted entry should be present"))
    }

    fn render(&mut self, manager: &FontManager, key: GlyphKey) -> Result<GlyphBitmap> {
        if let Some(face) = manager.face(key.font_id) {
            if Self::has_color_glyphs(face) {
                if let Some(bitmap) = self.render_color_swash(face, key) {
                    return Ok(bitmap);
                }
            }
        }
        #[cfg(windows)]
        if !self.is_high_dpi() && !uses_swash_embolden(key.weight) {
            self.ensure_directwrite();
            if let Some(directwrite) = self.directwrite.as_mut() {
                if let Some(face) = manager.face(key.font_id) {
                    if let Ok(mut bitmap) = directwrite.rasterize(face, key) {
                        embolden_bitmap(&mut bitmap, key.weight);
                        return Ok(bitmap);
                    }
                }
            }
        }
        self.render_swash(manager, key)
    }

    /// Whether a font contains color glyph data: CBDT/sbix bitmap strikes or COLR/CPAL color outlines.
    ///
    /// Windows's seguiemj.ttf has only COLR/CPAL and no color strikes; checking only
    /// color_strikes would send emoji down the monochrome outline path, losing their color.
    pub(crate) fn has_color_glyphs(face: &FontFace) -> bool {
        let font = face.swash();
        font.color_strikes().next().is_some() || font.color_palettes().next().is_some()
    }

    /// Try to render a glyph as a color bitmap; returns None for regular fonts or glyphs without color data.
    fn render_color_swash(&mut self, face: &FontFace, key: GlyphKey) -> Option<GlyphBitmap> {
        let mut scaler = self
            .scale_context
            .builder(face.swash())
            .size(key.size_px as f32)
            .hint(false)
            .build();
        let render = Render::new(&[
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::ColorOutline(0),
        ]);
        let image = render.render(&mut scaler, key.glyph_id)?;
        if image.content != Content::Color {
            return None;
        }
        let bitmap = RgbaImage::from_rgba(
            image.placement.width as u32,
            image.placement.height as u32,
            &image.data,
        )
        .ok()?;
        Some(GlyphBitmap {
            left: image.placement.left,
            top: image.placement.top,
            mask: GlyphMask::Color(bitmap),
        })
    }

    /// swash grayscale rasterization: the fallback path on non-Windows platforms or when DirectWrite is unavailable.
    fn render_swash(&mut self, manager: &FontManager, key: GlyphKey) -> Result<GlyphBitmap> {
        let face = manager
            .face(key.font_id)
            .ok_or_else(|| RrError::Font(format!("Font {:?} is not loaded", key.font_id)))?;
        let mut scaler = self
            .scale_context
            .builder(face.swash())
            .size(key.size_px as f32)
            .hint(true)
            .build();
        let mut render = Render::new(&[Source::Outline]);
        render.embolden(embolden_strength(key.size_px, key.weight));
        if key.oblique {
            // x' = x + slant * y: the baseline (y=0) stays in place and the upper part slants right.
            render.transform(Some(Transform::new(1.0, 0.0, ITALIC_SHEAR, 1.0, 0.0, 0.0)));
        }
        let image = render.render(&mut scaler, key.glyph_id).ok_or_else(|| {
            RrError::Font(format!(
                "Glyph {} failed to rasterize (font {:?})",
                key.glyph_id, key.font_id
            ))
        })?;
        let placement = image.placement;
        let mask = AlphaImage::from_mask(placement.width, placement.height, image.data)?;
        Ok(GlyphBitmap {
            left: placement.left,
            top: placement.top,
            mask: GlyphMask::Alpha(mask),
        })
    }

    pub fn len(&self) -> usize {
        self.cache.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    pub fn clear(&mut self) {
        self.cache.clear();
        self.scale_context = ScaleContext::default();
    }
}

#[cfg(test)]
mod tests {
    use super::{GlyphAtlas, GlyphKey, HIGH_DPI_THRESHOLD, SWASH_EMBOLDEN_MIN_WEIGHT};
    use rr_font::FontManager;
    use rr_image::GlyphMask;
    #[cfg(windows)]
    use rr_render::ClearTypeBlend;

    #[test]
    fn renders_and_caches_glyph_mask() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let font_id = manager.default_font().unwrap();
        let glyph_id = manager.face(font_id).unwrap().swash().charmap().map('A');
        let key = GlyphKey {
            font_id,
            glyph_id,
            size_px: 16,
            weight: 0,
            oblique: false,
        };
        let mut atlas = GlyphAtlas::new();
        let bitmap = atlas.get_or_render(&manager, key).unwrap();
        assert!(bitmap.mask.width() > 0 && bitmap.mask.height() > 0);
        assert_eq!(atlas.len(), 1);
        let _ = atlas.get_or_render(&manager, key).unwrap();
        assert_eq!(atlas.len(), 1);
    }

    #[test]
    fn embolden_strength_grows_with_weight() {
        let regular = super::embolden_strength(20, 0);
        let mut previous = regular;
        for weight in 1..=9 {
            let current = super::embolden_strength(20, weight);
            assert!(
                current > previous,
                "weight {weight} should embolden more than weight {}: {current} vs {previous}",
                weight - 1
            );
            previous = current;
        }
        assert!(
            (super::embolden_strength(20, 6) - 20.0 * 0.013).abs() < 0.001,
            "standard bold weight should match the original bold strength"
        );
    }

    #[test]
    fn heading_weights_increase_glyph_coverage() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let font_id = manager.default_font().unwrap();
        let glyph_id = manager.face(font_id).unwrap().swash().charmap().map('H');
        let mut atlas = GlyphAtlas::new();
        // Keep every weight on the swash grayscale path so coverage is directly comparable.
        atlas.set_dpi_scale(HIGH_DPI_THRESHOLD + 0.5);
        let mut coverage = |weight| {
            let bitmap = atlas
                .get_or_render(
                    &manager,
                    GlyphKey {
                        font_id,
                        glyph_id,
                        size_px: 20,
                        weight,
                        oblique: false,
                    },
                )
                .unwrap();
            bitmap.mask.coverage_sum()
        };
        let regular = coverage(0);
        assert!(regular > 0, "regular glyph should have visible strokes");
        let mut previous = regular;
        for weight in SWASH_EMBOLDEN_MIN_WEIGHT..=9 {
            let current = coverage(weight);
            assert!(
                current > previous,
                "weight {weight} should cover more pixels than the previous weight: {current} vs {previous}"
            );
            previous = current;
        }
    }

    #[test]
    fn heading_weights_use_swash_embolden_at_every_dpi() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let font_id = manager.default_font().unwrap();
        let glyph_id = manager.face(font_id).unwrap().swash().charmap().map('H');
        for dpi in [1.0, HIGH_DPI_THRESHOLD + 0.5] {
            let mut atlas = GlyphAtlas::new();
            atlas.set_dpi_scale(dpi);
            assert_eq!(atlas.blend_for_weight(0), atlas.blend(), "dpi {dpi}");
            let mut previous = 0;
            for weight in SWASH_EMBOLDEN_MIN_WEIGHT..=9 {
                assert!(super::uses_swash_embolden(weight));
                assert_eq!(
                    atlas.blend_for_weight(weight),
                    ClearTypeBlend::linear(),
                    "dpi {dpi}, weight {weight} should be blended linearly"
                );
                let bitmap = atlas
                    .get_or_render(
                        &manager,
                        GlyphKey {
                            font_id,
                            glyph_id,
                            size_px: (26.0 * dpi).round() as u32,
                            weight,
                            oblique: false,
                        },
                    )
                    .unwrap();
                assert!(
                    matches!(bitmap.mask, GlyphMask::Alpha(_)),
                    "dpi {dpi}, weight {weight} should use a swash grayscale mask"
                );
                let coverage = bitmap.mask.coverage_sum();
                // Swash caps emboldening at 0.5, so heavier heading weights may saturate to the same strength at high DPI.
                assert!(
                    coverage > 0 && coverage >= previous,
                    "dpi {dpi}, weight {weight} should stay at least as bold as the previous weight: {coverage} vs {previous}"
                );
                previous = coverage;
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn low_dpi_heading_weights_bypass_directwrite() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let mut atlas = GlyphAtlas::new();
        let _ = atlas.blend();
        if atlas.directwrite.is_none() {
            return;
        }
        let font_id = manager.default_font().unwrap();
        let glyph_id = manager.face(font_id).unwrap().swash().charmap().map('H');
        let render = |atlas: &mut GlyphAtlas, weight| {
            atlas
                .get_or_render(
                    &manager,
                    GlyphKey {
                        font_id,
                        glyph_id,
                        size_px: 26,
                        weight,
                        oblique: false,
                    },
                )
                .unwrap()
                .mask
                .clone()
        };
        assert!(
            matches!(render(&mut atlas, 0), GlyphMask::Lcd(_)),
            "low-DPI body text should still use DirectWrite ClearType masks"
        );
        let mut previous = 0;
        for weight in SWASH_EMBOLDEN_MIN_WEIGHT..=9 {
            let mask = render(&mut atlas, weight);
            assert!(
                matches!(mask, GlyphMask::Alpha(_)),
                "low-DPI heading weight {weight} should use a swash grayscale mask"
            );
            let coverage = mask.coverage_sum();
            assert!(
                coverage > previous,
                "low-DPI heading weight {weight} should embolden more than the previous weight: {coverage} vs {previous}"
            );
            previous = coverage;
        }
    }

    #[test]
    fn oblique_glyph_is_sheared_during_rasterization() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let font_id = manager.default_font().unwrap();
        let glyph_id = manager.face(font_id).unwrap().swash().charmap().map('H');
        let mut atlas = GlyphAtlas::new();
        let mut row_stats = |oblique| {
            let bitmap = atlas
                .get_or_render(
                    &manager,
                    GlyphKey {
                        font_id,
                        glyph_id,
                        size_px: 24,
                        weight: 0,
                        oblique,
                    },
                )
                .unwrap();
            let stats: Vec<(u64, f64)> = match &bitmap.mask {
                GlyphMask::Alpha(image) => (0..image.height)
                    .map(|row| {
                        let (weight, weighted_x) =
                            (0..image.width).fold((0u64, 0.0f64), |(weight, sum), column| {
                                let coverage = image.get(column, row) as u64;
                                (
                                    weight + coverage,
                                    sum + coverage as f64 * (column as f64 + 0.5),
                                )
                            });
                        let center = if weight > 0 {
                            weighted_x / weight as f64
                        } else {
                            0.0
                        };
                        (weight, center)
                    })
                    .collect(),
                GlyphMask::Lcd(image) => (0..image.height)
                    .map(|row| {
                        let (weight, weighted_x) =
                            (0..image.width).fold((0u64, 0.0f64), |(weight, sum), column| {
                                let (red, green, blue) = image.coverage(column, row);
                                let coverage = red as u64 + green as u64 + blue as u64;
                                (
                                    weight + coverage,
                                    sum + coverage as f64 * (column as f64 + 0.5),
                                )
                            });
                        let center = if weight > 0 {
                            weighted_x / weight as f64
                        } else {
                            0.0
                        };
                        (weight, center)
                    })
                    .collect(),
                GlyphMask::Color(_) => Vec::new(),
            };
            (bitmap.left, stats)
        };
        let (regular_left, regular) = row_stats(false);
        let (oblique_left, oblique) = row_stats(true);
        assert!(
            regular.iter().map(|row| row.0).sum::<u64>() > 0,
            "regular glyph should have visible strokes"
        );
        assert!(
            oblique.iter().map(|row| row.0).sum::<u64>() > 0,
            "italic glyph should have visible strokes"
        );
        assert!(
            regular != oblique || regular_left != oblique_left,
            "the italic mask's coverage distribution should differ from the regular mask"
        );
        let visible: Vec<(usize, f64)> = oblique
            .iter()
            .enumerate()
            .filter(|(_, row)| row.0 > 0)
            .map(|(index, row)| (index, row.1))
            .collect();
        assert!(
            visible.len() >= 4,
            "glyph should be tall enough to judge the slant direction"
        );
        let band = (visible.len() / 4).max(1);
        let mean_center = |rows: &[(usize, f64)]| {
            rows.iter().map(|(_, center)| *center).sum::<f64>() / rows.len() as f64
        };
        let top = mean_center(&visible[..band]);
        let bottom = mean_center(&visible[visible.len() - band..]);
        assert!(
            top > bottom + 0.5,
            "the upper part of the italic glyph should slant right: top={top}, bottom={bottom}"
        );
    }

    #[test]
    fn emoji_glyphs_use_color_layers_when_available() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let mut atlas = GlyphAtlas::new();
        for character in ['😀', '👍', '🙏', '❤', '✅', '❌', '☀', '🔥'] {
            let Some(font_id) = manager.find_fallback(character) else {
                continue;
            };
            let Some(face) = manager.face(font_id) else {
                continue;
            };
            if !GlyphAtlas::has_color_glyphs(face) {
                continue;
            }
            let glyph_id = face.swash().charmap().map(character);
            assert_ne!(
                glyph_id, 0,
                "emoji font should contain the {character} glyph"
            );
            let bitmap = atlas
                .get_or_render(
                    &manager,
                    GlyphKey {
                        font_id,
                        glyph_id,
                        size_px: 32,
                        weight: 0,
                        oblique: false,
                    },
                )
                .unwrap();
            assert!(
                matches!(bitmap.mask, GlyphMask::Color(_)),
                "{character} should use a color glyph rather than a monochrome outline"
            );
            assert!(bitmap.mask.coverage_sum() > 0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn directwrite_produces_cleartype_subpixel_mask() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let mut atlas = GlyphAtlas::new();
        // At low DPI DirectWrite is lazily initialized; fetch the blending parameters first to trigger initialization.
        let _ = atlas.blend();
        if atlas.directwrite.is_none() {
            return;
        }
        let font_id = manager.default_font().unwrap();
        let glyph_id = manager.face(font_id).unwrap().swash().charmap().map('A');
        let bitmap = atlas
            .get_or_render(
                &manager,
                GlyphKey {
                    font_id,
                    glyph_id,
                    size_px: 24,
                    weight: 0,
                    oblique: false,
                },
            )
            .unwrap();
        let GlyphMask::Lcd(mask) = &bitmap.mask else {
            panic!("on Windows a DirectWrite ClearType mask should be used");
        };
        assert!(mask.width > 0 && mask.height > 0);
        let has_subpixel_variation = (0..mask.height).any(|row| {
            (0..mask.width).any(|column| {
                let (red, green, blue) = mask.coverage(column, row);
                red != green || green != blue
            })
        });
        assert!(
            has_subpixel_variation,
            "the ClearType mask should have R/G/B subpixel variation"
        );
    }

    #[test]
    fn changing_dpi_clears_glyph_cache() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let font_id = manager.default_font().unwrap();
        let glyph_id = manager.face(font_id).unwrap().swash().charmap().map('A');
        let key = GlyphKey {
            font_id,
            glyph_id,
            size_px: 16,
            weight: 0,
            oblique: false,
        };
        let mut atlas = GlyphAtlas::new();
        let _ = atlas.get_or_render(&manager, key).unwrap();
        assert!(!atlas.is_empty());
        let high_dpi = HIGH_DPI_THRESHOLD + 0.5;
        atlas.set_dpi_scale(high_dpi);
        assert!(
            atlas.is_empty(),
            "mask cache from the old backend should be discarded after a DPI change"
        );
        assert_eq!(atlas.dpi_scale(), high_dpi);
    }

    #[cfg(windows)]
    #[test]
    fn high_dpi_never_initializes_directwrite() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let font_id = manager.default_font().unwrap();
        let glyph_id = manager.face(font_id).unwrap().swash().charmap().map('A');
        let mut atlas = GlyphAtlas::new();
        atlas.set_dpi_scale(HIGH_DPI_THRESHOLD + 0.5);
        assert!(atlas.is_high_dpi());
        assert_eq!(atlas.blend(), ClearTypeBlend::linear());
        assert!(atlas.directwrite.is_none());
        let bitmap = atlas
            .get_or_render(
                &manager,
                GlyphKey {
                    font_id,
                    glyph_id,
                    size_px: 16,
                    weight: 0,
                    oblique: false,
                },
            )
            .unwrap();
        assert!(
            matches!(bitmap.mask, GlyphMask::Alpha(_)),
            "high DPI should use the swash grayscale mask"
        );
        assert!(
            atlas.directwrite.is_none(),
            "high DPI should not initialize DirectWrite"
        );
    }

    #[cfg(windows)]
    #[test]
    fn low_dpi_after_high_dpi_restores_cleartype() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let font_id = manager.default_font().unwrap();
        let glyph_id = manager.face(font_id).unwrap().swash().charmap().map('A');
        let mut atlas = GlyphAtlas::new();
        atlas.set_dpi_scale(HIGH_DPI_THRESHOLD + 0.5);
        atlas.set_dpi_scale(1.0);
        assert!(!atlas.is_high_dpi());
        let _ = atlas.blend();
        if atlas.directwrite.is_none() {
            return;
        }
        let bitmap = atlas
            .get_or_render(
                &manager,
                GlyphKey {
                    font_id,
                    glyph_id,
                    size_px: 16,
                    weight: 0,
                    oblique: false,
                },
            )
            .unwrap();
        assert!(
            matches!(bitmap.mask, GlyphMask::Lcd(_)),
            "returning to low DPI should restore the ClearType mask"
        );
    }
}
