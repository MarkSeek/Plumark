//! Ctrl+, settings panel: category navigation, search box, grouped setting cards, and
//! toggle/choice/stepper controls.
//!
//! Like the search dialog, it draws in logical pixel coordinates and registers hit
//! regions last so they cover the panels below.

use crate::icons::Icon;
use crate::primitives::{
    approx_text_width, caret, hline, outlined_panel, scrollbar, search_icon, text, vline,
};
use pl_core::settings::{group_rows, visible_rows, SettingControl, SettingRow};
use pl_core::{ids, scrollbar_geometry, AppState, SettingsCategory};
use rr_core::{Color, RectI};
use rr_frame::Frame;

const DIALOG_MAX_WIDTH: i32 = 1000;
const DIALOG_MAX_HEIGHT: i32 = 680;
const NAV_WIDTH: i32 = 236;
const SEARCH_HEIGHT: i32 = 42;
const HEADER_HEIGHT: i32 = 54;
const CATEGORY_HEIGHT: i32 = 38;
const SECTION_TITLE_HEIGHT: i32 = 30;
const ROW_HEIGHT: i32 = 64;
/// Text input rows need extra vertical space for the input and its description.
const TEXT_ROW_HEIGHT: i32 = 88;
const SECTION_GAP: i32 = 22;

fn row_height(row: SettingRow) -> i32 {
    match row.control {
        SettingControl::Text { .. } => TEXT_ROW_HEIGHT,
        _ => ROW_HEIGHT,
    }
}

/// Position of the settings panel: centered with a margin around the window.
pub fn dialog_rect(state: &AppState) -> RectI {
    let width = (state.canvas_width() - 32).min(DIALOG_MAX_WIDTH).max(320);
    let height = (state.canvas_height() - 32).min(DIALOG_MAX_HEIGHT).max(280);
    RectI::new(
        ((state.canvas_width() - width) / 2).max(0),
        ((state.canvas_height() - height) / 2).max(0),
        width,
        height,
    )
}

fn nav_width(dialog: RectI) -> i32 {
    NAV_WIDTH.min(dialog.width * 2 / 5).max(120)
}

/// Search input rectangle.
pub fn search_input_rect(dialog: RectI) -> RectI {
    RectI::new(
        dialog.x + 12,
        dialog.y + 12,
        nav_width(dialog) - 24,
        SEARCH_HEIGHT,
    )
}

/// Close button rectangle.
pub fn close_rect(dialog: RectI) -> RectI {
    RectI::new(dialog.right() - 42, dialog.y + 13, 28, 28)
}

/// Left-side category row rectangle.
pub fn category_rect(dialog: RectI, index: usize) -> RectI {
    RectI::new(
        dialog.x + 10,
        dialog.y + SEARCH_HEIGHT + 28 + index as i32 * CATEGORY_HEIGHT,
        nav_width(dialog) - 20,
        CATEGORY_HEIGHT - 4,
    )
}

/// Scrollable content area on the right.
pub fn content_rect(dialog: RectI) -> RectI {
    let x = dialog.x + nav_width(dialog);
    RectI::new(
        x + 1,
        dialog.y + HEADER_HEIGHT,
        dialog.width - nav_width(dialog) - 1,
        dialog.height - HEADER_HEIGHT,
    )
}

/// Scrollbar track rectangle, used for click-to-jump on the track.
pub fn scroll_track_rect(dialog: RectI) -> RectI {
    let content = content_rect(dialog);
    RectI::new(
        content.right() - 10,
        content.y + 8,
        4,
        (content.height - 16).max(0),
    )
}

/// Full content height of the currently visible settings rows.
pub fn content_height(state: &AppState) -> i32 {
    let groups = group_rows(&visible_rows(state));
    let mut height = 10;
    for (_, group) in groups {
        height += SECTION_TITLE_HEIGHT;
        for row in group {
            height += row_height(row);
        }
        height += SECTION_GAP;
    }
    height
}

/// Maximum scroll offset of the content area.
pub fn max_settings_scroll(state: &AppState) -> i32 {
    (content_height(state) - content_rect(dialog_rect(state)).height).max(0)
}

