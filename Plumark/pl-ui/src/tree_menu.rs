//! File tree context menu: drawing and hit regions for New File, Rename, and Delete items.

use crate::primitives::{hline, outlined_panel, text};
use pl_core::{ids, AppState};
use rr_core::RectI;
use rr_frame::Frame;

/// Menu item order matches `pl_core::ids::TREE_MENU_ITEMS`.
pub const LABELS: [&str; 4] = ["New File", "New Folder", "Rename", "Delete"];
pub const MENU_WIDTH: i32 = 148;
const ITEM_HEIGHT: i32 = 28;
const PADDING: i32 = 4;
const SEPARATOR_HEIGHT: i32 = 6;
const SEPARATOR_BEFORE: usize = 2;
/// The visible center of FONT_HINT glyphs is about 5px above the baseline; compensate accordingly to align with the center of the hover background.
const MENU_TEXT_BASELINE_OFFSET: i32 = 5;

pub fn menu_height() -> i32 {
    PADDING * 2 + ITEM_HEIGHT * LABELS.len() as i32 + SEPARATOR_HEIGHT
}

/// Flip the menu left/up and clamp it within the canvas when it overflows the canvas edges.
pub fn menu_rect(state: &AppState, anchor: (i32, i32)) -> RectI {
    let width = MENU_WIDTH.min(state.canvas_width());
    let height = menu_height().min(state.canvas_height());
    let x = if anchor.0 + width <= state.canvas_width() {
        anchor.0
    } else {
        anchor.0 - width
    };
    let y = if anchor.1 + height <= state.canvas_height() {
        anchor.1
    } else {
        anchor.1 - height
    };
    RectI::new(
        x.clamp(0, (state.canvas_width() - width).max(0)),
        y.clamp(0, (state.canvas_height() - height).max(0)),
        width,
        height,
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
fn item_baseline(item_y: i32) -> i32 {
    item_y + ITEM_HEIGHT / 2 + MENU_TEXT_BASELINE_OFFSET
}

/// Draw the file tree menu in logical pixel coordinates and register a hit region for each item.
pub fn draw_tree_menu(frame: &mut Frame, state: &AppState, rect: RectI) {
    outlined_panel(frame, rect, 6, pl_theme::ELEVATED, pl_theme::BORDER);
    let mut y = rect.y + PADDING;
    for index in 0..LABELS.len() {
        if index == SEPARATOR_BEFORE {
            hline(frame, rect.x + 6, y, rect.width - 12, pl_theme::BORDER);
            y += SEPARATOR_HEIGHT;
        }
        let item_rect = RectI::new(rect.x + 4, y, rect.width - 8, ITEM_HEIGHT);
        let id = ids::TREE_MENU_ITEMS[index];
        let enabled = is_enabled(state, index);
        if enabled && state.is_hovered(id) {
            frame.round_rect(item_rect, 4, pl_theme::ACTIVE);
        }
        text(
            frame,
            item_rect.x + 10,
            item_baseline(item_rect.y),
            pl_i18n::tr(LABELS[index]),
            pl_theme::FONT_HINT,
            if enabled {
                pl_theme::TEXT
            } else {
                pl_theme::TEXT_MUTED
            },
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
            PADDING * 2 + ITEM_HEIGHT * 4 + SEPARATOR_HEIGHT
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
}
