//! Block handle menu: the operation menu shown after clicking the six-dot handle on the left of a paragraph, and its "Convert to" submenu.
//!
//! The menu is drawn in logical pixels, with hit regions registered last to ensure it covers the handles and text in the editing area.

use crate::primitives::menu_style;
use pl_core::{ids, AppState};
use rr_core::RectI;
use rr_frame::Frame;
use rr_widget::{draw_menu, menu_height as widget_menu_height, MenuItem, MenuItemTrailing};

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
    widget_menu_height(&style(), LABELS.len(), SEPARATORS_BEFORE.len())
}

pub fn convert_menu_height() -> i32 {
    widget_menu_height(&style(), CONVERT_LABELS.len(), 0)
}

fn style() -> rr_widget::MenuStyle {
    menu_style(
        ITEM_HEIGHT,
        SEPARATOR_HEIGHT,
        ITEM_HEIGHT / 2 + MENU_TEXT_BASELINE_OFFSET,
    )
}

#[cfg(test)]
fn item_baseline(item_y: i32) -> i32 {
    rr_widget::menu_item_baseline(item_y, &style())
}

/// Draw the main menu; when `convert_rect` is present, also draw the "Convert to" submenu on the right.
pub fn draw(frame: &mut Frame, state: &AppState, rect: RectI, convert_rect: Option<RectI>) {
    let items: Vec<MenuItem<'_>> = LABELS
        .iter()
        .enumerate()
        .map(|(index, label)| {
            let id = ids::BLOCK_MENU_ITEMS[index];
            let active = state.block_menu().is_some_and(|menu| {
                (menu.convert_open && index == 0) || (!menu.convert_open && state.is_hovered(id))
            });
            let color = if active {
                pl_theme::TEXT
            } else {
                pl_theme::TEXT_SECONDARY
            };
            MenuItem {
                id,
                label: pl_i18n::tr(*label),
                label_color: color,
                row_highlight: active,
                separator_before: SEPARATORS_BEFORE.contains(&index),
                trailing: (index == 0).then_some(MenuItemTrailing {
                    text: "›",
                    font_size: pl_theme::FONT_HINT,
                    color,
                    right_offset: Some(ARROW_RIGHT_PADDING + 7),
                }),
                leading: None,
            }
        })
        .collect();
    draw_menu(frame, rect, &items, &style());

    if let Some(convert_rect) = convert_rect {
        let submenu: Vec<MenuItem<'_>> = CONVERT_LABELS
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let id = ids::BLOCK_CONVERT_ITEMS[index];
                let hovered = state.is_hovered(id);
                let mut item = MenuItem::plain(
                    id,
                    pl_i18n::tr(*label),
                    if hovered {
                        pl_theme::TEXT
                    } else {
                        pl_theme::TEXT_SECONDARY
                    },
                );
                item.row_highlight = hovered;
                item
            })
            .collect();
        draw_menu(frame, convert_rect, &submenu, &style());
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
