//! Draw command definitions and buffer reuse.

use rr_core::{Color, FontId, RectI};
use rr_image::RgbaImage;
use std::sync::Arc;

/// Draw command emitted by the UI description within a frame.
#[derive(Debug, Clone)]
pub enum DrawCommand {
    FillRect {
        rect: RectI,
        color: Color,
    },
    RoundRect {
        rect: RectI,
        radius: i32,
        color: Color,
    },
    Line {
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        thickness: i32,
        color: Color,
    },
    /// Uniform-width line segment with subpixel coordinates and coverage-based antialiasing, used for formula symbols.
    SmoothLine {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
        color: Color,
    },
    Image {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        image: Arc<RgbaImage>,
    },
    Text {
        x: i32,
        baseline_y: i32,
        text: String,
        font_size: f32,
        color: Color,
        font_id: Option<FontId>,
        /// Synthetic bold: thickens the outline during rasterization without changing the advance or measured width.
        bold: bool,
        /// Synthetic italic: horizontally shears the glyph relative to the baseline without changing the advance or measured width.
        italic: bool,
        /// Math formula glyph: uses a serif math font (italic variables / upright symbols) rather than the body UI font.
        math: bool,
    },
    ClipPush(RectI),
    ClipPop,
}
