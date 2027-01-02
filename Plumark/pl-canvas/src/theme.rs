//! Canvas palette values mirroring `pl_theme` dark colors without a crate cycle.
//!
//! `pl-view::apply_theme_to_commands` maps these exact dark-theme colors to their
//! light-theme counterparts, so canvas chrome automatically follows the app theme
//! while `pl-core` may depend on `pl-canvas` safely.
//!
//! Scene colors are stored in their light-theme form (dark ink and pastel fills);
//! `resolve_stroke` / `resolve_fill` convert them to light-ink equivalents when the
//! canvas is drawn on a dark background, so elements stay readable in both themes.

use rr_core::Color;

use crate::model::{Rgba, FILL_PALETTE, STROKE_PALETTE};

pub const INPUT: Color = Color::rgb(38, 42, 52);
pub const ELEVATED: Color = Color::rgb(34, 37, 45);
pub const BORDER: Color = Color::rgb(48, 52, 62);
pub const TEXT: Color = Color::rgb(245, 246, 248);
pub const TEXT_MUTED: Color = Color::rgb(135, 142, 158);
pub const ACCENT: Color = Color::rgb(123, 134, 232);
pub const CODE_BLOCK_BG: Color = Color::rgb(24, 27, 34);
/// Translucent frame marquee fill so shapes underneath stay visible while box-selecting.
pub const MARQUEE_FILL: Color = Color::rgba(123, 134, 232, 56);
/// Excalidraw-style red alignment guides shown while snapping to other elements.
pub const SNAP_GUIDE: Color = Color::rgb(224, 90, 90);

/// Excalidraw-style stroke palette for dark backgrounds: light ink and brighter accents.
pub const STROKE_PALETTE_DARK: [Rgba; 6] = [
    0xffe3e3e3, 0xffff8787, 0xff69db7c, 0xff74c0fc, 0xffffd43b, 0xffda77f2,
];

/// Muted dark backgrounds paired with `STROKE_PALETTE_DARK` so light ink stays legible.
pub const FILL_PALETTE_DARK: [Option<Rgba>; 6] = [
    None,
    Some(0xff6b2b2b),
    Some(0xff2b5d3a),
    Some(0xff1e3a5f),
    Some(0xff665a1e),
    Some(0xff4a2e63),
];

/// Map a stored stroke color to the canvas background it is drawn on.
/// Palette colors switch to their dark-theme variant; custom colors pass through.
pub fn resolve_stroke(color: Rgba, dark: bool) -> Rgba {
    if !dark {
        return color;
    }
    STROKE_PALETTE
        .iter()
        .position(|&candidate| candidate == color)
        .map(|index| STROKE_PALETTE_DARK[index])
        .unwrap_or(color)
}

/// Map a stored fill color to the canvas background it is drawn on.
/// Palette colors switch to their dark-theme variant; custom colors pass through.
pub fn resolve_fill(fill: Option<Rgba>, dark: bool) -> Option<Rgba> {
    let color = fill?;
    if !dark {
        return Some(color);
    }
    match FILL_PALETTE
        .iter()
        .position(|&candidate| candidate == Some(color))
    {
        Some(index) => FILL_PALETTE_DARK[index],
        None => Some(color),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_theme_uses_light_default_stroke() {
        let dark = resolve_stroke(STROKE_PALETTE[0], true);
        assert_eq!(dark, STROKE_PALETTE_DARK[0]);
        let color = Color::from_rgba_u32(dark);
        assert!(color.r > 200 && color.g > 200 && color.b > 200);
        assert_eq!(resolve_stroke(STROKE_PALETTE[0], false), STROKE_PALETTE[0]);
    }

    #[test]
    fn dark_theme_maps_fill_palette_and_keeps_custom_colors() {
        assert_eq!(resolve_fill(FILL_PALETTE[2], true), FILL_PALETTE_DARK[2]);
        assert_eq!(resolve_fill(FILL_PALETTE[2], false), FILL_PALETTE[2]);
        assert_eq!(resolve_fill(None, true), None);
        let custom = 0xff123456;
        assert_eq!(resolve_stroke(custom, true), custom);
        assert_eq!(resolve_fill(Some(custom), true), Some(custom));
    }

    #[test]
    fn marquee_fill_is_translucent() {
        assert!(MARQUEE_FILL.a > 0 && MARQUEE_FILL.a < 120);
    }
}