/// Compute rectangles for visible settings rows at the current scroll position, in the same order as `settings_row(index)`.
pub fn visible_row_rects(state: &AppState, dialog: RectI) -> Vec<(SettingRow, RectI)> {
    let content = content_rect(dialog);
    let groups = group_rows(&visible_rows(state));
    let mut y = content.y + 10 - state.settings.scroll_y;
    let mut rows = Vec::new();
    for (_, group) in groups {
        y += SECTION_TITLE_HEIGHT;
        for row in group {
            rows.push((
                row,
                RectI::new(
                    content.x + 20,
                    y,
                    (content.width - 44).max(40),
                    row_height(row),
                ),
            ));
            y += row_height(row);
        }
        y += SECTION_GAP;
    }
    rows
}

/// Rectangle of a single settings row; returns `None` when invisible or out of bounds.
pub fn row_rect(state: &AppState, dialog: RectI, index: usize) -> Option<RectI> {
    let content = content_rect(dialog);
    let (_, rect) = visible_row_rects(state, dialog).into_iter().nth(index)?;
    (rect.bottom() >= content.y && rect.y <= content.y + content.height).then_some(rect)
}

/// Draw the settings panel.
pub fn draw_settings_dialog(frame: &mut Frame, state: &AppState, input_focused: bool) {
    let dialog = dialog_rect(state);
    frame.rect(
        RectI::new(0, 0, state.canvas_width(), state.canvas_height()),
        pl_theme::SCRIM,
    );
    frame.round_rect(
        RectI::new(dialog.x + 3, dialog.y + 5, dialog.width, dialog.height),
        10,
        Color::rgba(0, 0, 0, 110),
    );
    outlined_panel(frame, dialog, 10, pl_theme::ELEVATED, pl_theme::BORDER);

    let nav_width = nav_width(dialog);
    frame.rect(
        RectI::new(dialog.x + 1, dialog.y + 1, nav_width - 1, dialog.height - 2),
        pl_theme::PANEL,
    );
    vline(
        frame,
        dialog.x + nav_width,
        dialog.y + 1,
        dialog.height - 2,
        pl_theme::BORDER,
    );

    frame.push_clip(RectI::new(
        dialog.x + 1,
        dialog.y + 1,
        nav_width - 1,
        dialog.height - 2,
    ));
    draw_search_input(frame, state, dialog, input_focused);
    draw_categories(frame, state, dialog);
    frame.pop_clip();
    draw_header(frame, state, dialog);
    draw_content(frame, state, dialog);
}

fn draw_search_input(frame: &mut Frame, state: &AppState, dialog: RectI, focused: bool) {
    let input = search_input_rect(dialog);
    outlined_panel(frame, input, 6, pl_theme::INPUT, pl_theme::BORDER);
    search_icon(frame, input.x + 10, input.y + 13, pl_theme::ICON);
    frame.hit_rect(ids::SETTINGS_SEARCH_INPUT, input);

    let text_x = input.x + 34;
    let baseline = input.y + 27;
    let displayed = state.settings.displayed_query();
    if displayed.is_empty() {
        text(
            frame,
            text_x,
            baseline,
            pl_i18n::tr("Search settings"),
            pl_theme::FONT_HINT,
            pl_theme::TEXT_MUTED,
        );
    } else {
        text(
            frame,
            text_x,
            baseline,
            &displayed,
            pl_theme::FONT_HINT,
            pl_theme::TEXT,
        );
        if let Some((start, end)) = state.settings.query_selection_range() {
            let start_x = text_x
                + approx_text_width(
                    &displayed[..start.min(displayed.len())],
                    pl_theme::FONT_HINT,
                ) as i32;
            let width = approx_text_width(
                &displayed[start.min(displayed.len())..end.min(displayed.len())],
                pl_theme::FONT_HINT,
            )
            .max(1.0) as i32;
            frame.rect(
                RectI::new(start_x, input.y + 9, width, 19),
                pl_theme::SELECTION_DIM,
            );
        }
    }
    if focused {
        let cursor = state.settings.cursor.min(state.settings.query.len());
        let caret_x =
            text_x + approx_text_width(&state.settings.query[..cursor], pl_theme::FONT_HINT) as i32;
        let caret_top = input.y + 9;
        caret(frame, caret_x, caret_top, input.y + 28, pl_theme::CURSOR);
        frame.set_ime_cursor(RectI::new(caret_x, caret_top, 1, 19));
    }
}

