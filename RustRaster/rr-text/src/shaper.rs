//! Uses swash for character-to-glyph mapping and positioning, with per-character font fallback and emoji sequence shaping.

use crate::atlas::GlyphAtlas;
use rr_core::{FontId, Result, RrError};
use rr_font::FontManager;
use std::collections::HashMap;
use swash::shape::ShapeContext;

/// Shaped-text cache limit; when exceeded, the whole table is cleared to avoid unbounded growth in long sessions.
const SHAPE_CACHE_LIMIT: usize = 4096;

fn is_variation_selector(character: char) -> bool {
    matches!(character as u32, 0xFE00..=0xFE0F | 0xE0100..=0xE01EF)
}

fn is_zwj(character: char) -> bool {
    character == '\u{200D}'
}

fn is_skin_tone(character: char) -> bool {
    matches!(character as u32, 0x1F3FB..=0x1F3FF)
}

fn is_regional_indicator(character: char) -> bool {
    matches!(character as u32, 0x1F1E6..=0x1F1FF)
}

fn is_tag(character: char) -> bool {
    matches!(character as u32, 0xE0020..=0xE007F)
}

fn is_keycap(character: char) -> bool {
    character == '\u{20E3}'
}

fn is_emoji_base(character: char) -> bool {
    matches!(
        character as u32,
        0x00A9 | 0x00AE
            | 0x203C
            | 0x2049
            | 0x2122
            | 0x2139
            | 0x2194..=0x21AA
            | 0x231A..=0x231B
            | 0x23E9..=0x23FA
            | 0x2600..=0x27BF
            | 0x2934..=0x2935
            | 0x2B00..=0x2BFF
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
            | 0x1F000..=0x1FAFF
    )
}

fn is_keycap_base(character: char) -> bool {
    character.is_ascii_digit() || matches!(character, '#' | '*')
}

/// Number of characters from `start` that belong to the same emoji sequence.
///
/// Variation selectors, ZWJ, skin-tone modifiers, flags, and tags must be shaped together with the base so the font can use
/// GSUB to replace them with a single composite glyph; shaping character by character would split `❤️‍🔥` into a heart, a blank slot, and a flame.
fn emoji_run_len(chars: &[char], start: usize) -> usize {
    let first = chars[start];
    let keycap_run = is_keycap_base(first)
        && matches!(chars.get(start + 1), Some(c) if is_variation_selector(*c))
        && matches!(chars.get(start + 2), Some(c) if is_keycap(*c));
    if !is_emoji_base(first) && !keycap_run {
        return 1;
    }
    let mut end = start + 1;
    while let Some(&next) = chars.get(end) {
        if is_variation_selector(next) || is_skin_tone(next) || is_keycap(next) || is_tag(next) {
            end += 1;
        } else if is_zwj(next) {
            let mut after = end + 1;
            while matches!(chars.get(after), Some(c) if is_variation_selector(*c)) {
                after += 1;
            }
            if matches!(chars.get(after), Some(c) if is_emoji_base(*c)) {
                end = after + 1;
            } else {
                break;
            }
        } else if end == start + 1 && is_regional_indicator(first) && is_regional_indicator(next) {
            end += 1;
        } else {
            break;
        }
    }
    end - start
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ShapeKey {
    text: String,
    font_size_bits: u32,
    font_id: FontId,
}

/// A positioned glyph with font attribution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapedGlyph {
    pub glyph_id: u16,
    pub font_id: FontId,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
}

/// The result of one shaping pass: the glyph sequence and overall width.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapedText {
    pub glyphs: Vec<ShapedGlyph>,
    pub width: f32,
    pub font_size: f32,
}

impl ShapedText {
    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }
}

/// Holds the swash shaping context and caches shaping results for the same text/size/font.
///
/// Both frame drawing and text measurement go through this shaping; once cached, repeated frames only copy the glyph sequence
/// instead of rebuilding the shape builder character by character.
#[derive(Default)]
pub struct ShaperCache {
    context: ShapeContext,
    cache: HashMap<ShapeKey, ShapedText>,
}

