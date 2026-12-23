//! pl-ui — application-level composite widgets: file tree sidebar, tab bar,
//! toolbar, status bar, command palette
//!
//! See plumark.md for the layering plan and responsibilities.

pub mod block_handle;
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
pub mod tree_menu;

pub use chat::{
    chat_input_rect, chat_input_resize_rect, chat_input_style, chat_input_text_rect,
    chat_input_visible_lines, chat_mode_menu_rect, draw_chat_mode_menu, draw_chat_panel,
    draw_chat_panel_with_markdown, ChatMarkdownRenderer,
};
pub use chat_history::{
    draw as draw_chat_history, max_scroll as max_chat_history_scroll,
    scroll_track_rect as chat_history_scroll_track_rect, search_cursor_at,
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
pub use primitives::{caret, wrap_text};
pub use search_dialog::{
    dialog_rect, draw_search_dialog, max_result_scroll, reveal_search_hit, scroll_search_results,
    visible_row_count,
};
pub use settings_dialog::{draw_settings_dialog, max_settings_scroll};
pub use sidebar::draw_sidebar;