fn draw_categories(frame: &mut Frame, state: &AppState, dialog: RectI) {
    let searching = !state.settings.query.trim().is_empty();
    for (index, category) in SettingsCategory::ALL.iter().enumerate() {
        let id = ids::settings_category(index);
        let rect = category_rect(dialog, index);
        if *category == state.settings.category && !searching {
            frame.round_rect(rect, 5, pl_theme::ACTIVE);
        } else if state.is_hovered(id) {
            frame.round_rect(rect, 5, pl_theme::HOVER);
        }
        frame.round_rect(
            RectI::new(rect.x + 8, rect.y + 12, 8, 8),
            4,
            if *category == state.settings.category && !searching {
                pl_theme::ACCENT
            } else {
                pl_theme::ICON
            },
        );
        text(
            frame,
            rect.x + 25,
            rect.y + 23,
            category.label(),
            pl_theme::FONT_HINT,
            if *category == state.settings.category && !searching {
                pl_theme::TEXT
            } else {
                pl_theme::TEXT_SECONDARY
            },
        );
        frame.hit_rect(id, rect);
    }
}

/// Horizontal positions of the header title, separator, and category label.
///
/// The title width is measured instead of assumed so translated titles and font
/// changes cannot make the following segments overlap it. The label is clipped
/// before the close button so narrow dialogs still stay clear of it.
fn header_text_layout(dialog: RectI, title: &str) -> (i32, i32, i32, f32) {
    let content = content_rect(dialog);
    let title_x = content.x + 20;
    let separator_x = title_x + approx_text_width(title, pl_theme::FONT_SUBTITLE) as i32 + 8;
    let label_x = separator_x + approx_text_width("›", pl_theme::FONT_SUBTITLE) as i32 + 4;
    let label_max_width = (close_rect(dialog).x - 10 - label_x).max(0) as f32;
    (title_x, separator_x, label_x, label_max_width)
}

fn draw_header(frame: &mut Frame, state: &AppState, dialog: RectI) {
    let content = content_rect(dialog);
    let label = if state.settings.query.trim().is_empty() {
        pl_i18n::tr(state.settings.category.label())
    } else {
        pl_i18n::tr("Search Results")
    };
    let title = pl_i18n::tr("Settings");
    let (title_x, separator_x, label_x, label_max_width) = header_text_layout(dialog, &title);
    text(
        frame,
        title_x,
        dialog.y + 34,
        &title,
        pl_theme::FONT_SUBTITLE,
        pl_theme::TEXT,
    );
    text(
        frame,
        separator_x,
        dialog.y + 34,
        "›",
        pl_theme::FONT_SUBTITLE,
        pl_theme::TEXT_FAINT,
    );
    text(
        frame,
        label_x,
        dialog.y + 34,
        fit_text(&label, label_max_width, pl_theme::FONT_HINT),
        pl_theme::FONT_HINT,
        pl_theme::TEXT_MUTED,
    );

    let close = close_rect(dialog);
    frame.round_rect(
        close,
        5,
        if state.is_hovered(ids::SETTINGS_CLOSE) {
            pl_theme::HOVER
        } else {
            pl_theme::INPUT
        },
    );
    text(
        frame,
        close.x + 9,
        close.y + 20,
        "×",
        pl_theme::FONT_SUBTITLE,
        pl_theme::TEXT_SECONDARY,
    );
    frame.hit_rect(ids::SETTINGS_CLOSE, close);
    hline(
        frame,
        content.x,
        dialog.y + HEADER_HEIGHT,
        content.width,
        pl_theme::BORDER,
    );
}

