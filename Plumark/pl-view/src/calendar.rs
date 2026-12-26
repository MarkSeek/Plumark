//! pl-view::calendar — Month-view layout and rendering for the Calendar virtual page.
//!
//! Layout is computed in logical pixels of the center content area; date cells and toolbar buttons each register their own hit regions.

use pl_core::journals::{self, JournalTask};
use pl_core::{ids, AppState, CalendarDate};
use pl_ui::icons::{self, Icon};
use pl_ui::primitives::{approx_text_width, outlined_panel, text};
use rr_core::RectI;
use rr_frame::Frame;
use rr_text::TextMeasurer;
use rr_widget::{draw_button, ellipsize_text, paint_hover_background, ButtonStyle};

const PAD_X: i32 = 30;
const TITLE_BASELINE: i32 = 54;
const NAV_BASELINE_OFFSET: i32 = 19;
const HEADER_TOP: i32 = TITLE_BASELINE - NAV_BASELINE_OFFSET;
const CONTROLS_TOP: i32 = TITLE_BASELINE - 22;
const CONTROLS_HEIGHT: i32 = 34;
const WEEKDAY_BASELINE: i32 = 108;
const GRID_TOP: i32 = 120;
const GRID_BOTTOM_PAD: i32 = 22;
const CELL_GAP: i32 = 6;
const CELL_RADIUS: i32 = 10;
const MIN_CELL_HEIGHT: i32 = 40;
const TODAY_WIDTH: i32 = 86;
const NAV_SIZE: i32 = 26;
const NAV_TITLE_GAP: i32 = 18;
const TITLE_FONT: f32 = 20.0;
const DAY_FONT: f32 = 15.0;
const DAY_TEXT_X: i32 = 12;
const DAY_BASELINE_OFFSET: i32 = 26;
const TODAY_BADGE_SIZE: i32 = 28;
const TODAY_BADGE_X: i32 = 4;
/// Starting offset and row height of a task row relative to the top of a date cell.
const TASK_TOP_OFFSET: i32 = 32;
const TASK_ROW_HEIGHT: i32 = 15;
const TASK_CHECK_SIZE: i32 = 10;
const TASK_TEXT_GAP: i32 = 5;
const TASK_FONT: f32 = 11.0;
/// Maximum number of task rows drawn in a single cell; excess rows are shown as `+N`.
const MAX_VISIBLE_TASKS: usize = 3;
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// A date cell: its date, rectangle, highlight state, and tasks from that day's journal.
#[derive(Debug, Clone)]
pub struct CalendarCell {
    pub date: CalendarDate,
    pub rect: RectI,
    pub in_month: bool,
    pub is_today: bool,
    pub is_selected: bool,
    pub tasks: Vec<JournalTask>,
}

/// Whole-page layout; all coordinates are logical pixels of the center content area.
#[derive(Debug, Clone)]
pub struct CalendarLayout {
    pub title: String,
    pub prev_rect: RectI,
    pub next_rect: RectI,
    pub today_rect: RectI,
    pub weekday_baseline: i32,
    pub cells: Vec<CalendarCell>,
}

fn centered_text(
    frame: &mut Frame,
    rect: RectI,
    baseline: i32,
    value: &str,
    font_size: f32,
    color: rr_core::Color,
) {
    let width = approx_text_width(value, font_size).round() as i32;
    text(
        frame,
        rect.x + (rect.width - width).max(0) / 2,
        baseline,
        value,
        font_size,
        color,
    );
}

