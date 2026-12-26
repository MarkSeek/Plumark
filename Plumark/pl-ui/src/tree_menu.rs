//! File tree context menu: drawing and hit regions for New File, Rename, and Delete items.

use crate::primitives::menu_style;
use pl_core::{ids, AppState};
use rr_core::RectI;
use rr_frame::Frame;
use rr_widget::{
    draw_menu, menu_height as widget_menu_height, place_popup, MenuItem, PopupPlacement,
};

/// Menu item order matches `pl_core::ids::TREE_MENU_ITEMS`.
pub const LABELS: [&str; 4] = ["New File", "New Folder", "Rename", "Delete"];
pub const MENU_WIDTH: i32 = 148;
const ITEM_HEIGHT: i32 = 28;
const SEPARATOR_HEIGHT: i32 = 6;
const SEPARATOR_BEFORE: usize = 2;
/// The visible center of FONT_HINT glyphs is about 5px above the baseline; compensate accordingly to align with the center of the hover background.
const MENU_TEXT_BASELINE_OFFSET: i32 = 5;

pub fn menu_height() -> i32 {
    widget_menu_height(&style(), LABELS.len(), 1)
}

fn style() -> rr_widget::MenuStyle {
    let mut style = menu_style(
        ITEM_HEIGHT,
        SEPARATOR_HEIGHT,
        ITEM_HEIGHT / 2 + MENU_TEXT_BASELINE_OFFSET,
    );
    style.label_x = 10;
    style
}

/// Flip the menu left/up and clamp it within the canvas when it overflows the canvas edges.
pub fn menu_rect(state: &AppState, anchor: (i32, i32)) -> RectI {
    place_popup(
        RectI::new(0, 0, state.canvas_width(), state.canvas_height()),
        anchor,
        (MENU_WIDTH, menu_height()),
        PopupPlacement::FlipXY,
    )
}

/// The root directory cannot be renamed or deleted.
pub fn is_enabled(state: &AppState, index: usize) -> bool {
    if index < 2 {
        return true;
    }
    state
        .tree_menu()
        .is_some_and(|menu| !menu.path.as_os_str().is_empty())
}

/// Item text baseline: place the visible glyph center at the vertical center of the hover background.
#[cfg(test)]
fn item_baseline(item_y: i32) -> i32 {
    rr_widget::menu_item_baseline(item_y, &style())
}

/// Draw the file tree menu in logical pixel coordinates and register a hit region for each item.
pub fn draw_tree_menu(frame: &mut Frame, state: &AppState, rect: RectI) {
    let items: Vec<MenuItem<'_>> = (0..LABELS.len())
        .map(|index| {
            let id = ids::TREE_MENU_ITEMS[index];
            let enabled = is_enabled(state, index);
            MenuItem {
                id,
                label: pl_i18n::tr(LABELS[index]),
                label_color: if enabled {
                    pl_theme::TEXT
                } else {
                    pl_theme::TEXT_MUTED
                },
                row_highlight: enabled && state.is_hovered(id),
                separator_before: index == SEPARATOR_BEFORE,
                trailing: None,
                leading: None,
            }
        })
        .collect();
    draw_menu(frame, rect, &items, &style());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_height_matches_item_layout() {
        assert_eq!(menu_height(), 4 * 2 + ITEM_HEIGHT * 4 + SEPARATOR_HEIGHT);
    }

    #[test]
    fn item_text_is_vertically_centered_in_hover_background() {
        let item_rect = RectI::new(0, 0, MENU_WIDTH - 8, ITEM_HEIGHT);
        assert_eq!(
            item_baseline(item_rect.y) - MENU_TEXT_BASELINE_OFFSET,
            item_rect.y + ITEM_HEIGHT / 2
        );
    }
}
