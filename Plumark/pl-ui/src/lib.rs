//! pl-ui — application-level composite widgets: file tree sidebar, tab bar,
//! toolbar, status bar, command palette
//!
//! See plumark.md for the layering plan and responsibilities.

pub mod block_handle;
pub mod canvas_context_menu;
pub mod canvas_properties;
pub mod chat;
pub mod chat_history;
pub mod chrome;
pub mod code_block;
pub mod context_menu;
pub mod emoji_picker;
pub mod icons;
pub mod link;
pub mod primitives;
pub mod search_dialog;
pub mod selection_toolbar;
pub mod settings_dialog;
pub mod sidebar;
pub mod slash_menu;
pub mod tree_menu;

use pl_core::{ids, AppState, LinkEditField, SettingId, PANEL_INSET, SIDEBAR_X};
use rr_core::{text::TextInput, RectI, WidgetId};
use rr_text::TextMeasurer;
use rr_widget::{hit_text_input_or_measure, TextInputStyle};

/// Logical-pixel rectangle of the left column.
pub fn sidebar_rect(state: &AppState) -> RectI {
    RectI::new(
        SIDEBAR_X,
        PANEL_INSET,
        (state.sidebar_width - 1).max(0),
        (state.canvas_height() - PANEL_INSET * 2).max(0),
    )
}

/// Logical-pixel rectangle of the right-hand Chat column.
pub fn chat_panel_rect(state: &AppState) -> RectI {
    let chat_x = state.canvas_width() - state.effective_chat_width();
    RectI::new(
        chat_x,
        PANEL_INSET,
        (state.effective_chat_width() - PANEL_INSET).max(0),
        (state.canvas_height() - PANEL_INSET * 2).max(0),
    )
}

/// Shared text buffer, style, and rectangle of a [`TextInput`] identified by `id`.
///
/// Drawing and pointer hit testing derive from the same geometry and style, so caret placement,
/// double-click word selection, and drag selection stay aligned with the rendered glyphs.
pub fn input_binding(
    state: &AppState,
    id: WidgetId,
) -> Option<(&TextInput, TextInputStyle, RectI)> {
    match id {
        ids::SEARCH_INPUT => Some(search_dialog::input_binding(state)),
        ids::SETTINGS_SEARCH_INPUT => Some(settings_dialog::search_binding(state)),
        ids::SETTINGS_LLM_BASE_URL => {
            settings_dialog::llm_input_binding(state, SettingId::LlmBaseUrl)
        }
        ids::SETTINGS_LLM_API_KEY => {
            settings_dialog::llm_input_binding(state, SettingId::LlmApiKey)
        }
        ids::SETTINGS_LLM_MODEL => settings_dialog::llm_input_binding(state, SettingId::LlmModel),
        ids::EMOJI_SEARCH_INPUT => Some(emoji_picker::input_binding(state)),
        ids::CHAT_HISTORY_SEARCH_INPUT => {
            Some(chat_history::search_binding(state, chat_panel_rect(state)))
        }
        ids::LINK_DIALOG_LABEL_INPUT => link::field_binding(state, LinkEditField::Label),
        ids::LINK_DIALOG_DESTINATION_INPUT => {
            link::field_binding(state, LinkEditField::Destination)
        }
        _ => None,
    }
}

/// Byte offset in a shared [`TextInput`] for a click in design coordinates.
pub fn input_cursor_at(
    state: &AppState,
    id: WidgetId,
    point: (i32, i32),
    measurer: &mut dyn TextMeasurer,
) -> usize {
    if id == ids::TREE_EDIT {
        return sidebar::tree_edit_cursor_at(
            state,
            sidebar::tree_viewport(sidebar_rect(state), state),
            measurer,
            point.0,
        )
        .unwrap_or(0);
    }
    input_binding(state, id).map_or(0, |(input, style, rect)| {
        hit_text_input_or_measure(input, &style, rect, point, measurer)
    })
}

pub use canvas_context_menu::draw_canvas_context_menu;
pub use chat::{
    chat_input_rect, chat_input_resize_rect, chat_input_style, chat_input_text_rect,
    chat_input_visible_lines, chat_mode_menu_rect, draw_chat_mode_menu, draw_chat_panel,
    draw_chat_panel_with_markdown, ChatMarkdownRenderer,
};
pub use chat_history::{
    draw as draw_chat_history, max_scroll as max_chat_history_scroll,
    scroll_track_rect as chat_history_scroll_track_rect,
};
pub use chrome::{
    draw_tab_bar, draw_tab_context_menu, draw_tab_menu, draw_window_controls,
    tab_context_menu_rect, tab_drop_index, tab_menu_rect,
};
pub use code_block::{
    draw_copy_button, draw_language_button, draw_language_menu, language_menu_rect, LANGUAGES,
};
pub use context_menu::draw_context_menu;
pub use emoji_picker::{dialog_rect as emoji_dialog_rect, draw as draw_emoji_picker};
pub use link::{
    dialog_rect as link_dialog_rect, draw_link_dialog, draw_link_toolbar,
    toolbar_width as link_toolbar_width, TOOLBAR_HEIGHT as LINK_TOOLBAR_HEIGHT,
};
pub use primitives::wrap_text;
pub use search_dialog::{
    dialog_rect, draw_search_dialog, max_result_scroll, reveal_search_hit, scroll_search_results,
    visible_row_count,
};
pub use settings_dialog::{draw_settings_dialog, max_settings_scroll};
pub use sidebar::draw_sidebar;
pub use slash_menu::{
    draw as draw_slash_menu, ensure_selected_visible, max_scroll as max_slash_scroll,
    menu_rect as slash_menu_rect, scrollbar_geometry as slash_scrollbar_geometry,
    wheel_pixels as slash_wheel_pixels,
};
