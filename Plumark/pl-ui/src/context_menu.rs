//! Context menu: popup menu drawing and item state shared by the editing area and chat input.
//!
//! The menu is drawn in logical pixel coordinates, with hit regions registered last to ensure it sits above all panels.
//! When the menu was opened over a table, the trailing list-conversion items are replaced by table operations.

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

/// Number of shared items before the trailing extension section.
pub const BASE_ITEM_COUNT: usize = 7;
/// First decoded click index of the table items: `CONTEXT_MENU_BASE + CONTEXT_MENU_ITEMS.len()`.
/// Table item Ids (610..616) decode to 10..16, while their menu rows sit at 7..13.
pub const TABLE_INDEX_START: usize = BASE_ITEM_COUNT + 3;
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
/// Labels of the table operations, in the order of `pl_core::ids::CONTEXT_MENU_TABLE_ITEMS`.
pub const TABLE_LABELS: [&str; 6] = [
    "Insert Row Above",
    "Insert Row Below",
    "Insert Column Left",
    "Insert Column Right",
    "Delete Row",
    "Delete Column",
];
const SEPARATORS_BEFORE: [usize; 3] = [2, 5, 7];
/// The visible center of FONT_HINT glyphs is about 5px above the baseline; compensate accordingly to align with the center of the hover background.
const MENU_TEXT_BASELINE_OFFSET: i32 = 5;

/// Whether the trailing section shows table operations instead of list conversions.
pub fn is_table_mode(state: &AppState) -> bool {
    state
        .context_menu()
        .is_some_and(|menu| menu.table.is_some())
}

/// Convert a decoded click index (the `WidgetId` offset within `CONTEXT_MENU_BASE`) into the
/// menu row position it refers to: table item Ids decode to 10..16 but occupy rows 7..13.
pub fn menu_position(index: usize, table_mode: bool) -> usize {
    if table_mode && index >= TABLE_INDEX_START {
        BASE_ITEM_COUNT + (index - TABLE_INDEX_START)
    } else {
        index
    }
}

/// Total number of rows the menu currently shows.
pub fn item_count(state: &AppState) -> usize {
    if is_table_mode(state) {
        BASE_ITEM_COUNT + TABLE_LABELS.len()
    } else {
        LABELS.len()
    }
}

/// Overall menu height, used for edge flipping.
pub fn menu_height(state: &AppState) -> i32 {
    widget_menu_height(&style(), item_count(state), SEPARATORS_BEFORE.len())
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
    if index < BASE_ITEM_COUNT {
        return match index {
            0 => state.can_undo(),
            1 => state.can_redo(),
            2 | 3 => has_selection(state, target),
            4 | 5 | 6 => true,
            _ => false,
        };
    }
    if is_table_mode(state) {
        return index - BASE_ITEM_COUNT < TABLE_LABELS.len();
    }
    // Outside tables only the three list-conversion items exist after the shared section.
    index < BASE_ITEM_COUNT + 3 && matches!(target, TextTarget::Source | TextTarget::Wysiwyg)
}

/// Item text baseline: place the visible glyph center at the vertical center of the hover background.
#[cfg(test)]
fn item_baseline(item_y: i32) -> i32 {
    rr_widget::menu_item_baseline(item_y, &style())
}

/// Draw the popup menu in logical pixel coordinates and register a hit region for each item.
pub fn draw_context_menu(frame: &mut Frame, state: &AppState, rect: RectI, target: TextTarget) {
    let extension: Vec<(rr_core::WidgetId, &str, &str)> = if is_table_mode(state) {
        ids::CONTEXT_MENU_TABLE_ITEMS
            .iter()
            .zip(TABLE_LABELS)
            .map(|(id, label)| (*id, label, ""))
            .collect()
    } else {
        ids::CONTEXT_MENU_ITEMS[BASE_ITEM_COUNT..]
            .iter()
            .zip(&LABELS[BASE_ITEM_COUNT..])
            .zip(&SHORTCUTS[BASE_ITEM_COUNT..])
            .map(|((id, label), shortcut)| (*id, *label, *shortcut))
            .collect()
    };
    let items: Vec<MenuItem<'_>> = LABELS[..BASE_ITEM_COUNT]
        .iter()
        .enumerate()
        .map(|(index, label)| {
            let id = ids::CONTEXT_MENU_ITEMS[index];
            let enabled = is_enabled(state, target, index);
            MenuItem {
                id,
                label: pl_i18n::tr(label),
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
        .chain(
            extension
                .into_iter()
                .enumerate()
                .map(|(offset, (id, label, shortcut))| {
                    let index = BASE_ITEM_COUNT + offset;
                    let enabled = is_enabled(state, target, index);
                    MenuItem {
                        id,
                        label: pl_i18n::tr(label),
                        label_color: if enabled {
                            pl_theme::TEXT
                        } else {
                            pl_theme::TEXT_MUTED
                        },
                        row_highlight: enabled && state.is_hovered(id),
                        separator_before: SEPARATORS_BEFORE.contains(&index),
                        trailing: Some(MenuItemTrailing {
                            text: shortcut,
                            font_size: pl_theme::FONT_META,
                            color: pl_theme::TEXT_MUTED,
                            right_offset: None,
                        }),
                        leading: None,
                    }
                }),
        )
        .collect();
    draw_menu(frame, rect, &items, &style());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::approx_text_width;
    use pl_core::TableMenuContext;

    #[test]
    fn menu_height_matches_item_layout() {
        let mut state = AppState::default();
        assert_eq!(
            menu_height(&state),
            MENU_PADDING * 2 + ITEM_HEIGHT * 10 + SEPARATOR_HEIGHT * 3
        );
        state.open_context_menu(
            TextTarget::Wysiwyg,
            (0, 0),
            Some(TableMenuContext {
                block_start: 0,
                block_end: 0,
                caret: 0,
                row: 0,
                col: 0,
            }),
        );
        assert_eq!(
            menu_height(&state),
            MENU_PADDING * 2 + ITEM_HEIGHT * 13 + SEPARATOR_HEIGHT * 3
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

    #[test]
    fn table_items_are_enabled_only_in_table_mode() {
        let state = AppState::default();
        assert!(!is_enabled(&state, TextTarget::Wysiwyg, 12));
        assert!(!is_table_mode(&state));
    }

    #[test]
    fn table_click_indices_map_to_menu_rows() {
        // Each table item Id decodes to TABLE_INDEX_START + offset and sits in row BASE + offset.
        for (offset, id) in ids::CONTEXT_MENU_TABLE_ITEMS.iter().enumerate() {
            assert_eq!(
                ids::context_menu_index(*id),
                Some(TABLE_INDEX_START + offset)
            );
            assert_eq!(
                menu_position(TABLE_INDEX_START + offset, true),
                BASE_ITEM_COUNT + offset
            );
        }
        // Shared and list items keep their decoded index as row.
        assert_eq!(menu_position(3, false), 3);
        assert_eq!(menu_position(8, false), 8);
        assert_eq!(menu_position(3, true), 3);
    }
}
