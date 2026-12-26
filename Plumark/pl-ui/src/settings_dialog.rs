//! Ctrl+, settings panel: category navigation, search box, grouped setting cards, and
//! toggle/choice/stepper controls.
//!
//! Like the search dialog, it draws in logical pixel coordinates and registers hit
//! regions last so they cover the panels below.

use crate::icons::Icon;
use crate::primitives::{approx_text_width, hline, search_icon, text, vline};
use pl_core::settings::{group_rows, visible_rows, SettingControl, SettingRow};
use pl_core::{ids, scrollbar_geometry, AppState, SettingId, SettingsCategory};
use rr_core::{Color, RectI};
use rr_frame::Frame;
use rr_text::measure::TextMeasurer;
use rr_widget::{
    draw_button, draw_dialog_shell, draw_scrollbar, ellipsize_text, hit_text_input_or_measure,
    outlined_text_input, ButtonStyle, DialogStyle, OutlinedInputStyle, ScrollbarStyle,
    TextInputMode, TextInputStyle,
};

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

const LLM_INPUT_WIDTH: i32 = 156;
const LLM_INPUT_HEIGHT: i32 = 28;
#[cfg(test)]
const LLM_INPUT_PADDING: i32 = 8;

/// Visual style of the settings search box.
fn settings_search_style() -> TextInputStyle {
    TextInputStyle {
        font_size: pl_theme::FONT_HINT,
        line_height: 19,
        padding: 9,
        radius: 0,
        mode: TextInputMode::SingleLine,
        secret: false,
        placeholder: Some(pl_i18n::tr("Search settings")),
        fill: None,
        border: None,
        text_color: pl_theme::TEXT,
        selection_color: pl_theme::SELECTION_DIM,
        selection_text_color: pl_theme::TEXT,
        caret_color: pl_theme::CURSOR,
        placeholder_color: pl_theme::TEXT_MUTED,
        baseline_offset: Some(18),
        left_inset: 25,
        right_inset: 6,
    }
}

/// Visual style of an AI settings text field.
fn llm_input_style(secret: bool) -> TextInputStyle {
    TextInputStyle {
        font_size: pl_theme::FONT_HINT,
        line_height: 20,
        padding: 2,
        radius: 0,
        mode: TextInputMode::SingleLine,
        secret,
        placeholder: None,
        fill: None,
        border: None,
        text_color: pl_theme::TEXT,
        selection_color: pl_theme::SELECTION_DIM,
        selection_text_color: pl_theme::TEXT,
        caret_color: pl_theme::CURSOR,
        placeholder_color: pl_theme::TEXT_MUTED,
        baseline_offset: None,
        left_inset: 6,
        right_inset: 6,
    }
}

/// Rectangle of an AI settings text input in design coordinates.
pub fn llm_input_rect(state: &AppState, field: SettingId) -> Option<RectI> {
    let dialog = dialog_rect(state);
    let content = content_rect(dialog);
    let rows = visible_rows(state);
    let mut y = content.y + 10 - state.settings.scroll_y;
    for (_, group) in group_rows(&rows) {
        y += SECTION_TITLE_HEIGHT;
        for row in &group {
            let rect = RectI::new(
                content.x + 20,
                y,
                (content.width - 44).max(40),
                row_height(*row),
            );
            if row.id == field {
                return Some(RectI::new(
                    rect.right() - 176,
                    rect.y + 24,
                    LLM_INPUT_WIDTH,
                    LLM_INPUT_HEIGHT,
                ));
            }
            y += rect.height;
        }
        y += SECTION_GAP;
    }
    None
}

