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
pub use rr_core::text::{
    TextBuffer, TextInput, TextInputLayout, TextInputLayoutCache, TextPointerState,
};
pub use scroll::{begin_scroll, end_scroll};
pub use text_input::{
    apply_text_click, approx_measurer, approx_text_width, approx_wrap_text, caret, caret_with_ime,
    draw_text_input, handle_text_clipboard_key, handle_text_key, handle_text_pointer_down,
    hit_text_input, hit_text_input_or_measure, layout_text_input, paint_text_input,
    update_text_drag, TextClipboard, TextInputMode, TextInputStyle,
};
