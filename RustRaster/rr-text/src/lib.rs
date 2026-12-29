//! rr-text — swash shaping/line breaking, glyph atlas caching, and text layout measurement
//!
//! See plumark.md's layering plan for responsibilities. The first stage supports single lines, greedy wrapping, and per-character font fallback.

pub mod atlas;
#[cfg(windows)]
mod directwrite;
pub mod layout;
pub mod measure;
pub mod shaper;

pub use atlas::{
    uses_swash_embolden, GlyphAtlas, GlyphBitmap, GlyphKey, HIGH_DPI_THRESHOLD,
    SWASH_EMBOLDEN_MIN_WEIGHT,
};
pub use layout::{draw_shaped, wrap, ItalicMode};
pub use measure::{ApproxMeasurer, MathGlyphInk, ShaperMeasurer, TextMeasurer};
pub use shaper::{ShapedGlyph, ShapedText, ShaperCache};