/// Byte offset in the committed text for a pointer position inside an AI settings input.
pub fn llm_input_offset_at(
    state: &AppState,
    field: SettingId,
    point: (i32, i32),
    measurer: &mut dyn TextMeasurer,
) -> usize {
    let Some(input) = llm_input_rect(state, field) else {
        return 0;
    };
    let Some(row) = visible_rows(state).into_iter().find(|row| row.id == field) else {
        return 0;
    };
    let secret = matches!(row.control, SettingControl::Text { secret: true });
    let Some(text_field) = state.settings.text_field(field) else {
        return 0;
    };
    hit_text_input_or_measure(text_field, &llm_input_style(secret), input, point, measurer)
}

/// Byte offset in the settings search box for a click in design coordinates.
pub fn search_cursor_at(
    state: &AppState,
    point: (i32, i32),
    measurer: &mut dyn TextMeasurer,
) -> usize {
    let input = search_input_rect(dialog_rect(state));
    hit_text_input_or_measure(
        &state.settings.input,
        &settings_search_style(),
        input,
        point,
        measurer,
    )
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
pub fn draw_settings_dialog(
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
            shadow: Color::rgba(0, 0, 0, 110),
            shadow_offset: (3, 5),
            radius: 10,
            fill: pl_theme::ELEVATED,
            border: pl_theme::BORDER,
            shell_hit: None,
        },
    );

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
    draw_search_input(frame, state, dialog, input_focused, measurer);
    draw_categories(frame, state, dialog);
    frame.pop_clip();
    draw_header(frame, state, dialog);
    draw_content(frame, state, dialog, measurer);
}

fn draw_search_input(
    frame: &mut Frame,
    state: &AppState,
    dialog: RectI,
    focused: bool,
    measurer: &mut dyn TextMeasurer,
) {
    let input = search_input_rect(dialog);
    outlined_text_input(
        frame,
        &state.settings.input,
        ids::SETTINGS_SEARCH_INPUT,
        input,
        &settings_search_style(),
        focused,
        measurer,
        Some(&OutlinedInputStyle {
            radius: 6,
            fill: pl_theme::INPUT,
            border: Some(pl_theme::BORDER),
            leading_offset: (10, 13),
            leading_color: pl_theme::ICON,
        }),
        Some(&|frame, x, y, color| search_icon(frame, x, y, color)),
    );
}

fn draw_categories(frame: &mut Frame, state: &AppState, dialog: RectI) {
    let searching = !state.settings.query().trim().is_empty();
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
    let label = if state.settings.query().trim().is_empty() {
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
    let close_style = ButtonStyle {
        radius: 5,
        fill: pl_theme::INPUT,
        hover_fill: pl_theme::HOVER,
        pressed_fill: pl_theme::HOVER,
        text_color: pl_theme::TEXT_SECONDARY,
        hover_text_color: pl_theme::TEXT_SECONDARY,
        pressed_text_color: pl_theme::TEXT_SECONDARY,
        font_size: pl_theme::FONT_SUBTITLE,
    };
    draw_button(
        frame,
        Some(ids::SETTINGS_CLOSE),
        close,
        state.is_hovered(ids::SETTINGS_CLOSE),
        false,
        &close_style,
        |frame, rect, color| {
            text(
                frame,
                rect.x + 9,
                rect.y + 20,
                "×",
                pl_theme::FONT_SUBTITLE,
                color,
            )
        },
    );
    hline(
        frame,
        content.x,
        dialog.y + HEADER_HEIGHT,
        content.width,
        pl_theme::BORDER,
    );
}

fn draw_content(
    frame: &mut Frame,
    state: &AppState,
    dialog: RectI,
    measurer: &mut dyn TextMeasurer,
) {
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
            draw_row(frame, state, row, row_rect, row_index, measurer);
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
        draw_scrollbar(
            frame,
            content.right() - 8,
            geometry,
            &ScrollbarStyle {
                track: pl_theme::SCROLL_TRACK,
                thumb: pl_theme::SCROLL_THUMB,
                thin: false,
            },
        );
        frame.hit_rect(
            ids::SETTINGS_SCROLL,
            RectI::new(content.right() - 14, content.y, 12, content.height),
        );
    }
}

