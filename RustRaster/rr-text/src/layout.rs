//! Text wrapping and drawing.

use crate::{
    atlas::{GlyphAtlas, GlyphKey},
    shaper::{ShapedText, ShaperCache},
};
use rr_core::{Color, FontId, Result};
use rr_font::FontManager;
use rr_image::GlyphMask;
use rr_render::{GlyphShear, Rasterizer};

/// Greedily wrap text by maximum width, returning the shaped result for each line.
pub fn wrap(
    text: &str,
    font_size: f32,
    max_width: f32,
    font_id: FontId,
    manager: &FontManager,
    shaper: &mut ShaperCache,
) -> Result<Vec<ShapedText>> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut current = String::new();
        let mut current_width = 0.0f32;
        for character in paragraph.chars() {
            let mut buffer = [0u8; 4];
            let piece = character.encode_utf8(&mut buffer);
            let measured = shaper.shape(piece, font_size, font_id, manager)?;
            if !current.is_empty() && current_width + measured.width > max_width {
                let shaped = shaper.shape(&current, font_size, font_id, manager)?;
                lines.push(shaped);
                current.clear();
                current_width = 0.0;
            }
            current.push(character);
            current_width += measured.width;
        }
        let shaped = shaper.shape(&current, font_size, font_id, manager)?;
        lines.push(shaped);
    }
    Ok(lines)
}

/// Italic rendering strategy. A real italic face usually covers only Latin characters, with other glyphs falling back to
/// the regular font, so synthetic italics must be applied per glyph during rasterization.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ItalicMode {
    /// Do not render italics.
    Off,
    /// No italic face is available; synthesize italics uniformly for all glyphs.
    Synthetic,
    /// Use a real italic face; only glyphs falling back to other faces are synthesized as italic.
    RealFace(FontId),
}

/// Decide whether to synthesize italics based on the glyph's face: real italic glyphs are already slanted.
fn glyph_oblique(mode: ItalicMode, font_id: FontId) -> bool {
    match mode {
        ItalicMode::Off => false,
        ItalicMode::Synthetic => true,
        ItalicMode::RealFace(italic_face) => font_id != italic_face,
    }
}

/// Draw shaped text onto the rasterizer at the given baseline position.
pub fn draw_shaped(
    rasterizer: &mut Rasterizer<'_>,
    shaped: &ShapedText,
    origin_x: i32,
    baseline_y: i32,
    color: Color,
    weight: u8,
    italic: ItalicMode,
    manager: &FontManager,
    atlas: &mut GlyphAtlas,
) -> Result<()> {
    let size_px = shaped.font_size.round().max(1.0) as u32;
    let blend = atlas.blend_for_weight(weight);
    for glyph in &shaped.glyphs {
        let key = GlyphKey {
            font_id: glyph.font_id,
            glyph_id: glyph.glyph_id,
            size_px,
            weight,
            oblique: glyph_oblique(italic, glyph.font_id),
        };
        let bitmap = atlas.get_or_render(manager, key)?;
        let x = origin_x + glyph.x.round() as i32 + bitmap.left;
        let y = baseline_y + glyph.y.round() as i32 - bitmap.top;
        // Shearing is already applied during mask rasterization, so blit just copies the bitmap as-is.
        let shear = GlyphShear::NONE;
        match &bitmap.mask {
            GlyphMask::Alpha(mask) => rasterizer.blit_alpha_mask(x, y, mask, color, &blend, shear),
            GlyphMask::Lcd(mask) => rasterizer.blit_lcd_mask(x, y, mask, color, &blend, shear),
            GlyphMask::Color(image) => rasterizer.blit_image(x, y, image),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{glyph_oblique, ItalicMode};
    use rr_core::FontId;

    #[test]
    fn real_italic_face_obliques_only_fallback_glyphs() {
        let italic_face = FontId::new(9);
        let fallback_face = FontId::new(2);
        assert!(glyph_oblique(
            ItalicMode::RealFace(italic_face),
            fallback_face
        ));
        assert!(!glyph_oblique(
            ItalicMode::RealFace(italic_face),
            italic_face
        ));
    }

    #[test]
    fn synthetic_mode_obliques_every_glyph() {
        assert!(glyph_oblique(ItalicMode::Synthetic, FontId::new(1)));
    }

    #[test]
    fn off_mode_never_obliques() {
        assert!(!glyph_oblique(ItalicMode::Off, FontId::new(1)));
    }
}
