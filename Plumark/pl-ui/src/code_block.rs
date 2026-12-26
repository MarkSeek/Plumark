//! Code-block controls: language selector, copy button, and language menu.

use pl_core::{ids, AppState};
use rr_core::RectI;
use rr_frame::Frame;

use crate::icons::{self, Icon};
use crate::primitives::{menu_style, text};
use rr_widget::{
    draw_button, draw_menu, menu_height as widget_menu_height, place_popup, ButtonStyle, MenuItem,
    PopupPlacement,
};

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
    widget_menu_height(&style(), LANGUAGES.len(), 0)
}

fn style() -> rr_widget::MenuStyle {
    let mut style = menu_style(ITEM_HEIGHT, 0, ITEM_HEIGHT - 8);
    style.padding = MENU_PADDING;
    style.item_inset = MENU_PADDING;
    style.label_x = 10;
    style
}

/// Logical-pixel rectangle of the language menu; flips near the canvas edges and clamps inside it.
pub fn language_menu_rect(state: &AppState, anchor: (i32, i32)) -> RectI {
    place_popup(
        RectI::new(0, 0, state.canvas_width(), state.canvas_height()),
        anchor,
        (MENU_WIDTH, menu_height()),
        PopupPlacement::FlipXY,
    )
}

fn button_style(fill: rr_core::Color, hover_fill: rr_core::Color) -> ButtonStyle {
    ButtonStyle {
        radius: 4,
        fill,
        hover_fill,
        pressed_fill: hover_fill,
        text_color: pl_theme::CODE,
        hover_text_color: pl_theme::CODE,
        pressed_text_color: pl_theme::CODE,
        font_size: pl_theme::FONT_HINT,
    }
}

/// Draw the language selector that replaces the raw info-string line.
pub fn draw_language_button(
    frame: &mut Frame,
    rect: RectI,
    language: &str,
    hovered: bool,
    open: bool,
) {
    let style = button_style(pl_theme::ELEVATED, pl_theme::ACTIVE);
    draw_button(
        frame,
        None,
        rect,
        hovered || open,
        false,
        &style,
        |frame, rect, _| {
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
        },
    );
}

/// Draw the copy button shown while the pointer is over the code block.
pub fn draw_copy_button(frame: &mut Frame, rect: RectI, hovered: bool) {
    let style = button_style(pl_theme::ELEVATED, pl_theme::ACTIVE);
    draw_button(
        frame,
        None,
        rect,
        hovered,
        false,
        &style,
        |frame, rect, _| {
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
        },
    );
}

/// Draw the language menu and register one hit region per item.
pub fn draw_language_menu(frame: &mut Frame, state: &AppState, rect: RectI, current: &str) {
    let items: Vec<MenuItem<'_>> = LANGUAGES
        .iter()
        .enumerate()
        .map(|(index, language)| {
            let id = ids::code_language_menu(index);
            let active = *language == current;
            let mut item = MenuItem::plain(
                id,
                *language,
                if active {
                    pl_theme::ACCENT
                } else {
                    pl_theme::TEXT
                },
            );
            item.row_highlight = active || state.is_hovered(id);
            item
        })
        .collect();
    draw_menu(frame, rect, &items, &style());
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
