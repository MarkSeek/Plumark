//! Code-block controls: language selector, copy button, and language menu.

use pl_core::{ids, AppState};
use rr_core::RectI;
use rr_frame::Frame;

use crate::icons::{self, Icon};
use crate::primitives::{outlined_panel, text};

/// Common languages offered by the code-block language selector.
pub const LANGUAGES: [&str; 14] = [
    "rust",
    "python",
    "javascript",
    "typescript",
    "json",
    "html",
    "css",
    "bash",
    "sql",
    "go",
    "java",
    "c++",
    "markdown",
    "text",
];

const MENU_WIDTH: i32 = 132;
const ITEM_HEIGHT: i32 = 26;
const MENU_PADDING: i32 = 4;

/// Height of the complete language menu.
pub fn menu_height() -> i32 {
    MENU_PADDING * 2 + ITEM_HEIGHT * LANGUAGES.len() as i32
}

/// Logical-pixel rectangle of the language menu; flips near the canvas edges and clamps inside it.
pub fn language_menu_rect(state: &AppState, anchor: (i32, i32)) -> RectI {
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

/// Draw the language selector that replaces the raw info-string line.
pub fn draw_language_button(
    frame: &mut Frame,
    rect: RectI,
    language: &str,
    hovered: bool,
    open: bool,
) {
    if hovered || open {
        frame.round_rect(rect, 4, pl_theme::ACTIVE);
    }
    text(
        frame,
        rect.x + 8,
        rect.y + 18,
        language,
        pl_theme::FONT_HINT,
        pl_theme::CODE,
    );
    icons::draw(
        frame,
        Icon::ChevronDown,
        rect.right() - 16,
        rect.y + 6,
        12,
        if open {
            pl_theme::ACCENT
        } else {
            pl_theme::TEXT_MUTED
        },
    );
}

/// Draw the copy button shown while the pointer is over the code block.
pub fn draw_copy_button(frame: &mut Frame, rect: RectI, hovered: bool) {
    frame.round_rect(
        rect,
        4,
        if hovered {
            pl_theme::ACTIVE
        } else {
            pl_theme::ELEVATED
        },
    );
    icons::draw_centered(
        frame,
        Icon::Copy,
        rect,
        14,
        if hovered {
            pl_theme::ACCENT
        } else {
            pl_theme::TEXT_SECONDARY
        },
    );
}

/// Draw the language menu and register one hit region per item.
pub fn draw_language_menu(frame: &mut Frame, state: &AppState, rect: RectI, current: &str) {
    outlined_panel(frame, rect, 6, pl_theme::ELEVATED, pl_theme::BORDER);
    for (index, language) in LANGUAGES.iter().enumerate() {
        let id = ids::code_language_menu(index);
        let item_rect = RectI::new(
            rect.x + MENU_PADDING,
            rect.y + MENU_PADDING + index as i32 * ITEM_HEIGHT,
            rect.width - MENU_PADDING * 2,
            ITEM_HEIGHT,
        );
        let active = *language == current;
        if active || state.is_hovered(id) {
            frame.round_rect(item_rect, 4, pl_theme::ACTIVE);
        }
        text(
            frame,
            item_rect.x + 10,
            item_rect.y + ITEM_HEIGHT - 8,
            *language,
            pl_theme::FONT_HINT,
            if active {
                pl_theme::ACCENT
            } else {
                pl_theme::TEXT
            },
        );
        frame.hit_rect(id, item_rect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_menu_registers_one_hit_per_item() {
        let state = AppState::default();
        let mut frame = Frame::new();
        let rect = language_menu_rect(&state, (100, 100));
        draw_language_menu(&mut frame, &state, rect, "rust");

        let hits: Vec<_> = frame
            .hits
            .regions()
            .iter()
            .filter_map(|region| ids::code_language_menu_index(region.id))
            .collect();
        assert_eq!(hits, (0..LANGUAGES.len()).collect::<Vec<_>>());
    }

    #[test]
    fn language_menu_flips_inside_canvas() {
        let state = AppState::default();
        let rect = language_menu_rect(
            &state,
            (state.canvas_width() + 20, state.canvas_height() + 20),
        );
        assert!(rect.x >= 0 && rect.x + rect.width <= state.canvas_width());
        assert!(rect.y >= 0 && rect.y + rect.height <= state.canvas_height());
    }
}
