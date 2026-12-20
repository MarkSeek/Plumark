//! Formula layout results: primitives and box-model dimensions decoupled from the drawing backend.

/// A positioned glyph. Coordinates take the left edge of the formula box as the x origin
/// and the baseline as the y origin, with y increasing downward.
#[derive(Debug, Clone, PartialEq)]
pub struct MathGlyph {
    pub x: f32,
    pub baseline: f32,
    pub text: String,
    pub font_size: f32,
    pub italic: bool,
}

/// A horizontal rule, used for fraction bars and the overline of a square root.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MathRule {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A uniform-thickness line segment, used to hand-draw the hook of a square root.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MathStroke {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub thickness: f32,
}

/// The result of one formula layout. `ascent`/`descent` give the space to reserve
/// above and below the baseline.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MathLayout {
    pub glyphs: Vec<MathGlyph>,
    pub rules: Vec<MathRule>,
    pub strokes: Vec<MathStroke>,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}