fn draw_content(frame: &mut Frame, state: &AppState, dialog: RectI) {
    let content = content_rect(dialog);
    let rows = visible_rows(state);
    let groups = group_rows(&rows);
    let scroll_y = state.settings.scroll_y;
    frame.push_clip(content);

    let mut y = content.y + 10 - scroll_y;
    let mut row_index = 0usize;
    for (section, group) in groups {
        text(
            frame,
            content.x + 20,
            y + 16,
            pl_i18n::tr(section),
            pl_theme::FONT_HINT,
            pl_theme::TEXT_MUTED,
        );
        y += SECTION_TITLE_HEIGHT;
        let card_height: i32 = group.iter().map(|row| row_height(*row)).sum();
        let card = RectI::new(content.x + 20, y, (content.width - 44).max(40), card_height);
        frame.round_rect(card, 8, pl_theme::INPUT);
        let mut group_index = 0usize;
        for row in &group {
            let row_rect = RectI::new(card.x, y, card.width, row_height(*row));
            y += row_rect.height;
            if group_index > 0 {
                hline(
                    frame,
                    row_rect.x + 16,
                    row_rect.y,
                    row_rect.width - 32,
                    pl_theme::BORDER,
                );
            }
            // Register the row hit first; text inputs register theirs later to cover it.
            frame.hit_rect(ids::settings_row(row_index), row_rect);
            draw_row(frame, state, row, row_rect, row_index);
            row_index += 1;
            group_index += 1;
        }
        y += SECTION_GAP;
    }

    if rows.is_empty() {
        text(
            frame,
            content.x + 24,
            content.y + 46,
            pl_i18n::tr("No matching settings"),
            pl_theme::FONT_HINT,
            pl_theme::TEXT_MUTED,
        );
    }
    frame.pop_clip();

    let max_scroll = max_settings_scroll(state);
    if max_scroll > 0 {
        let geometry =
            scrollbar_geometry(content.y, content.height, content_height(state), scroll_y);
        scrollbar(
            frame,
            content.right() - 8,
            geometry.track_top,
            geometry.track_height,
            geometry.thumb_y,
            geometry.thumb_height,
            pl_theme::SCROLL_TRACK,
            pl_theme::SCROLL_THUMB,
        );
        frame.hit_rect(
            ids::SETTINGS_SCROLL,
            RectI::new(content.right() - 14, content.y, 12, content.height),
        );
    }
}

fn draw_row(frame: &mut Frame, state: &AppState, row: &SettingRow, rect: RectI, index: usize) {
    let value = state.settings.values.value_text(state, row.id);
    let control_width = 160;
    let text_width = (rect.width - control_width - 32).max(80) as f32;
    text(
        frame,
        rect.x + 16,
        rect.y + 26,
        pl_i18n::tr(row.title),
        pl_theme::FONT_HINT,
        pl_theme::TEXT,
    );
    text(
        frame,
        rect.x + 16,
        rect.y + 47,
        fit_text(
            &pl_i18n::tr(row.description),
            text_width,
            pl_theme::FONT_META,
        ),
        pl_theme::FONT_META,
        pl_theme::TEXT_MUTED,
    );

    match row.control {
        SettingControl::Toggle => {
            let on = state.settings.values.is_on(row.id);
            let switch = RectI::new(rect.right() - 66, rect.y + 21, 44, 24);
            frame.round_rect(
                switch,
                12,
                if on {
                    pl_theme::ACCENT
                } else {
                    pl_theme::SCROLL_TRACK
                },
            );
            let knob_x = if on {
                switch.right() - 22
            } else {
                switch.x + 2
            };
            frame.round_rect(
                RectI::new(knob_x, switch.y + 2, 20, 20),
                10,
                if on {
                    pl_theme::TEXT
                } else {
                    pl_theme::SCROLL_THUMB
                },
            );
        }
        SettingControl::Choice(_) => {
            let pill = RectI::new(rect.right() - 150, rect.y + 18, 134, 28);
            frame.round_rect(pill, 6, pl_theme::ELEVATED);
            text(
                frame,
                pill.x + 26,
                pill.y + 19,
                &value,
                pl_theme::FONT_HINT,
                pl_theme::TEXT_SECONDARY,
            );
            crate::icons::draw(
                frame,
                Icon::ChevronDown,
                pill.right() - 20,
                pill.y + 9,
                10,
                pl_theme::ICON,
            );
        }
        SettingControl::Stepper { .. } => {
            let minus = RectI::new(rect.right() - 96, rect.y + 19, 26, 26);
            let plus = RectI::new(rect.right() - 28, rect.y + 19, 26, 26);
            frame.round_rect(
                minus,
                5,
                if state.is_hovered(ids::settings_step_minus(index)) {
                    pl_theme::HOVER
                } else {
                    pl_theme::ELEVATED
                },
            );
            frame.round_rect(
                plus,
                5,
                if state.is_hovered(ids::settings_step_plus(index)) {
                    pl_theme::HOVER
                } else {
                    pl_theme::ELEVATED
                },
            );
            text(
                frame,
                minus.x + 8,
                minus.y + 18,
                "−",
                pl_theme::FONT_HINT,
                pl_theme::TEXT_SECONDARY,
            );
            text(
                frame,
                plus.x + 7,
                plus.y + 18,
                "+",
                pl_theme::FONT_HINT,
                pl_theme::TEXT_SECONDARY,
            );
            let label_width = approx_text_width(&value, pl_theme::FONT_HINT) as i32;
            text(
                frame,
                (minus.right() + plus.x - label_width) / 2,
                rect.y + 38,
                &value,
                pl_theme::FONT_HINT,
                pl_theme::TEXT,
            );
            frame.hit_rect(ids::settings_step_minus(index), minus);
            frame.hit_rect(ids::settings_step_plus(index), plus);
        }
        SettingControl::Text { secret } => {
            let id = ids::settings_llm_input(row.id);
            let input = RectI::new(rect.right() - 176, rect.y + 24, 156, 28);
            outlined_panel(
                frame,
                input,
                6,
                if state.settings.focused_input == Some(row.id) {
                    pl_theme::ELEVATED
                } else {
                    pl_theme::INPUT
                },
                pl_theme::BORDER,
            );
            let field = state.settings.text_field(row.id);
            let displayed = field
                .map(|field| field.displayed())
                .unwrap_or_else(|| value.clone());
            let shown = if secret && !displayed.is_empty() {
                "•".repeat(displayed.chars().count().clamp(4, 16))
            } else {
                displayed
            };
            let label = fit_text(&shown, 140.0, pl_theme::FONT_HINT);
            text(
                frame,
                input.x + 8,
                input.y + 19,
                &label,
                pl_theme::FONT_HINT,
                pl_theme::TEXT,
            );
            if state.settings.focused_input == Some(row.id) {
                if let Some(field) = field {
                    let cursor = field.cursor.min(field.text.len());
                    let caret_x = input.x
                        + 8
                        + approx_text_width(&field.text[..cursor], pl_theme::FONT_HINT) as i32;
                    caret(frame, caret_x, input.y + 6, input.y + 22, pl_theme::CURSOR);
                    frame.set_ime_cursor(RectI::new(caret_x, input.y + 6, 1, 16));
                }
            }
            frame.hit_rect(id, input);
        }
        SettingControl::Info => {
            let label_width = approx_text_width(&value, pl_theme::FONT_HINT) as i32;
            text(
                frame,
                rect.right() - 20 - label_width,
                rect.y + 36,
                fit_text(&value, 160.0, pl_theme::FONT_HINT),
                pl_theme::FONT_HINT,
                pl_theme::ACCENT,
            );
        }
    }
}