/// Compute the positions of widgets and date cells on the current calendar page; the title uses actual glyph widths to avoid overlapping the buttons.
pub fn layout(state: &AppState, rect: RectI, measurer: &mut dyn TextMeasurer) -> CalendarLayout {
    let calendar = state.calendar();
    let title = calendar.title();
    let title_width = measurer
        .measure(&title, TITLE_FONT, None)
        .max(approx_text_width(&title, TITLE_FONT))
        .ceil() as i32;
    let prev_rect = RectI::new(rect.x + PAD_X, rect.y + HEADER_TOP, NAV_SIZE, NAV_SIZE);
    let title_x = prev_rect.right() + NAV_TITLE_GAP;
    let next_rect = RectI::new(
        title_x + title_width + NAV_TITLE_GAP,
        prev_rect.y,
        NAV_SIZE,
        NAV_SIZE,
    );

    let today_rect = RectI::new(
        rect.right() - PAD_X - TODAY_WIDTH,
        rect.y + CONTROLS_TOP,
        TODAY_WIDTH,
        CONTROLS_HEIGHT,
    );
    let grid_x = rect.x + PAD_X;
    let grid_width = (rect.width - PAD_X * 2).max(7);
    let dates = calendar.visible_days();
    let rows = dates.len().div_ceil(7) as i32;
    let cell_width = (grid_width - CELL_GAP * 6).max(7) / 7;
    let grid_top = rect.y + GRID_TOP;
    let grid_height = (rect.bottom() - GRID_BOTTOM_PAD - grid_top).max(rows * MIN_CELL_HEIGHT);
    let cell_height = (grid_height - CELL_GAP * (rows - 1)).max(1) / rows.max(1);

    let cells = dates
        .into_iter()
        .enumerate()
        .map(|(index, date)| {
            let column = index % 7;
            let row = index / 7;
            let tasks = if state.vault_root.as_os_str().is_empty() {
                Vec::new()
            } else {
                journals::tasks_for(&state.vault_root, date.into())
            };
            CalendarCell {
                date,
                rect: RectI::new(
                    grid_x + column as i32 * (cell_width + CELL_GAP),
                    grid_top + row as i32 * (cell_height + CELL_GAP),
                    cell_width,
                    cell_height,
                ),
                in_month: date.year == calendar.visible_year
                    && date.month == calendar.visible_month,
                is_today: date == calendar.today,
                is_selected: date == calendar.selected,
                tasks,
            }
        })
        .collect();

    CalendarLayout {
        title,
        prev_rect,
        next_rect,
        today_rect,
        weekday_baseline: rect.y + WEEKDAY_BASELINE,
        cells,
    }
}

/// The date corresponding to a date-cell index, used by the event layer to translate clicks into selected dates.
pub fn cell_date(layout: &CalendarLayout, index: usize) -> Option<CalendarDate> {
    layout.cells.get(index).map(|cell| cell.date)
}

fn draw_nav_button(frame: &mut Frame, rect: RectI, label: &str, hovered: bool) {
    paint_hover_background(frame, rect, hovered, 8, pl_theme::CALENDAR_HOVER);
    centered_text(
        frame,
        rect,
        rect.y + NAV_BASELINE_OFFSET,
        label,
        TITLE_FONT,
        pl_theme::CALENDAR_MUTED,
    );
}

/// Draw a task checkbox inside a date cell, reusing the task icon from the Related card.
fn draw_task_check(frame: &mut Frame, checked: bool, x: i32, y: i32) {
    icons::draw(
        frame,
        if checked {
            Icon::TaskChecked
        } else {
            Icon::TaskUnchecked
        },
        x,
        y,
        TASK_CHECK_SIZE,
        if checked {
            pl_theme::TASK_CHECKED
        } else {
            pl_theme::TASK_BORDER
        },
    );
}

/// Truncate task text to an estimated width so long titles do not overflow the date cell.
fn fit_task_text(value: &str, max_width: f32) -> String {
    ellipsize_text(value, max_width, TASK_FONT)
}

/// Hit rectangle of a task row inside a date cell; row indices start at 0.
pub fn task_row_rect(cell: &CalendarCell, row: usize) -> RectI {
    let row_y = cell.rect.y + TASK_TOP_OFFSET + row as i32 * TASK_ROW_HEIGHT;
    RectI::new(
        cell.rect.x + DAY_TEXT_X - 2,
        row_y - 2,
        (cell.rect.width - DAY_TEXT_X - 2).max(1),
        TASK_ROW_HEIGHT,
    )
}

