//! Submit the Frame command buffer to the rasterizer.

use crate::commands::DrawCommand;
use rr_core::{FontId, Result};
use rr_font::FontManager;
use rr_render::Rasterizer;
use rr_text::{draw_shaped, GlyphAtlas, ItalicMode, ShaperCache};

/// Resolve the font and italic rendering strategy actually used by a text command.
///
/// Italic text with no font specified prefers a real italic face; such a face usually covers only Latin characters,
/// so fallback glyphs such as Chinese are synthesized as italic per glyph during rasterization.
fn resolve_text_font(
    italic: bool,
    font_id: Option<FontId>,
    default_font: FontId,
    italic_face: Option<FontId>,
) -> (FontId, ItalicMode) {
    match (italic, font_id) {
        (true, None) => match italic_face {
            Some(face) => (face, ItalicMode::RealFace(face)),
            None => (default_font, ItalicMode::Synthetic),
        },
        // When the explicitly specified font is already a real italic face, do not synthesize italics again.
        (true, Some(id)) if Some(id) == italic_face => (id, ItalicMode::Off),
        (true, Some(id)) => (id, ItalicMode::Synthetic),
        (false, id) => (id.unwrap_or(default_font), ItalicMode::Off),
    }
}

/// Resolve math formula glyphs: variables use a serif italic face, operators/digits use a serif upright face.
/// Kept separate from body italics to avoid rendering formulas in a sans-serif UI font.
fn resolve_math_font(
    italic: bool,
    default_font: FontId,
    math_face: Option<FontId>,
    math_italic_face: Option<FontId>,
) -> (FontId, ItalicMode) {
    if italic {
        match math_italic_face.or(math_face) {
            Some(face) => (face, ItalicMode::RealFace(face)),
            None => (default_font, ItalicMode::Synthetic),
        }
    } else {
        (
            math_face.or(math_italic_face).unwrap_or(default_font),
            ItalicMode::Off,
        )
    }
}

/// Execute draw commands in registration order; text commands are shaped here and go through the glyph atlas cache.
pub fn render_commands(
    rasterizer: &mut Rasterizer<'_>,
    commands: &[DrawCommand],
    fonts: &FontManager,
    shaper: &mut ShaperCache,
    atlas: &mut GlyphAtlas,
) -> Result<()> {
    let default_font = fonts.default_font()?;
    // Latin characters use a real italic face for glyph quality; characters falling back to the regular font still need synthetic italics.
    let italic_face = fonts.find_italic();
    // Math formulas select faces independently: both upright and italic are serif, distinct from the body UI font.
    let math_face = fonts.find_math();
    let math_italic_face = fonts.find_math_italic();
    for command in commands {
        match command {
            DrawCommand::FillRect { rect, color } => rasterizer.fill_rect(*rect, *color),
            DrawCommand::RoundRect {
                rect,
                radius,
                color,
            } => rasterizer.fill_round_rect(*rect, *radius, *color),
            DrawCommand::Line {
                x0,
                y0,
                x1,
                y1,
                thickness,
                color,
            } => rasterizer.stroke_line(*x0, *y0, *x1, *y1, *thickness, *color),
            DrawCommand::SmoothLine {
                x0,
                y0,
                x1,
                y1,
                thickness,
                color,
            } => rasterizer.stroke_line_smooth(*x0, *y0, *x1, *y1, *thickness, *color),
            DrawCommand::FillPolygon { points, color } => rasterizer.fill_polygon(points, *color),
            DrawCommand::Image {
                x,
                y,
                width,
                height,
                image,
            } => rasterizer.blit_image_scaled(*x, *y, *width, *height, image),
            DrawCommand::Text {
                x,
                baseline_y,
                text,
                font_size,
                color,
                font_id,
                weight,
                italic,
                math,
            } => {
                let (resolved, italic_mode) = if *math {
                    resolve_math_font(*italic, default_font, math_face, math_italic_face)
                } else {
                    resolve_text_font(*italic, *font_id, default_font, italic_face)
                };
                let shaped = shaper.shape(text, *font_size, resolved, fonts)?;
                draw_shaped(
                    rasterizer,
                    &shaped,
                    *x,
                    *baseline_y,
                    *color,
                    *weight,
                    italic_mode,
                    fonts,
                    atlas,
                )?;
            }
            DrawCommand::ClipPush(rect) => rasterizer.push_clip(*rect),
            DrawCommand::ClipPop => rasterizer.pop_clip(),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{resolve_math_font, resolve_text_font};
    use rr_core::FontId;
    use rr_text::ItalicMode;

    #[test]
    fn italic_uses_real_face_with_fallback_shear() {
        let default = FontId::new(1);
        let italic = FontId::new(2);
        let (resolved, mode) = resolve_text_font(true, None, default, Some(italic));
        assert_eq!(resolved, italic);
        assert_eq!(mode, ItalicMode::RealFace(italic));
    }

    #[test]
    fn italic_falls_back_to_shear_without_real_face() {
        let default = FontId::new(1);
        let (resolved, mode) = resolve_text_font(true, None, default, None);
        assert_eq!(resolved, default);
        assert_eq!(mode, ItalicMode::Synthetic);
    }

    #[test]
    fn explicit_real_italic_face_is_not_obliqued_twice() {
        let default = FontId::new(1);
        let italic = FontId::new(2);
        let (resolved, mode) = resolve_text_font(true, Some(italic), default, Some(italic));
        assert_eq!(resolved, italic);
        assert_eq!(mode, ItalicMode::Off);
    }

    #[test]
    fn explicit_font_keeps_its_identity() {
        let default = FontId::new(1);
        let explicit = FontId::new(3);
        let (resolved, mode) =
            resolve_text_font(false, Some(explicit), default, Some(FontId::new(2)));
        assert_eq!(resolved, explicit);
        assert_eq!(mode, ItalicMode::Off);
    }

    #[test]
    fn math_italic_prefers_serif_math_face() {
        let default = FontId::new(1);
        let math = FontId::new(3);
        let math_italic = FontId::new(4);
        let (resolved, mode) = resolve_math_font(true, default, Some(math), Some(math_italic));
        assert_eq!(resolved, math_italic);
        assert_eq!(mode, ItalicMode::RealFace(math_italic));
    }

    #[test]
    fn math_upright_uses_serif_math_face() {
        let default = FontId::new(1);
        let math = FontId::new(3);
        let (resolved, mode) = resolve_math_font(false, default, Some(math), Some(FontId::new(4)));
        assert_eq!(resolved, math);
        assert_eq!(mode, ItalicMode::Off);
    }

    #[test]
    fn math_falls_back_to_synthetic_when_no_serif_face() {
        let default = FontId::new(1);
        let (resolved, mode) = resolve_math_font(true, default, None, None);
        assert_eq!(resolved, default);
        assert_eq!(mode, ItalicMode::Synthetic);
    }
}
