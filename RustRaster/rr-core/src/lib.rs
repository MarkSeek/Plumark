//! rr-core — Core types and traits: geometry, color, IDs, and cache version keys.
//!
//! See plumark.md's layering plan for responsibilities.

pub mod color;
pub mod error;
pub mod geometry;
pub mod id;
pub mod scroll;
pub mod text;

pub use color::{Color, PremultipliedColor};
pub use error::{Result, RrError};
pub use geometry::{EdgeInsets, Rect, RectI, Size, Vec2};
pub use id::{FontId, VersionKey, WidgetId};
pub use scroll::{
    ensure_visible, scrollbar_click_scroll_y, scrollbar_drag_scroll_y, scrollbar_geometry,
    ScrollbarGeometry, SCROLL_MIN_THUMB, SCROLL_TRACK_MARGIN,
};
pub use text::{TextPointerState, TextSelection};
