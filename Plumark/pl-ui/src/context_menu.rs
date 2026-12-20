//! Context menu: popup menu drawing and item state shared by the editing area and chat input.
//!
//! The menu is drawn in logical pixel coordinates, with hit regions registered last to ensure it sits above all panels.

use crate::primitives::{approx_text_width, hline, outlined_panel, text};
use pl_core::{ids, AppState, TextTarget};
use rr_core::RectI;
use rr_frame::Frame;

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
/// Distance between the shortcut hint and the right edge of the menu item, plus a safety margin for the estimated text width.
const SHORTCUT_RIGHT_PADDING: i32 = 18;
const SHORTCUT_WIDTH_SLACK: i32 = 14;

/// Overall menu height, used for edge flipping.
pub fn menu_height() -> i32 {
    MENU_PADDING * 2
        + ITEM_HEIGHT * LABELS.len() as i32
        + SEPARATOR_HEIGHT * SEPARATORS_BEFORE.len() as i32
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
fn item_baseline(item_y: i32) -> i32 {
    item_y + ITEM_HEIGHT / 2 + MENU_TEXT_BASELINE_OFFSET
}

/// Right-aligned shortcut position: estimated width plus a safety margin, ensuring it stays within the hover background and away from the menu's right edge.
fn shortcut_x(item_right: i32, shortcut: &str) -> i32 {
    let width = approx_text_width(shortcut, pl_theme::FONT_META).ceil() as i32;
    item_right - SHORTCUT_RIGHT_PADDING - width - SHORTCUT_WIDTH_SLACK
}

/// Draw the popup menu in logical pixel coordinates and register a hit region for each item.
pub fn draw_context_menu(frame: &mut Frame, state: &AppState, rect: RectI, target: TextTarget) {
    outlined_panel(frame, rect, 6, pl_theme::ELEVATED, pl_theme::BORDER);
    let mut y = rect.y + MENU_PADDING;
    for index in 0..LABELS.len() {
        if SEPARATORS_BEFORE.contains(&index) {
            hline(frame, rect.x + 6, y, rect.width - 12, pl_theme::BORDER);
            y += SEPARATOR_HEIGHT;
        }
        let item_rect = RectI::new(rect.x + 4, y, rect.width - 8, ITEM_HEIGHT);
        let id = ids::CONTEXT_MENU_ITEMS[index];
        let enabled = is_enabled(state, target, index);
        if enabled && state.is_hovered(id) {
            frame.round_rect(item_rect, 4, pl_theme::ACTIVE);
        }
        let baseline = item_baseline(item_rect.y);
        text(
            frame,
            item_rect.x + 9,
            baseline,
            pl_i18n::tr(LABELS[index]),
            pl_theme::FONT_HINT,
            if enabled {
                pl_theme::TEXT
            } else {
                pl_theme::TEXT_MUTED
            },
        );
        text(
            frame,
            shortcut_x(item_rect.right(), SHORTCUTS[index]),
            baseline,
            SHORTCUTS[index],
            pl_theme::FONT_META,
            pl_theme::TEXT_MUTED,
        );
        frame.hit_rect(id, item_rect);
        y += ITEM_HEIGHT;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        for shortcut in SHORTCUTS.iter().copied().filter(|value| !value.is_empty()) {
            let x = shortcut_x(item_rect.right(), shortcut);
            let estimated_width = approx_text_width(shortcut, pl_theme::FONT_META).ceil() as i32;
            assert!(x >= item_rect.x);
            assert!(
                x + estimated_width + SHORTCUT_WIDTH_SLACK
                    <= item_rect.right() - SHORTCUT_RIGHT_PADDING
            );
        }
    }

    #[test]
    fn list_items_are_disabled_for_chat() {
        let mut state = AppState::default();
        state.lines = vec!["hello world".to_owned()];
        state.select_document_range(0, 5);
        assert!(is_enabled(&state, TextTarget::Source, 3));
        assert!(is_enabled(&state, TextTarget::Source, 7));
        assert!(!is_enabled(&state, TextTarget::Chat, 7));
        assert!(!is_enabled(&state, TextTarget::Chat, 3));
    }
}
