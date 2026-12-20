//! rr-render — CPU rasterizer: primitives, alpha blending, clipping, frame buffer, and dirty rectangles
//!
//! See plumark.md's layering plan for responsibilities. The render layer depends only on an XRGB8 pixel target and does not call softbuffer directly.

pub mod blend;
pub mod buffer;
pub mod clip;
pub mod glyph;
pub mod primitives;

pub use blend::{over, over_u32};
pub use buffer::PixelTarget;
pub use clip::{ClipStack, Damage};
pub use glyph::{ClearTypeBlend, GlyphShear, TextRenderingParams};
pub use primitives::Rasterizer;