/// Draw the task list inside a date cell; remaining tasks are shown as `+N`, and drag hit regions are registered for visible task rows.
fn draw_cell_tasks(frame: &mut Frame, cell: &CalendarCell, cell_index: usize, state: &AppState) {
    if cell.tasks.is_empty() {
        return;
    }
    frame.push_clip(cell.rect);
    let top = cell.rect.y + TASK_TOP_OFFSET;
    let rows = ((cell.rect.bottom() - top - 2) / TASK_ROW_HEIGHT).max(0) as usize;
    let mut shown = cell.tasks.len().min(rows).min(MAX_VISIBLE_TASKS);
    let hidden = cell.tasks.len().saturating_sub(shown);
    if hidden > 0 && rows > 1 && shown == rows {
        shown -= 1;
    }
    let show_overflow = hidden > 0 && shown < rows;
    let text_x = cell.rect.x + DAY_TEXT_X + TASK_CHECK_SIZE + TASK_TEXT_GAP;
    let text_width = (cell.rect.right() - text_x - 4).max(0) as f32;
    let text_color = if cell.in_month {
        pl_theme::TEXT_SECONDARY
    } else {
        pl_theme::CALENDAR_MUTED
    };
    for (row, task) in cell.tasks.iter().take(shown).enumerate() {
        let row_y = top + row as i32 * TASK_ROW_HEIGHT;
        let row_rect = task_row_rect(cell, row);
        if state.is_hovered(ids::calendar_task(cell_index, row)) {
            frame.round_rect(row_rect, 3, pl_theme::CALENDAR_HOVER);
        }
        frame.hit_rect(ids::calendar_task(cell_index, row), row_rect);
        draw_task_check(frame, task.checked, cell.rect.x + DAY_TEXT_X, row_y);
        text(
            frame,
            text_x,
            row_y + TASK_CHECK_SIZE - 1,
            fit_task_text(&task.text, text_width),
            TASK_FONT,
            if task.checked {
                pl_theme::CALENDAR_MUTED
            } else {
                text_color
            },
        );
    }
    if show_overflow {
        let row_y = top + shown as i32 * TASK_ROW_HEIGHT;
        text(
            frame,
            cell.rect.x + DAY_TEXT_X,
            row_y + TASK_CHECK_SIZE - 1,
            format!("+{hidden}"),
            TASK_FONT,
            pl_theme::CALENDAR_MUTED,
        );
    }
    frame.pop_clip();
}

