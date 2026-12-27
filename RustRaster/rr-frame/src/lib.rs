//! rr-frame — Frame API: draw command emission, hit-region registration, and clip/transform stacks
//!
//! See plumark.md's layering plan for responsibilities. Currently implements draw command buffering, hit registration, and submission.

pub mod commands;
pub mod frame;
pub mod hit;
pub mod render;
pub mod scale;

pub use commands::{DrawCommand, BOLD_WEIGHT, MAX_TEXT_WEIGHT};
pub use frame::Frame;
pub use hit::{HitMap, HitRegion};
pub use render::render_commands;
pub use scale::{scale_commands, scale_hit_regions, scale_rect, scale_value};
