//! Selection toolbar: shows common Markdown formatting buttons near the mouse after text is selected.
//!
//! The toolbar is drawn in logical pixels, with hit regions registered last to ensure it covers text hit regions in the editing area.

use crate::icons::{self, Icon};
use crate::primitives::{approx_text_width, outlined_panel, text, vline};
use pl_core::ids;
use pl_core::{AppState, TextTarget};
use rr_core::RectI;
use rr_frame::Frame;

const BUTTON_SIZE: i32 = 30;
const BUTTON_GAP: i32 = 3;
const SEPARATOR_WIDTH: i32 = 8;
const PADDING: i32 = 5;
const BAR_HEIGHT: i32 = 38;
const LINK_ICON_SIZE: i32 = 17;

/// Button order matches `pl_core::ids::SELECTION_TOOL_ITEMS`.
pub const BUTTON_COUNT: usize = 5;
pub const LABELS: [&str; BUTTON_COUNT] = ["Bold", "Italic", "Strikethrough", "Inline Code", "Link"];
pub const TOOLBAR_WIDTH: i32 = PADDING * 2
    + BUTTON_SIZE * BUTTON_COUNT as i32
    + BUTTON_GAP * (BUTTON_COUNT as i32 - 1)
    + SEPARATOR_WIDTH * 2;
pub const TOOLBAR_HEIGHT: i32 = BAR_HEIGHT;

fn button_offset(index: usize) -> i32 {
    let mut x = PADDING;
    for previous in 0..index {
        x += BUTTON_SIZE + BUTTON_GAP;
        if previous == 2 || previous == 3 {
            x += SEPARATOR_WIDTH;
        }
    }
    x
}

/// Hit rectangles for each button in the toolbar.
pub fn button_rects(rect: RectI) -> [RectI; BUTTON_COUNT] {
    std::array::from_fn(|index| {
        RectI::new(
            rect.x + button_offset(index),
            rect.y + (BAR_HEIGHT - BUTTON_SIZE) / 2,
            BUTTON_SIZE,
            BUTTON_SIZE,
        )
    })
}

/// Markdown wrapping markers for each button: prefix, suffix, and placeholder text for an empty selection.
pub fn markdown_markers(index: usize) -> Option<(&'static str, &'static str, &'static str)> {
    match index {
        0 => Some(("**", "**", "")),
        1 => Some(("*", "*", "")),
        2 => Some(("~~", "~~", "")),
        3 => Some(("`", "`", "")),
        4 => Some(("[", "](Link Address)", "link text")),
        _ => None,
    }
}

fn centered_text_x(button: RectI, value: &str, font_size: f32) -> i32 {
    let width = approx_text_width(value, font_size) as i32;
    button.x + (button.width - width) / 2
}

/// Text is drawn using a baseline; place the visible glyph center at the button center according to the font size.
fn centered_baseline(button: RectI, font_size: f32) -> i32 {
    let center = button.y + button.height / 2;
    center + (font_size * 0.36).round() as i32
}

/// Draw the floating toolbar and register button hit regions.
pub fn draw(frame: &mut Frame, state: &AppState, rect: RectI, target: TextTarget) {
    if matches!(target, TextTarget::Chat | TextTarget::ChatMessage(_)) {
        return;
    }
    outlined_panel(frame, rect, 8, pl_theme::ELEVATED, pl_theme::BORDER);
    for separator in [2usize, 3] {
        let x =
            rect.x + button_offset(separator) + BUTTON_SIZE + BUTTON_GAP / 2 + SEPARATOR_WIDTH / 2;
        vline(frame, x, rect.y + 8, rect.height - 16, pl_theme::BORDER);
    }

    let buttons = button_rects(rect);
    for (index, button) in buttons.iter().enumerate() {
        let id = ids::SELECTION_TOOL_ITEMS[index];
        let hovered = state.is_hovered(id);
        if hovered {
            frame.round_rect(*button, 5, pl_theme::ACTIVE);
        }
        let color = if hovered {
            pl_theme::TEXT
        } else {
            pl_theme::TEXT_SECONDARY
        };
        match index {
            0 => {
                let x = centered_text_x(*button, "B", pl_theme::FONT_HINT);
                let baseline = centered_baseline(*button, pl_theme::FONT_HINT);
                text(frame, x, baseline, "B", pl_theme::FONT_HINT, color);
            }
            1 => {
                let x = centered_text_x(*button, "I", pl_theme::FONT_HINT);
                let baseline = centered_baseline(*button, pl_theme::FONT_HINT);
                text(frame, x, baseline, "I", pl_theme::FONT_HINT, color);
            }
            2 => {
                let x = centered_text_x(*button, "S", pl_theme::FONT_HINT);
                let baseline = centered_baseline(*button, pl_theme::FONT_HINT);
                text(frame, x, baseline, "S", pl_theme::FONT_HINT, color);
                let width = approx_text_width("S", pl_theme::FONT_HINT).round() as i32;
                let strike_y = button.y + button.height / 2;
                frame.line(x - 1, strike_y, x + width + 1, strike_y, 1, color);
            }
            3 => {
                let x = centered_text_x(*button, "</>", pl_theme::FONT_META);
                let baseline = centered_baseline(*button, pl_theme::FONT_META);
                text(frame, x, baseline, "</>", pl_theme::FONT_META, color);
            }
            4 => icons::draw_centered(frame, Icon::Link, *button, LINK_ICON_SIZE, color),
            _ => {}
        }
        frame.hit_rect(id, *button);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_layout_covers_all_buttons() {
        let rect = RectI::new(10, 20, TOOLBAR_WIDTH, TOOLBAR_HEIGHT);
        let buttons = button_rects(rect);
        assert_eq!(buttons.len(), BUTTON_COUNT);
        assert_eq!(buttons[0].x, rect.x + PADDING);
        assert_eq!(buttons[BUTTON_COUNT - 1].right(), rect.right() - PADDING);
        assert!(buttons.iter().all(|button| {
            button.x >= rect.x
                && button.right() <= rect.right()
                && button.y >= rect.y
                && button.bottom() <= rect.bottom()
        }));
    }

    #[test]
    fn label_baselines_center_glyphs_in_button() {
        let button = button_rects(RectI::new(10, 20, TOOLBAR_WIDTH, TOOLBAR_HEIGHT))[0];
        for font_size in [pl_theme::FONT_META, pl_theme::FONT_HINT] {
            let baseline = centered_baseline(button, font_size);
            let visual_center = baseline - (font_size * 0.36).round() as i32;
            assert_eq!(visual_center, button.y + button.height / 2);
        }
    }

    #[test]
    fn markdown_markers_match_button_order() {
        assert_eq!(markdown_markers(0), Some(("**", "**", "")));
        assert_eq!(
            markdown_markers(4),
            Some(("[", "](Link Address)", "link text"))
        );
        assert_eq!(markdown_markers(BUTTON_COUNT), None);
    }
}