/// Draw the Calendar virtual page and register hit regions for all of its widgets.
pub fn draw(frame: &mut Frame, state: &AppState, rect: RectI, layout: &CalendarLayout) {
    text(
        frame,
        layout.prev_rect.right() + NAV_TITLE_GAP,
        rect.y + TITLE_BASELINE,
        &layout.title,
        TITLE_FONT,
        pl_theme::CALENDAR_TEXT,
    );
    draw_nav_button(
        frame,
        layout.prev_rect,
        "<",
        state.is_hovered(ids::CALENDAR_PREV_MONTH),
    );
    draw_nav_button(
        frame,
        layout.next_rect,
        ">",
        state.is_hovered(ids::CALENDAR_NEXT_MONTH),
    );
    frame.hit_rect(ids::CALENDAR_PREV_MONTH, layout.prev_rect);
    frame.hit_rect(ids::CALENDAR_NEXT_MONTH, layout.next_rect);

    let today_rect = layout.today_rect;
    let today_style = ButtonStyle {
        radius: CONTROLS_HEIGHT / 2,
        fill: pl_theme::CALENDAR_ACCENT,
        hover_fill: pl_theme::CALENDAR_ACCENT.with_alpha(220),
        pressed_fill: pl_theme::CALENDAR_ACCENT.with_alpha(220),
        text_color: pl_theme::SELECTION_TEXT,
        hover_text_color: pl_theme::SELECTION_TEXT,
        pressed_text_color: pl_theme::SELECTION_TEXT,
        font_size: pl_theme::FONT_HINT,
    };
    draw_button(
        frame,
        Some(ids::CALENDAR_TODAY),
        today_rect,
        state.is_hovered(ids::CALENDAR_TODAY),
        false,
        &today_style,
        |frame, rect, color| {
            centered_text(
                frame,
                rect,
                rect.y + 22,
                "Today",
                pl_theme::FONT_HINT,
                color,
            )
        },
    );

    let first = layout
        .cells
        .first()
        .map(|cell| cell.rect.x)
        .unwrap_or(rect.x);
    let stride = layout
        .cells
        .get(1)
        .map(|cell| cell.rect.x - first)
        .unwrap_or(0);
    for (index, weekday) in WEEKDAYS.iter().enumerate() {
        let x = if stride > 0 {
            first + index as i32 * stride
        } else {
            first + index as i32 * (layout.cells[0].rect.width + CELL_GAP)
        };
        let width = layout
            .cells
            .first()
            .map(|cell| cell.rect.width)
            .unwrap_or(0);
        centered_text(
            frame,
            RectI::new(x, layout.weekday_baseline - 14, width, 20),
            layout.weekday_baseline,
            weekday,
            pl_theme::FONT_META,
            pl_theme::CALENDAR_MUTED,
        );
    }

    for (index, cell) in layout.cells.iter().enumerate() {
        let id = ids::calendar_day(index);
        let fill = if cell.is_today {
            pl_theme::CALENDAR_TODAY_CELL
        } else if state.is_hovered(id) {
            pl_theme::CALENDAR_HOVER
        } else if cell.in_month {
            pl_theme::CALENDAR_CELL
        } else {
            pl_theme::CALENDAR_OUTSIDE_CELL
        };
        frame.round_rect(cell.rect, CELL_RADIUS, fill);
        if cell.is_selected && !cell.is_today {
            outlined_panel(
                frame,
                cell.rect,
                CELL_RADIUS,
                pl_theme::CALENDAR_SEGMENT_ACTIVE,
                pl_theme::CALENDAR_ACCENT,
            );
        }
        let day = cell.date.day.to_string();
        if cell.is_today {
            let badge = cell
                .rect
                .width
                .min(cell.rect.height)
                .clamp(18, TODAY_BADGE_SIZE);
            let badge_rect = RectI::new(
                cell.rect.x + TODAY_BADGE_X,
                cell.rect.y + DAY_BASELINE_OFFSET - 7 - badge / 2,
                badge,
                badge,
            );
            frame.round_rect(badge_rect, badge / 2, pl_theme::CALENDAR_ACCENT);
            centered_text(
                frame,
                badge_rect,
                cell.rect.y + DAY_BASELINE_OFFSET,
                &day,
                DAY_FONT,
                pl_theme::SELECTION_TEXT,
            );
        } else {
            text(
                frame,
                cell.rect.x + DAY_TEXT_X,
                cell.rect.y + DAY_BASELINE_OFFSET,
                &day,
                DAY_FONT,
                if cell.in_month {
                    pl_theme::CALENDAR_TEXT
                } else {
                    pl_theme::CALENDAR_MUTED
                },
            );
        }
        // Register the whole cell first, then the task rows; the hit table gives priority to later registrations, so task rows can be dragged individually.
        frame.hit_rect(id, cell.rect);
        draw_cell_tasks(frame, cell, index, state);
    }

    if let Some(drag) = state.calendar().task_drag().filter(|drag| drag.moved) {
        if let Some(target) = drag.target.and_then(|index| layout.cells.get(index)) {
            outlined_panel(
                frame,
                target.rect,
                CELL_RADIUS,
                pl_theme::CALENDAR_SEGMENT_ACTIVE,
                pl_theme::CALENDAR_ACCENT,
            );
        }
        let point = crate::viewport_to_design(state, state.pointer);
        let width = approx_text_width(&drag.text, TASK_FONT).round() as i32 + 16;
        let ghost = RectI::new(point.0 + 8, point.1 + 8, width.max(48), 22);
        frame.round_rect(ghost, 6, pl_theme::CALENDAR_ACCENT);
        text(
            frame,
            ghost.x + 8,
            ghost.y + 15,
            &drag.text,
            TASK_FONT,
            pl_theme::SELECTION_TEXT,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pl_core::{AppState, CalendarDate, CalendarState};

    #[test]
    fn cells_load_tasks_from_the_matching_journal_file() {
        use std::fs;
        use std::time::{SystemTime, UNIX_EPOCH};

        use pl_core::journals::JournalDate;

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "plumark_calendar_tasks_{}_{}",
            std::process::id(),
            unique
        ));
        let date = JournalDate {
            year: 2026,
            month: 12,
            day: 6,
        };
        let path = root.join(date.relative_dir()).join(date.file_name());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "- [ ] write tests\n  - [x] done item\n").unwrap();

        let mut state = AppState::default();
        state.vault_root = root;
        state.calendar = CalendarState::at(CalendarDate {
            year: 2026,
            month: 12,
            day: 6,
        });
        let mut measurer = rr_text::ApproxMeasurer;
        let layout = layout(&state, RectI::new(0, 0, 600, 647), &mut measurer);
        let target = CalendarDate {
            year: date.year,
            month: date.month,
            day: date.day,
        };
        let cell = layout
            .cells
            .iter()
            .find(|cell| cell.date == target)
            .expect("date cell should exist");
        assert_eq!(cell.tasks.len(), 2);
        assert_eq!(
            (cell.tasks[0].text.as_str(), cell.tasks[0].checked),
            ("write tests", false)
        );
        assert_eq!(
            (cell.tasks[1].text.as_str(), cell.tasks[1].checked),
            ("done item", true)
        );
        assert!(layout
            .cells
            .iter()
            .filter(|cell| cell.date != target)
            .all(|cell| cell.tasks.is_empty()));

        fs::remove_dir_all(path.parent().unwrap().parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn task_rows_register_their_own_hit_regions() {
        use pl_core::journals::JournalTask;

        let state = AppState::default();
        let rect = RectI::new(0, 0, 600, 647);
        let mut measurer = rr_text::ApproxMeasurer;
        let mut layout = layout(&state, rect, &mut measurer);
        layout.cells[0].tasks = vec![JournalTask {
            text: "drag me".to_owned(),
            checked: false,
        }];
        let mut frame = rr_frame::Frame::new();
        draw(&mut frame, &state, rect, &layout);

        let row = task_row_rect(&layout.cells[0], 0);
        assert_eq!(
            frame
                .hits
                .hit_test(row.x + row.width / 2, row.y + row.height / 2),
            Some(ids::calendar_task(0, 0))
        );
        let cell = layout.cells[0].rect;
        assert_eq!(
            frame.hits.hit_test(cell.x + cell.width / 2, cell.y + 20),
            Some(ids::calendar_day(0))
        );
    }

    #[test]
    fn draw_emits_task_text_for_a_cell() {
        use pl_core::journals::JournalTask;
        use rr_frame::DrawCommand;

        let state = AppState::default();
        let rect = RectI::new(0, 0, 600, 647);
        let mut measurer = rr_text::ApproxMeasurer;
        let mut layout = layout(&state, rect, &mut measurer);
        layout.cells[0].tasks = vec![JournalTask {
            text: "run".to_owned(),
            checked: false,
        }];
        let mut frame = rr_frame::Frame::new();
        draw(&mut frame, &state, rect, &layout);
        assert!(frame.commands.iter().any(
            |command| matches!(command, DrawCommand::Text { text, .. } if text.contains("run"))
        ));
    }

    #[test]
    fn next_month_button_clears_the_measured_title() {
        let mut state = AppState::default();
        state.calendar = CalendarState::at(CalendarDate {
            year: 2026,
            month: 9,
            day: 1,
        });
        let mut measurer = rr_text::ApproxMeasurer;
        let layout = layout(&state, RectI::new(0, 0, 600, 647), &mut measurer);

        let title_x = layout.prev_rect.right() + NAV_TITLE_GAP;
        let title_end = title_x + measurer.measure(&layout.title, TITLE_FONT, None).ceil() as i32;
        assert!(layout.next_rect.x >= title_end + 8);
    }
}
