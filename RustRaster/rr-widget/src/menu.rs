//! Reusable immediate-mode popup menu: shell, separators, highlighted rows, and hit regions.
//!
//! Application layers compute `row_highlight`, `label_color`, and widget IDs from their own state;
//! this module owns only the geometry, drawing order, and hit registration.

use rr_core::{Color, RectI, WidgetId};
use rr_frame::Frame;

use crate::approx_text_width;
use crate::primitives::{hline, outlined_panel, text};

/// Right-aligned text attached to a menu row (shortcut, status label, or arrow).
#[derive(Debug, Clone, Copy)]
pub struct MenuItemTrailing<'a> {
    pub text: &'a str,
    pub font_size: f32,
    pub color: Color,
    /// Explicit distance from the row's right edge; when `None`, derived from text width and style.
    pub right_offset: Option<i32>,
}

/// One menu row in logical pixel coordinates.
pub struct MenuItem<'a> {
    pub id: WidgetId,
    pub label: String,
    pub label_color: Color,
    /// Whether the hover/active background is painted for this row.
    pub row_highlight: bool,
    /// Draw a separator line above this row.
    pub separator_before: bool,
    pub trailing: Option<MenuItemTrailing<'a>>,
    /// Optional leading icon painter, given the icon rect and this row's label color.
    pub leading: Option<&'a dyn Fn(&mut Frame, RectI, Color)>,
}

impl<'a> MenuItem<'a> {
    /// Plain label row.
    pub fn plain(id: WidgetId, label: impl Into<String>, label_color: Color) -> Self {
        Self {
            id,
            label: label.into(),
            label_color,
            row_highlight: false,
            separator_before: false,
            trailing: None,
            leading: None,
        }
    }
}

/// Visual and geometry settings of a popup menu.
#[derive(Debug, Clone, Copy)]
pub struct MenuStyle {
    pub padding: i32,
    pub item_height: i32,
    pub separator_height: i32,
    pub separator_inset: i32,
    pub item_inset: i32,
    pub item_radius: i32,
    pub panel_radius: i32,
    /// Baseline offset from the top of each row.
    pub baseline_offset: i32,
    /// Label x offset from the row's left edge.
    pub label_x: i32,
    pub font_size: f32,
    pub fill: Color,
    pub border: Color,
    pub hover_fill: Color,
    pub separator_color: Color,
    pub trailing_right_padding: i32,
    pub trailing_slack: i32,
    pub leading_x: i32,
    pub leading_y: i32,
    pub leading_size: i32,
}

/// Total height of a menu with `item_count` rows and `separator_count` separators.
pub fn menu_height(style: &MenuStyle, item_count: usize, separator_count: usize) -> i32 {
    style.padding * 2
        + style.item_height * item_count as i32
        + style.separator_height * separator_count as i32
}

/// Baseline placing the visible glyph center inside the row's hover background.
pub fn menu_item_baseline(item_y: i32, style: &MenuStyle) -> i32 {
    item_y + style.baseline_offset
}

/// Draw the rounded outlined shell of a popup menu.
pub fn draw_menu_shell(frame: &mut Frame, rect: RectI, style: &MenuStyle) {
    outlined_panel(frame, rect, style.panel_radius, style.fill, style.border);
}

/// Draw a menu and register one hit region per row, in item order.
pub fn draw_menu(frame: &mut Frame, rect: RectI, items: &[MenuItem<'_>], style: &MenuStyle) {
    draw_menu_shell(frame, rect, style);
    let mut y = rect.y + style.padding;
    for item in items {
        if item.separator_before {
            hline(
                frame,
                rect.x + style.separator_inset,
                y,
                (rect.width - style.separator_inset * 2).max(0),
                style.separator_color,
            );
            y += style.separator_height;
        }
        let item_rect = RectI::new(
            rect.x + style.item_inset,
            y,
            (rect.width - style.item_inset * 2).max(0),
            style.item_height,
        );
        if item.row_highlight {
            frame.round_rect(item_rect, style.item_radius, style.hover_fill);
        }
        let baseline = menu_item_baseline(item_rect.y, style);
        if let Some(leading) = item.leading {
            let color = item.label_color;
            leading(
                frame,
                RectI::new(
                    item_rect.x + style.leading_x,
                    item_rect.y + style.leading_y,
                    style.leading_size,
                    style.leading_size,
                ),
                color,
            );
        }
        text(
            frame,
            item_rect.x + style.label_x,
            baseline,
            &item.label,
            style.font_size,
            item.label_color,
        );
        if let Some(trailing) = &item.trailing {
            let x = match trailing.right_offset {
                Some(offset) => item_rect.right() - offset,
                None => {
                    let width = approx_text_width(trailing.text, trailing.font_size) as i32;
                    item_rect.right() - style.trailing_right_padding - width - style.trailing_slack
                }
            };
            text(
                frame,
                x,
                baseline,
                trailing.text,
                trailing.font_size,
                trailing.color,
            );
        }
        frame.hit_rect(item.id, item_rect);
        y += style.item_height;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style() -> MenuStyle {
        MenuStyle {
            padding: 4,
            item_height: 28,
            separator_height: 7,
            separator_inset: 6,
            item_inset: 4,
            item_radius: 4,
            panel_radius: 6,
            baseline_offset: 19,
            label_x: 9,
            font_size: 13.0,
            fill: Color::WHITE,
            border: Color::BLACK,
            hover_fill: Color::rgba(0, 0, 0, 20),
            separator_color: Color::BLACK,
            trailing_right_padding: 18,
            trailing_slack: 14,
            leading_x: 8,
            leading_y: 8,
            leading_size: 14,
        }
    }

    #[test]
    fn menu_height_accounts_for_padding_and_separators() {
        assert_eq!(menu_height(&style(), 10, 3), 309);
        assert_eq!(menu_item_baseline(10, &style()), 29);
    }

    #[test]
    fn draw_menu_registers_hits_in_order_after_shell_and_rows() {
        let mut frame = Frame::new();
        frame.begin();
        let items = [
            MenuItem {
                row_highlight: true,
                separator_before: false,
                trailing: Some(MenuItemTrailing {
                    text: "Ctrl+Z",
                    font_size: 11.0,
                    color: Color::WHITE,
                    right_offset: None,
                }),
                ..MenuItem::plain(WidgetId::new(1), "Undo", Color::WHITE)
            },
            MenuItem {
                separator_before: true,
                ..MenuItem::plain(WidgetId::new(2), "Delete", Color::WHITE)
            },
        ];
        draw_menu(&mut frame, RectI::new(10, 20, 180, 80), &items, &style());
        let hits = frame.hits.regions();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].id, WidgetId::new(1));
        assert_eq!(hits[1].id, WidgetId::new(2));
        assert_eq!(hits[0].rect, RectI::new(14, 24, 172, 28));
        assert_eq!(hits[1].rect, RectI::new(14, 59, 172, 28));
    }
}