/// Truncate long text by estimated width so description text does not overlap controls.
fn fit_text(value: &str, max_width: f32, font: f32) -> String {
    if approx_text_width(value, font) <= max_width {
        return value.to_owned();
    }
    let mut result = String::new();
    for character in value.chars() {
        let candidate = format!("{result}{character}…");
        if approx_text_width(&candidate, font) > max_width {
            break;
        }
        result.push(character);
    }
    result.push('…');
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_and_controls_fit_small_viewport() {
        let state = AppState::new(360, 260);
        let dialog = dialog_rect(&state);
        assert!(dialog.width > 0 && dialog.height > 0);
        assert!(dialog.x >= 0 && dialog.y >= 0);
        assert!(search_input_rect(dialog).width > 0);
        assert!(close_rect(dialog).x > dialog.x);
        assert!(content_rect(dialog).height > 0);
    }

    #[test]
    fn content_scroll_grows_with_visible_rows() {
        let mut state = AppState::new(900, 600);
        state.settings.select_category(SettingsCategory::General);
        assert!(content_height(&state) > 0);
        let all_height = content_height(&state);
        state.settings.insert_text("font");
        assert!(content_height(&state) < all_height);
    }

    #[test]
    fn header_title_and_category_do_not_overlap() {
        for width in [320, 360, 900, 1112] {
            let state = AppState::new(width, 700);
            let dialog = dialog_rect(&state);
            let mut frame = Frame::new();
            draw_header(&mut frame, &state, dialog);
            let mut spans: Vec<(i32, i32)> = Vec::new();
            for command in &frame.commands {
                if let rr_frame::DrawCommand::Text {
                    x, text, font_size, ..
                } = command
                {
                    spans.push((*x, *x + approx_text_width(text, *font_size) as i32));
                }
            }
            assert!(spans.len() >= 4, "expected four header text runs");
            for pair in spans.windows(2) {
                assert!(
                    pair[0].1 <= pair[1].0,
                    "header text spans overlap at width {width}: {:?} and {:?}",
                    pair[0],
                    pair[1]
                );
            }
        }
    }
}
