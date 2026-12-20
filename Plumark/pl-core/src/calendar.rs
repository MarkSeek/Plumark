//! pl-core::calendar — Gregorian date calculation and view state for the Calendar virtual page.
//!
//! No external date library is used; "today" is the UTC date derived from the system clock at runtime.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::journals::JournalTask;

/// A Gregorian date, with month in 1..=12 and day in 1..=31.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarDate {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl CalendarDate {
    /// Days since 1970-01-01; negative values are before the epoch.
    pub fn days_since_epoch(self) -> i64 {
        let year = self.year as i64 - i64::from(self.month <= 2);
        let era = if year >= 0 { year } else { year - 399 } / 400;
        let year_of_era = year - era * 400;
        let shifted_month = self.month as i64 + if self.month > 2 { -3 } else { 9 };
        let day_of_year = (153 * shifted_month + 2) / 5 + self.day as i64 - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * 146097 + day_of_era - 719468
    }

    /// Reconstruct a date from a count of days since 1970-01-01.
    pub fn from_days_since_epoch(days: i64) -> Self {
        let shifted = days + 719468;
        let era = if shifted >= 0 {
            shifted
        } else {
            shifted - 146096
        } / 146097;
        let day_of_era = shifted - era * 146097;
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
        let mut year = year_of_era + era * 400;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = shifted_month + if shifted_month < 10 { 3 } else { -9 };
        if month <= 2 {
            year += 1;
        }
        Self {
            year: year as i32,
            month: month as u32,
            day: day as u32,
        }
    }

    /// Weekday number with Monday as 0 and Sunday as 6.
    pub fn weekday(self) -> usize {
        (self.days_since_epoch() + 3).rem_euclid(7) as usize
    }

    /// Shift the date by a number of days relative to the current date.
    pub fn add_days(self, delta: i32) -> Self {
        Self::from_days_since_epoch(self.days_since_epoch() + delta as i64)
    }

    /// English month name.
    pub fn month_name(self) -> &'static str {
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        MONTHS
            .get(self.month.saturating_sub(1) as usize)
            .copied()
            .unwrap_or("January")
    }
}

/// Whether the year is a leap year.
fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Number of days in the given month; falls back to 30 when the month is out of range.
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 30,
    }
}

/// An in-progress calendar task drag; all coordinates are in design pixels.
#[derive(Debug, Clone)]
pub struct CalendarTaskDrag {
    /// Index of the starting date cell in `CalendarLayout::cells`.
    pub cell: usize,
    /// Position of the task in that date cell's `tasks`.
    pub task: usize,
    pub date: CalendarDate,
    pub text: String,
    pub checked: bool,
    pub origin: (i32, i32),
    pub point: (i32, i32),
    /// Whether the pointer has moved away from the press position, used to distinguish a click from a drag.
    pub moved: bool,
    /// Index of the currently hovered target date cell; empty when dragged back to the original cell.
    pub target: Option<usize>,
}

/// State of the Calendar virtual page: visible month, selected date, and transient drag state, all kept in memory.
#[derive(Debug, Clone)]
pub struct CalendarState {
    pub today: CalendarDate,
    pub selected: CalendarDate,
    pub visible_year: i32,
    pub visible_month: u32,
    drag: Option<CalendarTaskDrag>,
}

