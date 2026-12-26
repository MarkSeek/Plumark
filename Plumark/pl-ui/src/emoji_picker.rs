//! Emoji picker dialog: query input, colorful emoji grid, and stable hit regions.
//!
//! The panel itself holds no state; it only reads `AppState::emoji_picker`. Results follow the
//! same order as `pl_emoji::search`, and the caller processes clicks and arrow keys in that order.

use pl_core::{ids, scrollbar_geometry, AppState};
use rr_core::RectI;
use rr_frame::Frame;
use rr_text::TextMeasurer;
use rr_widget::{
    draw_dialog_shell, draw_scrollbar, ensure_visible, hit_text_input_or_measure,
    outlined_text_input, DialogStyle, OutlinedInputStyle, ScrollbarStyle, TextInputMode,
    TextInputStyle,
};

use crate::primitives::text;

/// Dialog dimensions and grid cell size.
const DIALOG_WIDTH: i32 = 460;
const DIALOG_HEIGHT: i32 = 392;
const HEADER_HEIGHT: i32 = 40;
const SEARCH_HEIGHT: i32 = 36;
const SEARCH_GAP: i32 = 10;
const FOOTER_HEIGHT: i32 = 44;
const CELL_SIZE: i32 = 46;
const CELL_GAP: i32 = 4;
const SCROLL_TRACK_WIDTH: i32 = 12;

/// Dialog position: horizontally centered, near the top of the canvas.
pub fn dialog_rect(state: &AppState) -> RectI {
    let width = DIALOG_WIDTH.min(state.canvas_width() - 32).max(260);
    let height = DIALOG_HEIGHT.min(state.canvas_height() - 32).max(240);
    let x = ((state.canvas_width() - width) / 2).max(0);
    let y = ((state.canvas_height() - height) / 4).max(0);
    RectI::new(x, y, width, height)
}

/// Query input rectangle.
pub fn search_input_rect(dialog: RectI) -> RectI {
    RectI::new(
        dialog.x + 16,
        dialog.y + HEADER_HEIGHT,
        dialog.width - 32,
        SEARCH_HEIGHT,
    )
}

/// Close button rectangle.
fn close_rect(dialog: RectI) -> RectI {
    RectI::new(dialog.right() - 40, dialog.y + 8, 26, 24)
}

/// Visible area of the emoji grid, with space reserved for the scrollbar on the right.
pub fn grid_rect(dialog: RectI) -> RectI {
    RectI::new(
        dialog.x + 16,
        dialog.y + HEADER_HEIGHT + SEARCH_HEIGHT + SEARCH_GAP,
        dialog.width - 32,
        dialog.height - HEADER_HEIGHT - SEARCH_HEIGHT - SEARCH_GAP - FOOTER_HEIGHT,
    )
}

fn columns(grid: RectI) -> usize {
    ((grid.width - SCROLL_TRACK_WIDTH) / (CELL_SIZE + CELL_GAP)).max(1) as usize
}

/// Number of grid columns for the current canvas, used by arrow keys to move the selection by row.
pub fn columns_for_state(state: &AppState) -> usize {
    columns(grid_rect(dialog_rect(state)))
}

/// Visible rectangle of a single emoji; returns `None` when scrolled out of the viewport.
pub fn cell_rect(grid: RectI, index: usize, scroll_y: i32) -> Option<RectI> {
    let columns = columns(grid);
    let column = (index % columns) as i32;
    let row = (index / columns) as i32;
    let x = grid.x + column * (CELL_SIZE + CELL_GAP);
    let y = grid.y + row * (CELL_SIZE + CELL_GAP) - scroll_y;
    if y + CELL_SIZE < grid.y || y > grid.y + grid.height {
        return None;
    }
    Some(RectI::new(x, y, CELL_SIZE, CELL_SIZE))
}

fn content_height(grid: RectI, count: usize) -> i32 {
    let rows = count.div_ceil(columns(grid));
    (rows as i32 * (CELL_SIZE + CELL_GAP) - CELL_GAP).max(0)
}

/// Maximum scroll offset of the grid.
pub fn max_scroll(state: &AppState, dialog: RectI) -> i32 {
    let grid = grid_rect(dialog);
    let count = pl_emoji::search(state.emoji_picker.query()).len();
    (content_height(grid, count) - grid.height).max(0)
}

/// Adjust the scroll position so the currently selected emoji is visible.
pub fn reveal_selected(state: &mut AppState) {
    let dialog = dialog_rect(state);
    let grid = grid_rect(dialog);
    let columns = columns(grid);
    let index = state.emoji_picker.selected;
    let step = CELL_SIZE + CELL_GAP;
    let top = (index / columns) as i32 * step;
    let bottom = top + CELL_SIZE;
    state.emoji_picker.scroll_y =
        ensure_visible(top, bottom, state.emoji_picker.scroll_y, grid.height)
            .clamp(0, max_scroll(state, dialog));
}

/// Visual style of the emoji search box.
fn search_style() -> TextInputStyle {
    TextInputStyle {
        font_size: pl_theme::FONT_BODY,
        line_height: 20,
        padding: 9,
        radius: 0,
        mode: TextInputMode::SingleLine,
        secret: false,
        placeholder: None,
        fill: None,
        border: None,
        text_color: pl_theme::TEXT,
        selection_color: pl_theme::SELECTION_DIM,
        selection_text_color: pl_theme::TEXT,
        caret_color: pl_theme::ACCENT,
        placeholder_color: pl_theme::TEXT_MUTED,
        baseline_offset: Some(16),
        left_inset: 1,
        right_inset: 6,
    }
}

