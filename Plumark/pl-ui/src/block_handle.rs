//! Block handle menu: the operation menu shown after clicking the six-dot handle on the left of a paragraph, and its "Convert to" submenu.
//!
//! The menu is drawn in logical pixels, with hit regions registered last to ensure it covers the handles and text in the editing area.

use crate::primitives::{hline, outlined_panel, text};
use pl_core::{ids, AppState};
use rr_core::RectI;
use rr_frame::Frame;

/// Main menu width and single-row height.
pub const MENU_WIDTH: i32 = 176;
pub const ITEM_HEIGHT: i32 = 28;
pub const SEPARATOR_HEIGHT: i32 = 7;
pub const MENU_PADDING: i32 = 4;
/// The "Convert to" submenu is slightly wider than the main menu to accommodate longer labels.
pub const CONVERT_MENU_WIDTH: i32 = 152;

/// Main menu item order matches `ids::BLOCK_MENU_ITEMS`.
pub const LABELS: [&str; 4] = ["Convert to", "Delete", "Copy", "Add Below"];
/// Submenu item order matches `ids::BLOCK_CONVERT_ITEMS`.
pub const CONVERT_LABELS: [&str; 9] = [
    "Body",
    "Heading 1",
    "Heading 2",
    "Heading 3",
    "Bullet List",
    "Ordered List",
    "Task List",
    "Quote",
    "Code Block",
];
/// Separators between "Convert to" and "Delete", and between "Copy" and "Add Below" in the main menu.
const SEPARATORS_BEFORE: [usize; 3] = [1, 2, 3];
/// The visible center of FONT_HINT glyphs is about 5px above the baseline.
const MENU_TEXT_BASELINE_OFFSET: i32 = 5;
/// Padding of the submenu arrow from the right edge of the item.
const ARROW_RIGHT_PADDING: i32 = 10;

pub fn menu_height() -> i32 {
    MENU_PADDING * 2
        + ITEM_HEIGHT * LABELS.len() as i32
        + SEPARATOR_HEIGHT * SEPARATORS_BEFORE.len() as i32
}

pub fn convert_menu_height() -> i32 {
    MENU_PADDING * 2 + ITEM_HEIGHT * CONVERT_LABELS.len() as i32
}

fn item_baseline(item_y: i32) -> i32 {
    item_y + ITEM_HEIGHT / 2 + MENU_TEXT_BASELINE_OFFSET
}

/// Draw the main menu; when `convert_rect` is present, also draw the "Convert to" submenu on the right.
pub fn draw(frame: &mut Frame, state: &AppState, rect: RectI, convert_rect: Option<RectI>) {
    outlined_panel(frame, rect, 6, pl_theme::ELEVATED, pl_theme::BORDER);
    let mut y = rect.y + MENU_PADDING;
    for (index, label) in LABELS.iter().enumerate() {
        if SEPARATORS_BEFORE.contains(&index) {
            hline(frame, rect.x + 6, y, rect.width - 12, pl_theme::BORDER);
            y += SEPARATOR_HEIGHT;
        }
        let item_rect = RectI::new(rect.x + 4, y, rect.width - 8, ITEM_HEIGHT);
        let id = ids::BLOCK_MENU_ITEMS[index];
        let active = state.block_menu().is_some_and(|menu| {
            (menu.convert_open && index == 0) || (!menu.convert_open && state.is_hovered(id))
        });
        if active {
            frame.round_rect(item_rect, 4, pl_theme::ACTIVE);
        }
        let color = if active {
            pl_theme::TEXT
        } else {
            pl_theme::TEXT_SECONDARY
        };
        let baseline = item_baseline(item_rect.y);
        text(
            frame,
            item_rect.x + 9,
            baseline,
            pl_i18n::tr(*label),
            pl_theme::FONT_HINT,
            color,
        );
        if index == 0 {
            text(
                frame,
                item_rect.right() - ARROW_RIGHT_PADDING - 7,
                baseline,
                "›",
                pl_theme::FONT_HINT,
                color,
            );
        }
        frame.hit_rect(id, item_rect);
        y += ITEM_HEIGHT;
    }

    if let Some(rect) = convert_rect {
        outlined_panel(frame, rect, 6, pl_theme::ELEVATED, pl_theme::BORDER);
        for (index, label) in CONVERT_LABELS.iter().enumerate() {
            let item_rect = RectI::new(
                rect.x + 4,
                rect.y + MENU_PADDING + index as i32 * ITEM_HEIGHT,
                rect.width - 8,
                ITEM_HEIGHT,
            );
            let id = ids::BLOCK_CONVERT_ITEMS[index];
            let hovered = state.is_hovered(id);
            if hovered {
                frame.round_rect(item_rect, 4, pl_theme::ACTIVE);
            }
            text(
                frame,
                item_rect.x + 9,
                item_baseline(item_rect.y),
                pl_i18n::tr(*label),
                pl_theme::FONT_HINT,
                if hovered {
                    pl_theme::TEXT
                } else {
                    pl_theme::TEXT_SECONDARY
                },
            );
            frame.hit_rect(id, item_rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_height_matches_item_layout() {
        assert_eq!(
            menu_height(),
            MENU_PADDING * 2 + ITEM_HEIGHT * 4 + SEPARATOR_HEIGHT * 3
        );
        assert_eq!(convert_menu_height(), MENU_PADDING * 2 + ITEM_HEIGHT * 9);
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
    fn label_counts_match_id_tables() {
        assert_eq!(LABELS.len(), ids::BLOCK_MENU_ITEMS.len());
        assert_eq!(CONVERT_LABELS.len(), ids::BLOCK_CONVERT_ITEMS.len());
    }
}
