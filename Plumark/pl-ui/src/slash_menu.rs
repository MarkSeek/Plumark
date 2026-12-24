//! Slash-command menu: Notion-style block palette with filter header, grouped items,
//! theme-adapted icon badges, scrollable list, and keyboard-hint footer.
//!
//! The query is typed in the editor after `/`; this module only renders the popup and
//! registers hit regions and the scroll region in logical-pixel coordinates.

use crate::icons::{self, Icon};
use crate::primitives::{approx_text_width, hline, outlined_panel, scrollbar, text};
use pl_core::{
    slash_badge, AppState, ScrollbarGeometry, SlashBadge, SlashBlockKind, SlashSection, SLASH_ITEMS,
};
use rr_core::RectI;
use rr_frame::Frame;

/// Overall popup width and the height of its header, item list, and footer.
pub const MENU_WIDTH: i32 = 300;
pub const HEADER_HEIGHT: i32 = 42;
pub const LIST_HEIGHT: i32 = 276;
pub const FOOTER_HEIGHT: i32 = 26;
pub const MENU_HEIGHT: i32 = HEADER_HEIGHT + LIST_HEIGHT + FOOTER_HEIGHT;

const FILTER_MARGIN: i32 = 8;
const FILTER_HEIGHT: i32 = 28;
const SECTION_HEIGHT: i32 = 20;
pub const ITEM_HEIGHT: i32 = 42;
pub const ITEM_GAP: i32 = 1;
/// Wheel step in logical pixels per line of wheel delta, roughly one menu row.
pub const WHEEL_ROW_PITCH: i32 = ITEM_HEIGHT + ITEM_GAP;
const ITEM_MARGIN_X: i32 = 5;
const BADGE_SIZE: i32 = 28;
const SCROLL_HIT_WIDTH: i32 = 12;

/// Compact typography used throughout the slash menu.
const FONT_FILTER: f32 = 12.0;
const FONT_SECTION: f32 = 10.5;
const FONT_LABEL: f32 = 13.0;
const FONT_DESCRIPTION: f32 = 11.0;
const FONT_FOOTER: f32 = 10.5;
const FONT_BADGE: f32 = 12.0;