fn draw_row(
    frame: &mut Frame,
    state: &AppState,
    row: &SettingRow,
    rect: RectI,
    index: usize,
    measurer: &mut dyn TextMeasurer,
) {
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
            let step_style = ButtonStyle {
                radius: 5,
                fill: pl_theme::ELEVATED,
                hover_fill: pl_theme::HOVER,
                pressed_fill: pl_theme::HOVER,
                text_color: pl_theme::TEXT_SECONDARY,
                hover_text_color: pl_theme::TEXT_SECONDARY,
                pressed_text_color: pl_theme::TEXT_SECONDARY,
                font_size: pl_theme::FONT_HINT,
            };
            draw_button(
                frame,
                None,
                minus,
                state.is_hovered(ids::settings_step_minus(index)),
                false,
                &step_style,
                |frame, rect, color| {
                    text(
                        frame,
                        rect.x + 8,
                        rect.y + 18,
                        "−",
                        pl_theme::FONT_HINT,
                        color,
                    )
                },
            );
            draw_button(
                frame,
                None,
                plus,
                state.is_hovered(ids::settings_step_plus(index)),
                false,
                &step_style,
                |frame, rect, color| {
                    text(
                        frame,
                        rect.x + 7,
                        rect.y + 18,
                        "+",
                        pl_theme::FONT_HINT,
                        color,
                    )
                },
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
            let input = RectI::new(
                rect.right() - 176,
                rect.y + 24,
                LLM_INPUT_WIDTH,
                LLM_INPUT_HEIGHT,
            );
            let focused_input = state.settings.focused_input == Some(row.id);
            if let Some(field) = state.settings.text_field(row.id) {
                outlined_text_input(
                    frame,
                    field,
                    id,
                    input,
                    &llm_input_style(secret),
                    focused_input,
                    measurer,
                    Some(&OutlinedInputStyle {
                        radius: 6,
                        fill: if focused_input {
                            pl_theme::ELEVATED
                        } else {
                            pl_theme::INPUT
                        },
                        border: Some(pl_theme::BORDER),
                        leading_offset: (0, 0),
                        leading_color: pl_theme::ICON,
                    }),
                    None,
                );
            }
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
    ellipsize_text(value, max_width, font)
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
        assert_eq!(state.settings.query(), "font");
        assert!(content_height(&state) < all_height);
    }

    #[test]
    fn draw_settings_populates_shared_layout_cache() {
        let mut state = AppState::new(1112, 700);
        state.settings.open = true;
        state.settings.select_category(SettingsCategory::Ai);
        state.settings.values.llm.model = "deepseek-chat".to_owned();
        state.settings.sync_llm_fields();
        let mut frame = Frame::new();
        let mut measurer = rr_text::ApproxMeasurer;
        draw_settings_dialog(&mut frame, &state, true, &mut measurer);
        assert!(!state
            .settings
            .input
            .layout
            .with(|layout| layout.lines.is_empty()));
        assert!(!state
            .settings
            .text_field(SettingId::LlmModel)
            .unwrap()
            .layout
            .with(|layout| layout.lines.is_empty()));
    }

    #[test]
    fn llm_input_click_maps_to_text_boundaries() {
        let mut state = AppState::new(1112, 700);
        state.settings.select_category(SettingsCategory::Ai);
        state.settings.values.llm.model = "deepseek-chat".to_owned();
        state.settings.sync_llm_fields();
        let mut measurer = rr_text::ApproxMeasurer;
        let input = llm_input_rect(&state, SettingId::LlmModel).expect("model input rect");
        let start = llm_input_offset_at(
            &state,
            SettingId::LlmModel,
            (input.x + LLM_INPUT_PADDING, input.y + 14),
            &mut measurer,
        );
        let end = llm_input_offset_at(
            &state,
            SettingId::LlmModel,
            (input.right() - 4, input.y + 14),
            &mut measurer,
        );
        assert_eq!(start, 0);
        assert_eq!(end, "deepseek-chat".len());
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
