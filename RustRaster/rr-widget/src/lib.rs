//! rr-widget — Basic widgets: Button/Label/Input/Scroll, composed on top of Frame
//!
//! See plumark.md's layering plan for responsibilities. Widgets have no persistent tree; each frame re-emits commands from state.

pub mod button;
pub mod context;
pub mod label;
pub mod panel;
pub mod scroll;
pub mod text_input;

pub use button::button;
pub use context::WidgetCtx;
pub use label::label;
pub use panel::panel;
pub use scroll::{begin_scroll, end_scroll};
pub use text_input::text_input;
