//! Canvas blank-area context menu: Paste, Copy as PNG/SVG, Select all, Show grid, and Snap to objects.

use crate::icons::{self, Icon};
use crate::primitives::{menu_style, popup_rect};
use pl_core::{ids, AppState};
use rr_core::{Color, RectI};
use rr_frame::Frame;
use rr_widget::{
    draw_menu, menu_height as widget_menu_height, MenuItem, MenuItemTrailing, MenuStyle,
};

/// Menu item order matches `pl_core::ids::CANVAS_MENU_ITEMS`.
pub const LABELS: [&str; 6] = [
    "Paste",
    "Copy as PNG",
    "Copy as SVG",
    "Select all",
    "Show grid",
    "Snap to objects",
];
pub const SHORTCUTS: [&str; 6] = ["Ctrl+V", "", "", "Ctrl+A", "Ctrl+'", "Alt+S"];
pub const MENU_WIDTH: i32 = 200;
pub const ITEM_HEIGHT: i32 = 30;
const SEPARATOR_HEIGHT: i32 = 7;
const SEPARATORS_BEFORE: [usize; 3] = [1, 3, 4];
const ICON_SIZE: i32 = 15;
/// The visible center of FONT_HINT glyphs is about 5px above the baseline; compensate accordingly to align with the center of the hover background.
const MENU_TEXT_BASELINE_OFFSET: i32 = 5;

fn leading_paste(frame: &mut Frame, rect: RectI, color: Color) {
    icons::draw_centered(frame, Icon::CanvasMenuPaste, rect, ICON_SIZE, color);
}

fn leading_png(frame: &mut Frame, rect: RectI, color: Color) {
    icons::draw_centered(frame, Icon::CanvasMenuPng, rect, ICON_SIZE, color);
}

fn leading_svg(frame: &mut Frame, rect: RectI, color: Color) {
    icons::draw_centered(frame, Icon::CanvasMenuSvg, rect, ICON_SIZE, color);
}

fn leading_select_all(frame: &mut Frame, rect: RectI, color: Color) {
    icons::draw_centered(frame, Icon::CanvasMenuSelectAll, rect, ICON_SIZE, color);
}

fn leading_grid(frame: &mut Frame, rect: RectI, color: Color) {
    icons::draw_centered(frame, Icon::CanvasMenuGrid, rect, ICON_SIZE, color);
}

fn leading_snap(frame: &mut Frame, rect: RectI, color: Color) {
    icons::draw_centered(frame, Icon::CanvasMenuMagnet, rect, ICON_SIZE, color);
}

const LEADING: [fn(&mut Frame, RectI, Color); 6] = [
    leading_paste,
    leading_png,
    leading_svg,
    leading_select_all,
    leading_grid,
    leading_snap,
];

/// Total menu height, used for edge flipping.
pub fn menu_height() -> i32 {
    widget_menu_height(&style(), LABELS.len(), SEPARATORS_BEFORE.len())
}

fn style() -> MenuStyle {
    MenuStyle {
        label_x: 34,
        leading_x: 10,
        leading_y: (ITEM_HEIGHT - ICON_SIZE) / 2,
        leading_size: ICON_SIZE,
        ..menu_style(
            ITEM_HEIGHT,
            SEPARATOR_HEIGHT,
            ITEM_HEIGHT / 2 + MENU_TEXT_BASELINE_OFFSET,
        )
    }
}

/// Flip the menu left/up and clamp it within the canvas when it overflows the canvas edges.
pub fn menu_rect(state: &AppState, anchor: (i32, i32)) -> RectI {
    popup_rect(state, anchor, (MENU_WIDTH, menu_height()))
}

/// Whether an item is enabled: export and select-all require at least one element.
pub fn is_enabled(state: &AppState, index: usize) -> bool {
    match index {
        0 | 4 | 5 => true,
        1 | 2 | 3 => !state.canvas.scene.elements.is_empty(),
        _ => false,
    }
}

/// Draw the canvas context menu in logical pixel coordinates and register a hit region for each item.
pub fn draw_canvas_context_menu(frame: &mut Frame, state: &AppState, rect: RectI) {
    let items: Vec<MenuItem<'_>> = (0..LABELS.len())
        .map(|index| {
            let id = ids::CANVAS_MENU_ITEMS[index];
            let enabled = is_enabled(state, index);
            let label_color = if enabled {
                pl_theme::TEXT
            } else {
                pl_theme::TEXT_MUTED
            };
            let trailing = match index {
                4 => Some(MenuItemTrailing {
                    text: if state.canvas.show_grid { "✓" } else { "" },
                    font_size: pl_theme::FONT_META,
                    color: pl_theme::ACCENT,
                    right_offset: None,
                }),
                5 => Some(MenuItemTrailing {
                    text: if state.canvas.snap_to_objects {
                        "✓"
                    } else {
                        ""
                    },
                    font_size: pl_theme::FONT_META,
                    color: pl_theme::ACCENT,
                    right_offset: None,
                }),
                _ => (!SHORTCUTS[index].is_empty()).then_some(MenuItemTrailing {
                    text: SHORTCUTS[index],
                    font_size: pl_theme::FONT_META,
                    color: pl_theme::TEXT_MUTED,
                    right_offset: None,
                }),
            };
            MenuItem {
                id,
                label: pl_i18n::tr(LABELS[index]),
                label_color,
                row_highlight: enabled && state.is_hovered(id),
                separator_before: SEPARATORS_BEFORE.contains(&index),
                trailing,
                leading: Some(&LEADING[index] as &dyn Fn(&mut Frame, RectI, Color)),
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
        assert_eq!(
            menu_height(),
            8 + ITEM_HEIGHT * LABELS.len() as i32 + SEPARATOR_HEIGHT * 3
        );
    }

    #[test]
    fn export_items_require_scene_content() {
        let mut state = AppState::default();
        assert!(is_enabled(&state, 0));
        assert!(is_enabled(&state, 4));
        assert!(is_enabled(&state, 5));
        assert!(!is_enabled(&state, 1));
        assert!(!is_enabled(&state, 2));
        assert!(!is_enabled(&state, 3));
        state.canvas.scene.push(pl_canvas::CanvasElement::new(
            1,
            pl_canvas::ElementKind::Rect {
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 10.0,
            },
            pl_canvas::ElementStyle::default(),
        ));
        assert!(is_enabled(&state, 1));
        assert!(is_enabled(&state, 2));
        assert!(is_enabled(&state, 3));
        assert!(!is_enabled(&state, 6));
    }

    #[test]
    fn drawing_registers_hit_regions_for_all_items() {
        let state = AppState::default();
        let mut frame = Frame::new();
        frame.begin();
        draw_canvas_context_menu(
            &mut frame,
            &state,
            RectI::new(10, 20, MENU_WIDTH, menu_height()),
        );
        let hits: Vec<_> = frame.hits.regions().iter().map(|hit| hit.id).collect();
        assert_eq!(hits, ids::CANVAS_MENU_ITEMS);
    }
}
