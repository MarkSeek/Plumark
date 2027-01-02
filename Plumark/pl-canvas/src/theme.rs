//! Canvas palette values mirroring `pl_theme` dark colors without a crate cycle.
//!
//! `pl-view::apply_theme_to_commands` maps these exact dark-theme colors to their
//! light-theme counterparts, so canvas chrome automatically follows the app theme
//! while `pl-core` may depend on `pl-canvas` safely.

use rr_core::Color;

pub const INPUT: Color = Color::rgb(38, 42, 52);
pub const BORDER: Color = Color::rgb(48, 52, 62);
pub const ACCENT: Color = Color::rgb(123, 134, 232);
pub const SELECTION_DIM: Color = Color::rgb(62, 70, 122);
pub const CODE_BLOCK_BG: Color = Color::rgb(24, 27, 34);