impl CalendarState {
    /// Initialize with the system's current UTC date.
    pub fn now() -> Self {
        let days = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64 / 86_400)
            .unwrap_or(0);
        Self::at(CalendarDate::from_days_since_epoch(days))
    }

    /// Construct state with a given "today", for tests.
    pub fn at(today: CalendarDate) -> Self {
        Self {
            today,
            selected: today,
            visible_year: today.year,
            visible_month: today.month,
            drag: None,
        }
    }

    /// Month-view title, for example `December 2026`.
    pub fn title(&self) -> String {
        format!(
            "{} {}",
            CalendarDate {
                year: self.visible_year,
                month: self.visible_month,
                day: 1,
            }
            .month_name(),
            self.visible_year
        )
    }

    /// Move to the previous or next month, adjusting the year automatically when crossing it.
    pub fn shift_month(&mut self, delta: i32) {
        let total = self.visible_year * 12 + self.visible_month as i32 - 1 + delta;
        self.visible_year = total.div_euclid(12);
        self.visible_month = total.rem_euclid(12) as u32 + 1;
    }

    /// Return to today.
    pub fn go_today(&mut self) {
        self.selected = self.today;
        self.visible_year = self.today.year;
        self.visible_month = self.today.month;
    }

    /// Select a date; the visible month moves accordingly to keep the selected date visible.
    pub fn select(&mut self, date: CalendarDate) {
        self.selected = date;
        self.visible_year = date.year;
        self.visible_month = date.month;
    }

    /// Shift the selected date by a number of days.
    pub fn move_selected(&mut self, delta: i32) {
        let selected = self.selected.add_days(delta);
        self.select(selected);
    }

    /// The currently in-progress task drag.
    pub fn task_drag(&self) -> Option<&CalendarTaskDrag> {
        self.drag.as_ref()
    }

    /// Start a drag from a task row in the given date cell.
    pub fn begin_task_drag(
        &mut self,
        cell: usize,
        task: usize,
        date: CalendarDate,
        task_info: &JournalTask,
        origin: (i32, i32),
    ) {
        self.drag = Some(CalendarTaskDrag {
            cell,
            task,
            date,
            text: task_info.text.clone(),
            checked: task_info.checked,
            origin,
            point: origin,
            moved: false,
            target: None,
        });
    }

    /// Update the drag position and target cell; movement beyond the threshold counts as a drag, and dragging back to the original cell is not a valid target.
    pub fn update_task_drag(&mut self, point: (i32, i32), target: Option<usize>) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        drag.point = point;
        if drag.origin.0.abs_diff(point.0) > 4 || drag.origin.1.abs_diff(point.1) > 4 {
            drag.moved = true;
        }
        drag.target = if drag.moved {
            target.filter(|index| *index != drag.cell)
        } else {
            None
        };
    }

    /// Finish the drag and return its final state.
    pub fn finish_task_drag(&mut self) -> Option<CalendarTaskDrag> {
        self.drag.take()
    }

    /// Cancel the drag without moving anything.
    pub fn cancel_task_drag(&mut self) {
        self.drag = None;
    }

    /// Date sequence of the current visible month, starting on Monday and padded to full weeks.
    pub fn month_days(&self) -> Vec<CalendarDate> {
        let first = CalendarDate {
            year: self.visible_year,
            month: self.visible_month,
            day: 1,
        };
        let offset = first.weekday() as i32;
        let total = days_in_month(self.visible_year, self.visible_month) as i32;
        let cells = (offset + total + 6) / 7 * 7;
        (0..cells)
            .map(|index| first.add_days(index - offset))
            .collect()
    }

    /// The calendar always shows the month view; return the date sequence of the currently visible month.
    pub fn visible_days(&self) -> Vec<CalendarDate> {
        self.month_days()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_round_trips_through_epoch_days() {
        for date in [
            CalendarDate {
                year: 1970,
                month: 1,
                day: 1,
            },
            CalendarDate {
                year: 2026,
                month: 12,
                day: 6,
            },
            CalendarDate {
                year: 2000,
                month: 2,
                day: 29,
            },
            CalendarDate {
                year: 1969,
                month: 12,
                day: 31,
            },
        ] {
            assert_eq!(
                CalendarDate::from_days_since_epoch(date.days_since_epoch()),
                date
            );
        }
    }

    #[test]
    fn december_2026_grid_starts_on_monday_and_has_five_weeks() {
        let state = CalendarState::at(CalendarDate {
            year: 2026,
            month: 12,
            day: 6,
        });
        assert_eq!(state.title(), "December 2026");
        let days = state.month_days();
        assert_eq!(days.len(), 35);
        assert_eq!(
            days[0],
            CalendarDate {
                year: 2026,
                month: 11,
                day: 30
            }
        );
        assert_eq!(
            days[1],
            CalendarDate {
                year: 2026,
                month: 12,
                day: 1
            }
        );
        assert_eq!(days[1].weekday(), 1);
        assert_eq!(days[6].weekday(), 6);
        assert_eq!(
            *days.last().unwrap(),
            CalendarDate {
                year: 2027,
                month: 1,
                day: 3
            }
        );
    }

    #[test]
    fn navigation_changes_month_and_selection() {
        let mut state = CalendarState::at(CalendarDate {
            year: 2026,
            month: 12,
            day: 6,
        });
        state.shift_month(1);
        assert_eq!((state.visible_year, state.visible_month), (2027, 1));
        state.shift_month(-2);
        assert_eq!((state.visible_year, state.visible_month), (2026, 11));
        state.go_today();
        assert_eq!((state.visible_year, state.visible_month), (2026, 12));
        state.move_selected(1);
        assert_eq!(state.selected.day, 7);
        assert_eq!(state.visible_days().len(), 35);
        assert_eq!(state.visible_days(), state.month_days());
    }

    #[test]
    fn task_drag_distinguishes_click_from_drop_target() {
        let mut state = CalendarState::at(CalendarDate {
            year: 2026,
            month: 12,
            day: 6,
        });
        let date = state.selected;
        let task = JournalTask {
            text: "move me".to_owned(),
            checked: false,
        };
        state.begin_task_drag(3, 1, date, &task, (10, 20));
        state.update_task_drag((12, 22), Some(9));
        assert_eq!(state.task_drag().unwrap().moved, false);
        assert_eq!(state.task_drag().unwrap().target, None);

        state.update_task_drag((40, 20), Some(3));
        assert!(state.task_drag().unwrap().moved);
        assert_eq!(state.task_drag().unwrap().target, None);

        state.update_task_drag((40, 20), Some(9));
        let drag = state.finish_task_drag().expect("drag should exist");
        assert_eq!((drag.cell, drag.task, drag.target), (3, 1, Some(9)));
        assert_eq!(
            (drag.date, drag.text, drag.checked),
            (date, "move me".to_owned(), false)
        );
        assert!(state.task_drag().is_none());
    }
}