/// Y coordinates of section headers and rows, relative to the top of the item list.
struct RowLayout {
    sections: Vec<(i32, &'static str)>,
    item_y: Vec<i32>,
    content_height: i32,
}

fn layout_rows(results: &[usize]) -> RowLayout {
    let mut y = 4;
    let mut section = None;
    let mut sections = Vec::new();
    let mut item_y = Vec::with_capacity(results.len());
    for &index in results {
        let item = &SLASH_ITEMS[index];
        if section != Some(item.section) {
            if section.is_some() {
                y += 6;
            }
            let label = match item.section {
                SlashSection::Basic => "BASIC BLOCKS",
                SlashSection::Advanced => "ADVANCED",
            };
            sections.push((y, label));
            y += SECTION_HEIGHT;
            section = Some(item.section);
        }
        item_y.push(y);
        y += ITEM_HEIGHT + ITEM_GAP;
    }
    RowLayout {
        sections,
        item_y,
        content_height: y + 4,
    }
}

/// Maximum vertical scroll offset of the item list for the current query.
pub fn max_scroll(state: &AppState) -> i32 {
    let query = state
        .slash_menu()
        .map(|menu| menu.query.as_str())
        .unwrap_or("");
    (layout_rows(&pl_core::filter_slash_items(query)).content_height - LIST_HEIGHT).max(0)
}

/// Convert wheel delta (in lines) to logical pixels, about one block row per notch.
pub fn wheel_pixels(delta_lines: f32) -> i32 {
    (delta_lines * WHEEL_ROW_PITCH as f32).round() as i32
}

/// Scrollbar geometry of the item list, shared by drawing, hit testing, and dragging.
pub fn scrollbar_geometry(state: &AppState) -> Option<ScrollbarGeometry> {
    let menu = state.slash_menu()?;
    let rows = layout_rows(&pl_core::filter_slash_items(&menu.query));
    let geometry = pl_core::scrollbar_geometry(
        menu_rect(state).y + HEADER_HEIGHT,
        LIST_HEIGHT,
        rows.content_height,
        menu.scroll_y,
    );
    (geometry.max_scroll > 0).then_some(geometry)
}

/// Scroll the item list so the currently highlighted row stays visible.
pub fn ensure_selected_visible(state: &mut AppState) {
    let Some(menu) = state.slash_menu().cloned() else {
        return;
    };
    let results = pl_core::filter_slash_items(&menu.query);
    let rows = layout_rows(&results);
    let Some(&item_y) = rows.item_y.get(menu.selected) else {
        return;
    };
    let max = (rows.content_height - LIST_HEIGHT).max(0);
    let scroll = menu.scroll_y.clamp(0, max);
    let target = if item_y < scroll {
        item_y
    } else if item_y + ITEM_HEIGHT > scroll + LIST_HEIGHT {
        item_y + ITEM_HEIGHT - LIST_HEIGHT
    } else {
        scroll
    };
    state.scroll_slash_menu(target - scroll, max);
}

/// Popup rectangle near the caret, flipped above or clamped inside the canvas when needed.
pub fn menu_rect(state: &AppState) -> RectI {
    let anchor = state.slash_menu_anchor.get();
    let width = MENU_WIDTH.min(state.canvas_width());
    let height = MENU_HEIGHT.min(state.canvas_height());
    let mut x = anchor.0 - 12;
    let mut y = anchor.1 + 10;
    if x + width > state.canvas_width() {
        x = state.canvas_width() - width;
    }
    if y + height > state.canvas_height() {
        let above = anchor.1 - height - 24;
        y = if above >= 0 {
            above
        } else {
            state.canvas_height() - height
        };
    }
    RectI::new(
        x.clamp(0, (state.canvas_width() - width).max(0)),
        y.clamp(0, (state.canvas_height() - height).max(0)),
        width,
        height,
    )
}

/// Rectangle of the scrollable item list, shared by drawing and scrolling.
pub fn list_rect(rect: RectI) -> RectI {
    RectI::new(rect.x, rect.y + HEADER_HEIGHT, rect.width, LIST_HEIGHT)
}

/// Draw the tinted icon badge of a slash-menu item.
fn draw_badge(frame: &mut Frame, kind: SlashBlockKind, rect: RectI) {
    let (bg, fg) = match slash_badge(kind) {
        SlashBadge::Text => (pl_theme::SLASH_BADGE_TEXT_BG, pl_theme::ACCENT),
        SlashBadge::List => (pl_theme::SLASH_BADGE_LIST_BG, pl_theme::SLASH_BADGE_LIST),
        SlashBadge::Advanced => (pl_theme::SLASH_BADGE_ADVANCED_BG, pl_theme::CODE),
    };
    frame.round_rect(rect, 6, bg);
    let cx = rect.x + rect.width / 2;
    let cy = rect.y + rect.height / 2;
    match kind {
        SlashBlockKind::Text
        | SlashBlockKind::Heading1
        | SlashBlockKind::Heading2
        | SlashBlockKind::Heading3 => {
            let label = match kind {
                SlashBlockKind::Text => "Aa",
                SlashBlockKind::Heading1 => "H1",
                SlashBlockKind::Heading2 => "H2",
                _ => "H3",
            };
            let width = approx_text_width(label, FONT_BADGE).round() as i32;
            text(frame, cx - width / 2, cy + 4, label, FONT_BADGE, fg);
        }
        SlashBlockKind::BulletedList => {
            for row in 0..3 {
                let row_y = cy - 7 + row * 7;
                frame.round_rect(RectI::new(rect.x + 6, row_y - 1, 3, 3), 1, fg);
                frame.line(rect.x + 12, row_y + 1, rect.right() - 6, row_y + 1, 2, fg);
            }
        }
        SlashBlockKind::NumberedList => {
            for row in 0..3 {
                let row_y = cy - 7 + row * 7;
                text(
                    frame,
                    rect.x + 5,
                    row_y + 3,
                    &(row + 1).to_string(),
                    8.0,
                    fg,
                );
                frame.line(rect.x + 13, row_y + 1, rect.right() - 6, row_y + 1, 2, fg);
            }
        }
        SlashBlockKind::ToDo => {
            let x0 = rect.x + 5;
            let y0 = rect.y + 7;
            let x1 = x0 + 10;
            let y1 = y0 + 10;
            frame.line(x0, y0, x1, y0, 2, fg);
            frame.line(x0, y1, x1, y1, 2, fg);
            frame.line(x0, y0, x0, y1, 2, fg);
            frame.line(x1, y0, x1, y1, 2, fg);
            frame.line(
                rect.x + 18,
                rect.y + 10,
                rect.right() - 5,
                rect.y + 10,
                2,
                fg,
            );
            frame.line(
                rect.x + 18,
                rect.y + 17,
                rect.right() - 7,
                rect.y + 17,
                2,
                fg,
            );
        }
        SlashBlockKind::Quote => {
            frame.line(rect.x + 6, rect.y + 6, rect.x + 6, rect.bottom() - 6, 3, fg);
            frame.line(rect.x + 11, rect.y + 9, rect.right() - 5, rect.y + 9, 2, fg);
            frame.line(
                rect.x + 11,
                rect.y + 17,
                rect.right() - 7,
                rect.y + 17,
                2,
                fg,
            );
        }
        SlashBlockKind::Code => {
            let label = "</>";
            let width = approx_text_width(label, FONT_BADGE - 1.0).round() as i32;
            text(frame, cx - width / 2, cy + 4, label, FONT_BADGE - 1.0, fg);
        }
        SlashBlockKind::Divider => {
            frame.line(rect.x + 5, cy - 2, rect.right() - 5, cy - 2, 2, fg);
            frame.line(rect.x + 5, cy + 3, rect.right() - 5, cy + 3, 2, fg);
        }
        SlashBlockKind::Table => {
            let x0 = rect.x + 5;
            let y0 = rect.y + 6;
            let x1 = rect.right() - 5;
            let y1 = rect.bottom() - 6;
            let xm = (x0 + x1) / 2;
            let ym = (y0 + y1) / 2;
            frame.line(x0, y0, x1, y0, 1, fg);
            frame.line(x0, y1, x1, y1, 1, fg);
            frame.line(x0, y0, x0, y1, 1, fg);
            frame.line(x1, y0, x1, y1, 1, fg);
            frame.line(xm, y0, xm, y1, 1, fg);
            frame.line(x0, ym, x1, ym, 1, fg);
        }
    }
}

/// Draw the slash-command popup and register its item and scroll hit regions last.
pub fn draw(frame: &mut Frame, state: &AppState, rect: RectI) {
    let Some(menu) = state.slash_menu() else {
        return;
    };
    outlined_panel(frame, rect, 8, pl_theme::ELEVATED, pl_theme::BORDER);
    frame.hit_rect(pl_core::ids::SLASH_MENU, rect);

    // Filter display: shows the characters typed after "/" or the italic placeholder.
    let filter = RectI::new(
        rect.x + FILTER_MARGIN,
        rect.y + 7,
        rect.width - FILTER_MARGIN * 2,
        FILTER_HEIGHT,
    );
    frame.round_rect(filter, 5, pl_theme::INPUT);
    icons::draw(
        frame,
        Icon::Search,
        filter.x + 8,
        filter.y + (FILTER_HEIGHT - 13) / 2,
        13,
        pl_theme::TEXT_MUTED,
    );
    let filter_text = if menu.query.is_empty() {
        pl_i18n::tr("Filter blocks...")
    } else {
        menu.query.clone()
    };
    text(
        frame,
        filter.x + 27,
        filter.y + FILTER_HEIGHT / 2 + 4,
        filter_text,
        FONT_FILTER,
        if menu.query.is_empty() {
            pl_theme::TEXT_MUTED
        } else {
            pl_theme::TEXT
        },
    );

    let results = pl_core::filter_slash_items(&menu.query);
    let rows = layout_rows(&results);
    let list = list_rect(rect);
    let scroll_max = (rows.content_height - list.height).max(0);
    let scroll_y = menu.scroll_y.clamp(0, scroll_max);

    frame.push_clip(list);
    for (y, label) in &rows.sections {
        let section_y = list.y + y - scroll_y;
        if section_y + SECTION_HEIGHT < list.y || section_y > list.bottom() {
            continue;
        }
        text(
            frame,
            rect.x + 14,
            section_y + SECTION_HEIGHT / 2 + 3,
            pl_i18n::tr(label),
            FONT_SECTION,
            pl_theme::TEXT_MUTED,
        );
    }
    for (row, &item_index) in results.iter().enumerate() {
        let y = list.y + rows.item_y[row] - scroll_y;
        if y + ITEM_HEIGHT < list.y || y > list.bottom() {
            continue;
        }
        let item_rect = RectI::new(
            rect.x + ITEM_MARGIN_X,
            y,
            rect.width - ITEM_MARGIN_X * 2,
            ITEM_HEIGHT,
        );
        let id = pl_core::ids::slash_item(row);
        let selected = row == menu.selected;
        if selected {
            frame.round_rect(item_rect, 6, pl_theme::SLASH_SELECTED_BG);
        } else if state.is_hovered(id) {
            frame.round_rect(item_rect, 6, pl_theme::HOVER);
        }
        let badge_rect = RectI::new(
            item_rect.x + 7,
            y + (ITEM_HEIGHT - BADGE_SIZE) / 2,
            BADGE_SIZE,
            BADGE_SIZE,
        );
        draw_badge(frame, SLASH_ITEMS[item_index].kind, badge_rect);
        let text_x = badge_rect.right() + 10;
        text(
            frame,
            text_x,
            y + 19,
            pl_i18n::tr(SLASH_ITEMS[item_index].label),
            FONT_LABEL,
            if selected {
                pl_theme::ACCENT
            } else {
                pl_theme::TEXT
            },
        );
        text(
            frame,
            text_x,
            y + 34,
            pl_i18n::tr(SLASH_ITEMS[item_index].description),
            FONT_DESCRIPTION,
            pl_theme::TEXT_MUTED,
        );
        frame.hit_rect(id, item_rect);
    }
    if results.is_empty() {
        let label = pl_i18n::tr("No matching blocks");
        let width = approx_text_width(&label, FONT_FILTER).round() as i32;
        text(
            frame,
            rect.x + (rect.width - width) / 2,
            list.y + LIST_HEIGHT / 2 + 4,
            label,
            FONT_FILTER,
            pl_theme::TEXT_MUTED,
        );
    }
    frame.pop_clip();

    if let Some(geometry) = scrollbar_geometry(state) {
        let track_x = rect.right() - 8;
        scrollbar(
            frame,
            track_x,
            geometry.track_top,
            geometry.track_height,
            geometry.thumb_y,
            geometry.thumb_height,
            pl_theme::SCROLL_TRACK,
            pl_theme::SCROLL_THUMB,
        );
        frame.hit_rect(
            pl_core::ids::SLASH_MENU_SCROLL,
            RectI::new(
                rect.right() - SCROLL_HIT_WIDTH,
                list.y,
                SCROLL_HIT_WIDTH,
                list.height,
            ),
        );
    }

    let footer_y = rect.bottom() - FOOTER_HEIGHT;
    hline(
        frame,
        rect.x + 1,
        footer_y,
        rect.width - 2,
        pl_theme::BORDER,
    );
    let hint = pl_i18n::tr("↑↓ to navigate · Enter to insert · Esc to dismiss");
    let hint_width = approx_text_width(&hint, FONT_FOOTER).round() as i32;
    text(
        frame,
        rect.x + (rect.width - hint_width) / 2,
        footer_y + FOOTER_HEIGHT / 2 + 3,
        hint,
        FONT_FOOTER,
        pl_theme::TEXT_MUTED,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame_for(state: &AppState) -> Frame {
        let mut frame = Frame::new();
        let rect = menu_rect(state);
        draw(&mut frame, state, rect);
        frame
    }

    #[test]
    fn menu_rect_flips_above_when_near_bottom() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.slash_menu_anchor.set((300, 600));
        state.open_slash_menu(0);
        let rect = menu_rect(&state);
        assert!(rect.bottom() <= 647);
        assert!(rect.y < 600);
    }

    #[test]
    fn draws_items_and_registers_topmost_hits() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.lines = vec!["/".to_owned()];
        state.set_wysiwyg_cursor(1);
        state.slash_menu_anchor.set((300, 200));
        state.open_slash_menu(0);
        state.refresh_slash_menu();
        let frame = frame_for(&state);
        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| region.id == pl_core::ids::slash_item(0)));
        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| region.id == pl_core::ids::SLASH_MENU));
    }

    #[test]
    fn filtered_query_registers_only_matching_items() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.lines = vec!["/h".to_owned()];
        state.set_wysiwyg_cursor(2);
        state.slash_menu_anchor.set((300, 200));
        state.open_slash_menu(0);
        state.refresh_slash_menu();
        let frame = frame_for(&state);
        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| region.id == pl_core::ids::slash_item(2)));
        assert!(frame
            .hits
            .regions()
            .iter()
            .all(|region| region.id != pl_core::ids::slash_item(SLASH_ITEMS.len() - 1)));
    }
}