/// Byte offset in the emoji search box for a click in design coordinates.
pub fn cursor_at(state: &AppState, point: (i32, i32), measurer: &mut dyn TextMeasurer) -> usize {
    let input = search_input_rect(dialog_rect(state));
    hit_text_input_or_measure(
        &state.emoji_picker.input,
        &search_style(),
        input,
        point,
        measurer,
    )
}

/// Draw the emoji panel. The caller should invoke this after other overlays to keep it on top.
pub fn draw(
    frame: &mut Frame,
    state: &AppState,
    input_focused: bool,
    measurer: &mut dyn TextMeasurer,
) {
    let dialog = dialog_rect(state);
    draw_dialog_shell(
        frame,
        RectI::new(0, 0, state.canvas_width(), state.canvas_height()),
        dialog,
        &DialogStyle {
            scrim: pl_theme::SCRIM,
            shadow: rr_core::Color::rgba(0, 0, 0, 110),
            shadow_offset: (3, 4),
            radius: 10,
            fill: pl_theme::ELEVATED,
            border: pl_theme::BORDER,
            shell_hit: Some(ids::EMOJI_DIALOG),
        },
    );

    text(
        frame,
        dialog.x + 18,
        dialog.y + HEADER_HEIGHT - 12,
        "Emoji",
        pl_theme::FONT_SUBTITLE,
        pl_theme::TEXT,
    );
    let close = close_rect(dialog);
    frame.round_rect(close, 5, pl_theme::HOVER);
    text(
        frame,
        close.x + 8,
        close.y + 18,
        "×",
        pl_theme::FONT_BODY,
        pl_theme::TEXT_SECONDARY,
    );
    frame.hit_rect(ids::EMOJI_CLOSE, close);

    let input = search_input_rect(dialog);
    outlined_text_input(
        frame,
        &state.emoji_picker.input,
        ids::EMOJI_SEARCH_INPUT,
        input,
        &search_style(),
        input_focused,
        measurer,
        Some(&OutlinedInputStyle {
            radius: 6,
            fill: pl_theme::HOVER,
            border: None,
            leading_offset: (0, 0),
            leading_color: pl_theme::ICON,
        }),
        None,
    );

    let grid = grid_rect(dialog);
    let results = pl_emoji::search(state.emoji_picker.query());
    let scroll_y = state.emoji_picker.scroll_y;
    for (index, emoji) in results.iter().enumerate() {
        let Some(cell) = cell_rect(grid, index, scroll_y) else {
            continue;
        };
        if index == state.emoji_picker.selected {
            frame.round_rect(cell, 6, pl_theme::ACCENT);
        }
        text(
            frame,
            cell.x + 11,
            cell.y + 32,
            emoji.glyph,
            24.0,
            pl_theme::TEXT,
        );
        frame.hit_rect(ids::emoji_item(index), cell);
    }

    let content = content_height(grid, results.len());
    let geometry = scrollbar_geometry(grid.y, grid.height, content, scroll_y);
    if geometry.max_scroll > 0 {
        draw_scrollbar(
            frame,
            grid.right() - 5,
            geometry,
            &ScrollbarStyle {
                track: pl_theme::BORDER,
                thumb: pl_theme::TEXT_FAINT,
                thin: false,
            },
        );
    }

    let footer_y = dialog.bottom() - 14;
    let hint = if let Some(emoji) = results.get(state.emoji_picker.selected) {
        format!(
            "{}  {}",
            emoji.code(),
            pl_i18n::tr("↑↓ Select   ←→ Move cursor   Enter Insert   Esc Close")
        )
    } else {
        pl_i18n::tr("↑↓ Select   ←→ Move cursor   Enter Insert   Esc Close")
    };
    text(
        frame,
        dialog.x + 16,
        footer_y,
        hint,
        pl_theme::FONT_META,
        pl_theme::TEXT_MUTED,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_rect_scrolls_and_clips_to_grid() {
        let dialog = RectI::new(100, 50, 460, 392);
        let grid = grid_rect(dialog);
        let first = cell_rect(grid, 0, 0).unwrap();
        assert_eq!(first.x, grid.x);
        assert_eq!(first.y, grid.y);
        assert!(cell_rect(grid, 0, CELL_SIZE + 1).is_none());
        let scrolled = cell_rect(grid, columns(grid), CELL_SIZE + CELL_GAP).unwrap();
        assert_eq!(scrolled.y, grid.y);
    }

    #[test]
    fn emoji_hits_are_registered_above_dialog() {
        let state = AppState::default();
        let mut frame = Frame::new();
        draw(&mut frame, &state, false, &mut rr_text::ApproxMeasurer);
        let dialog_index = frame
            .hits
            .regions()
            .iter()
            .position(|region| region.id == ids::EMOJI_DIALOG)
            .expect("dialog hit");
        let item_index = frame
            .hits
            .regions()
            .iter()
            .position(|region| region.id == ids::emoji_item(0))
            .expect("first emoji hit");
        assert!(item_index > dialog_index);
    }
}
