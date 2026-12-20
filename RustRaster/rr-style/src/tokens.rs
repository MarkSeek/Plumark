//! Style token definitions.

use rr_core::Color;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeTokens {
    pub background: Color,
    pub surface: Color,
    pub surface_hovered: Color,
    pub border: Color,
    pub text: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub font_size: f32,
    pub padding: f32,
    pub radius: i32,
}
