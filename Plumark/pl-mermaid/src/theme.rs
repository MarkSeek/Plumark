//! Theme colors for diagram rendering, assembled by pl-view from `pl-theme` tokens.

use rr_core::Color;

/// Fill and stroke colors used across all diagram kinds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MermaidTheme {
    /// Default node interior fill.
    pub node_fill: Color,
    /// Default node outline.
    pub node_stroke: Color,
    /// Label text color.
    pub text: Color,
    /// Edge and connector color.
    pub line: Color,
    /// Accent used for highlighted elements such as sequence activation bars.
    pub accent: Color,
    /// Diagram background band drawn behind the whole figure.
    pub band: Color,
}

impl MermaidTheme {
    /// A light-theme default, also used by unit tests.
    pub fn light() -> Self {
        Self {
            node_fill: Color::new(238, 243, 250, 255),
            node_stroke: Color::new(130, 150, 180, 255),
            text: Color::new(40, 44, 52, 255),
            line: Color::new(110, 122, 140, 255),
            accent: Color::new(66, 133, 244, 255),
            band: Color::new(248, 250, 253, 255),
        }
    }
}

impl Default for MermaidTheme {
    fn default() -> Self {
        Self::light()
    }
}

/// Slice colors for pie charts, cycled in order.
pub const PIE_PALETTE: [Color; 8] = [
    Color::new(66, 133, 244, 255),
    Color::new(52, 168, 83, 255),
    Color::new(251, 188, 5, 255),
    Color::new(234, 67, 53, 255),
    Color::new(142, 124, 195, 255),
    Color::new(0, 172, 193, 255),
    Color::new(255, 112, 67, 255),
    Color::new(96, 125, 139, 255),
];
