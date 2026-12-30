//! rr-widget — Basic widgets: Button/Label/Input/Scroll, composed on top of Frame
//!
//! See plumark.md's layering plan for responsibilities. Widgets have no persistent tree; each frame re-emits commands from state.

pub mod button;
pub mod context;
pub mod dialog;
pub mod label;
pub mod menu;
pub mod panel;
pub mod primitives;
pub mod scroll;
pub mod text_input;

pub use button::{button, draw_button, paint_hover_background, ButtonStyle};
pub use context::WidgetCtx;
pub use dialog::{draw_dialog_shell, place_dialog, place_popup, DialogStyle, PopupPlacement};
pub use label::label;
pub use menu::{
    draw_menu, draw_menu_shell, menu_height, menu_item_baseline, MenuItem, MenuItemTrailing,
    MenuStyle,
};
pub use primitives::{
    caret, caret_bounds, centered_baseline, centered_text_x, dot, ellipsize_text,
    ellipsize_text_measured, hline, ink_baseline, outlined_panel, paint_highlight_spans,
    paint_line_highlights, panel, rich_text, rich_text_measured, scrollbar, text,
    text_band_for_baseline, thin_scrollbar, vline, HighlightRange, HighlightSpan,
};
pub use rr_core::text::{
    TextBuffer, TextInput, TextInputLayout, TextInputLayoutCache, TextPointerState,
};
pub use scroll::{
    begin_scroll, draw_scrollbar, draw_scrollbar_for_viewport, draw_scrollbar_with_hit, end_scroll,
    ensure_visible, scrollbar_click_scroll_y, scrollbar_drag_scroll_y, scrollbar_geometry,
    scrollbar_hit, visible_row_range, ScrollbarGeometry, ScrollbarStyle,
};
pub use text_input::{
    apply_text_click, approx_measurer, approx_text_width, approx_wrap_text, caret_with_ime,
    draw_text_input, handle_text_clipboard_key, handle_text_key, handle_text_pointer_down,
    hit_text_input, hit_text_input_or_measure, layout_text_input, outlined_text_input,
    paint_text_input, update_text_drag, OutlinedInputStyle, TextClipboard, TextInputMode,
    TextInputStyle,
};
