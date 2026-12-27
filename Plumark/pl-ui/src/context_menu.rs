//! Context menu: popup menu drawing and item state shared by the editing area and chat input.
//!
//! The menu is drawn in logical pixel coordinates, with hit regions registered last to ensure it sits above all panels.

use crate::primitives::menu_style;
use pl_core::{ids, AppState, TextTarget};
use rr_core::RectI;
use rr_frame::Frame;
use rr_widget::{draw_menu, menu_height as widget_menu_height, MenuItem, MenuItemTrailing};

/// Menu width and single-row height.
pub const MENU_WIDTH: i32 = 188;
pub const ITEM_HEIGHT: i32 = 28;
pub const SEPARATOR_HEIGHT: i32 = 7;
pub const MENU_PADDING: i32 = 4;

/// Item order corresponds one-to-one with `pl_core::ids::CONTEXT_MENU_ITEMS`.
pub const LABELS: [&str; 10] = [
    "Undo",
    "Redo",
    "Cut",
    "Copy",
    "Paste",
    "Delete",
    "Select All",
    "Ordered List",
    "Bullet List",
    "Task List",
];
pub const SHORTCUTS: [&str; 10] = [
    "Ctrl+Z", "Ctrl+Y", "Ctrl+X", "Ctrl+C", "Ctrl+V", "Del", "Ctrl+A", "", "", "",
];
const SEPARATORS_BEFORE: [usize; 3] = [2, 5, 7];
/// The visible center of FONT_HINT glyphs is about 5px above the baseline; compensate accordingly to align with the center of the hover background.
const MENU_TEXT_BASELINE_OFFSET: i32 = 5;
/// Overall menu height, used for edge flipping.
pub fn menu_height() -> i32 {
    widget_menu_height(&style(), LABELS.len(), SEPARATORS_BEFORE.len())
}

fn style() -> rr_widget::MenuStyle {
    menu_style(
        ITEM_HEIGHT,
        SEPARATOR_HEIGHT,
        ITEM_HEIGHT / 2 + MENU_TEXT_BASELINE_OFFSET,
    )
}

/// Whether the current input has a non-empty selection.
fn has_selection(state: &AppState, target: TextTarget) -> bool {
    let range = match target {
        TextTarget::Chat => state.chat_selection_range(),
        TextTarget::ChatMessage(_) => state
            .chat_message_selection()
            .map(|selection| selection.range()),
        _ => state.selection_range(),
    };
    range.is_some_and(|(start, end)| end > start)
}

/// Whether an item is enabled: Cut/Copy require a selection, and list conversion is not available in the chat input.
pub fn is_enabled(state: &AppState, target: TextTarget, index: usize) -> bool {
    match index {
        0 => state.can_undo(),
        1 => state.can_redo(),
        2 | 3 => has_selection(state, target),
        4 | 5 | 6 => true,
        7..=9 => matches!(target, TextTarget::Source | TextTarget::Wysiwyg),
        _ => false,
    }
}

/// Item text baseline: place the visible glyph center at the vertical center of the hover background.
#[cfg(test)]
fn item_baseline(item_y: i32) -> i32 {
    rr_widget::menu_item_baseline(item_y, &style())
}

/// Draw the popup menu in logical pixel coordinates and register a hit region for each item.
pub fn draw_context_menu(frame: &mut Frame, state: &AppState, rect: RectI, target: TextTarget) {
    let items: Vec<MenuItem<'_>> = (0..LABELS.len())
        .map(|index| {
            let id = ids::CONTEXT_MENU_ITEMS[index];
            let enabled = is_enabled(state, target, index);
            MenuItem {
                id,
                label: pl_i18n::tr(LABELS[index]),
                label_color: if enabled {
                    pl_theme::TEXT
                } else {
                    pl_theme::TEXT_MUTED
                },
                row_highlight: enabled && state.is_hovered(id),
                separator_before: SEPARATORS_BEFORE.contains(&index),
                trailing: Some(MenuItemTrailing {
                    text: SHORTCUTS[index],
                    font_size: pl_theme::FONT_META,
                    color: pl_theme::TEXT_MUTED,
                    right_offset: None,
                }),
                leading: None,
            }
        })
        .collect();
    draw_menu(frame, rect, &items, &style());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::approx_text_width;

    #[test]
    fn menu_height_matches_item_layout() {
        assert_eq!(
            menu_height(),
            MENU_PADDING * 2 + ITEM_HEIGHT * 10 + SEPARATOR_HEIGHT * 3
        );
    }

    #[test]
    fn item_text_is_vertically_centered_in_hover_background() {
        let item_rect = RectI::new(0, 0, MENU_WIDTH - 8, ITEM_HEIGHT);
        assert_eq!(
            item_baseline(item_rect.y) - MENU_TEXT_BASELINE_OFFSET,
            item_rect.y + ITEM_HEIGHT / 2
        );
    }

    #[test]
    fn shortcut_hints_stay_inside_hover_item_with_right_margin() {
        let item_rect = RectI::new(0, 0, MENU_WIDTH - 8, ITEM_HEIGHT);
        let style = style();
        for shortcut in SHORTCUTS.iter().copied().filter(|value| !value.is_empty()) {
            let estimated_width = approx_text_width(shortcut, pl_theme::FONT_META).ceil() as i32;
            let x = item_rect.right()
                - style.trailing_right_padding
                - estimated_width
                - style.trailing_slack;
            assert!(x >= item_rect.x);
            assert!(
                x + estimated_width + style.trailing_slack
                    <= item_rect.right() - style.trailing_right_padding
            );
        }
    }

    #[test]
    fn list_items_are_disabled_for_chat() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["hello world".to_owned()].into();
        state.select_document_range(0, 5);
        assert!(is_enabled(&state, TextTarget::Source, 3));
        assert!(is_enabled(&state, TextTarget::Source, 7));
        assert!(!is_enabled(&state, TextTarget::Chat, 7));
        assert!(!is_enabled(&state, TextTarget::Chat, 3));
    }
}