impl ShaperCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn shape(
        &mut self,
        text: &str,
        font_size: f32,
        preferred: FontId,
        manager: &FontManager,
    ) -> Result<ShapedText> {
        let key = ShapeKey {
            text: text.to_owned(),
            font_size_bits: font_size.to_bits(),
            font_id: preferred,
        };
        if let Some(cached) = self.cache.get(&key) {
            return Ok(cached.clone());
        }
        let mut glyphs = Vec::new();
        let mut pen: f32 = 0.0;
        let chars: Vec<char> = text.chars().collect();
        let mut index = 0;

        while index < chars.len() {
            let character = chars[index];
            if character == '\n' || character == '\r' {
                index += 1;
                continue;
            }
            let run_len = emoji_run_len(&chars, index);
            let run: String = chars[index..index + run_len].iter().collect();
            // When variation selectors, ZWJ, or skin-tone modifiers are present, prefer a font with color glyphs,
            // otherwise a regular font may declare support for the base character yet cannot substitute a composite emoji.
            let font_id = if run_len > 1 {
                let probe = if is_keycap_base(character) {
                    '\u{20E3}'
                } else {
                    character
                };
                manager
                    .faces()
                    .iter()
                    .find(|face| face.has_char(probe) && GlyphAtlas::has_color_glyphs(face))
                    .map(|face| face.id)
                    .or_else(|| manager.find_fallback(character))
                    .unwrap_or(preferred)
            } else if manager
                .face(preferred)
                .map_or(false, |face| face.has_char(character))
            {
                // Prefer the face explicitly chosen by the caller (e.g. a real italic) when it has the glyph,
                // otherwise per-character fallback would replace it with the default body font.
                preferred
            } else {
                manager.find_fallback(character).unwrap_or(preferred)
            };
            let face = manager.face(font_id).ok_or_else(|| {
                RrError::Font("no usable face in the font fallback chain".to_owned())
            })?;
            let mut shaper = self.context.builder(face.swash()).size(font_size).build();
            shaper.add_str(&run);
            shaper.shape_with(|cluster| {
                for glyph in cluster.glyphs {
                    glyphs.push(ShapedGlyph {
                        glyph_id: glyph.id,
                        font_id,
                        x: pen + glyph.x,
                        y: glyph.y,
                        advance: glyph.advance,
                    });
                    pen += glyph.advance;
                }
            });
            index += run_len;
        }

        let shaped = ShapedText {
            glyphs,
            width: pen,
            font_size,
        };
        if self.cache.len() >= SHAPE_CACHE_LIMIT {
            self.cache.clear();
        }
        self.cache.insert(key, shaped.clone());
        Ok(shaped)
    }
}

#[cfg(test)]
mod tests {
    use super::ShaperCache;
    use crate::atlas::GlyphAtlas;
    use rr_font::FontManager;

    #[test]
    fn shapes_ascii_text_with_system_font() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let font = manager.default_font().unwrap();
        let mut cache = ShaperCache::new();
        let shaped = cache.shape("Hello", 16.0, font, &manager).unwrap();
        assert!(!shaped.glyphs.is_empty());
        assert!(shaped.width > 0.0);
    }

    #[test]
    fn repeated_text_uses_shape_cache() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let font = manager.default_font().unwrap();
        let mut cache = ShaperCache::new();
        let first = cache.shape("cache hit", 16.0, font, &manager).unwrap();
        let second = cache.shape("cache hit", 16.0, font, &manager).unwrap();
        assert_eq!(first, second);
        assert_eq!(cache.cache.len(), 1);
    }

    #[test]
    fn honors_preferred_face_when_it_has_the_glyph() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let Some(italic) = manager.find_italic() else {
            return;
        };
        let mut cache = ShaperCache::new();
        let shaped = cache.shape("italic", 16.0, italic, &manager).unwrap();
        assert!(
            shaped.glyphs.iter().all(|glyph| glyph.font_id == italic),
            "when the italic face has the glyph it should be used directly, not replaced by the fallback chain"
        );
    }

    #[test]
    fn shapes_emoji_sequences_as_single_glyph() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let Some(font) = manager.find_fallback('❤') else {
            return;
        };
        let Some(face) = manager.face(font) else {
            return;
        };
        if !GlyphAtlas::has_color_glyphs(face) {
            return;
        }
        let mut cache = ShaperCache::new();
        for text in ["❤️‍🔥", "👍🏽"] {
            let shaped = cache.shape(text, 32.0, font, &manager).unwrap();
            assert_eq!(
                shaped.glyphs.len(),
                1,
                "{text} should be composed by the font into a single emoji glyph, not split into base and modifiers"
            );
            assert!(shaped.width > 0.0 && shaped.width < 64.0);
        }
    }

    #[test]
    fn shapes_emoji_through_fallback_font() {
        let Ok(manager) = FontManager::new() else {
            return;
        };
        let Some(font) = manager.find_fallback('😀') else {
            return;
        };
        let mut cache = ShaperCache::new();
        let shaped = cache.shape("😀", 16.0, font, &manager).unwrap();
        assert!(!shaped.glyphs.is_empty());
        assert!(shaped.width > 0.0);
    }
}
