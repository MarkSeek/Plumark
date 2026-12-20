//! pl-core::journals — Reading, editing, and writing back date-grouped journal files.
//!
//! Journal files live under `Journals/YYYY/YYYY-MM/YYYY-MM-DD.md` in the vault root.
//! This module depends only on std: date conversion uses UNIX day counts and the civil-from-days algorithm.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::{unix_seconds, CalendarDate};

const MONTH_NAMES: [&str; 12] = [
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
const WEEKDAY_NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/// Pixels scrolled per wheel notch, kept equal to the editor line height.
const SCROLL_LINE_HEIGHT: i32 = 21;
/// Default number of recent days (including today) loaded on the Journals page, i.e. two weeks.
pub const DEFAULT_LOAD_DAYS: i32 = 14;
/// Number of days added to the date window each time scrolling reaches the bottom (one week).
pub const SCROLL_EXTEND_DAYS: i32 = 7;
/// Maximum number of further downward searches when no file exists in the extended range, preventing repeated scans of an empty vault.
pub const SCROLL_EXTEND_MAX_STEPS: usize = 12;

/// The date encoded in a journal file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct JournalDate {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl JournalDate {
    /// Parse a date from `YYYY-MM-DD.md`; return `None` for an invalid date.
    pub fn from_file_name(name: &str) -> Option<Self> {
        let stem = name.strip_suffix(".md")?;
        let mut parts = stem.split('-');
        let year = parts.next()?.parse().ok()?;
        let month = parts.next()?.parse().ok()?;
        let day = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        let date = Self { year, month, day };
        date.is_valid().then_some(date)
    }

    /// Parse a date from a `Journals/YYYY/YYYY-MM/YYYY-MM-DD.md` path; return `None` when the directories and file name disagree.
    pub fn from_path(path: &Path) -> Option<Self> {
        let date = Self::from_file_name(path.file_name()?.to_str()?)?;
        let month_dir = path.parent()?.file_name()?.to_str()?;
        let year_dir = path.parent()?.parent()?.file_name()?.to_str()?;
        let journals_dir = path.parent()?.parent()?.parent()?.file_name()?.to_str()?;
        if journals_dir != "Journals"
            || year_dir != date.year.to_string()
            || month_dir != format!("{:04}-{:02}", date.year, date.month)
        {
            return None;
        }
        Some(date)
    }

    fn is_valid(self) -> bool {
        (1..=12).contains(&self.month)
            && (1..=days_in_month(self.year, self.month)).contains(&self.day)
    }

    /// Compact date label, for example `2026-12-06`, used on right-column task rows.
    pub fn short_label(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Journal file name, for example `2026-12-06.md`.
    pub fn file_name(self) -> String {
        format!("{}.md", self.short_label())
    }

    /// Aggregation page title, for example `December 6, 2026`.
    pub fn label(self) -> String {
        format!(
            "{} {}, {}",
            MONTH_NAMES[(self.month - 1) as usize],
            self.day,
            self.year
        )
    }

    /// Abbreviated English weekday name; 1970-01-01 is Thursday.
    pub fn weekday(self) -> &'static str {
        let index = (self.ordinal() + 4).rem_euclid(7) as usize;
        WEEKDAY_NAMES[index]
    }

    /// Whether this is the current date.
    pub fn is_today(self) -> bool {
        self == today()
    }

    /// Date directory relative to the vault root, for example `Journals/2026/2026-12`.
    pub fn relative_dir(self) -> PathBuf {
        Path::new("Journals")
            .join(self.year.to_string())
            .join(format!("{:04}-{:02}", self.year, self.month))
    }

    /// Full date-file path relative to the vault root, for example `Journals/2026/2026-12/2026-12-06.md`.
    pub fn relative_path(self) -> PathBuf {
        self.relative_dir().join(self.file_name())
    }

    /// UNIX day count, used for sorting and weekday calculation.
    pub fn ordinal(self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }

    /// Shift by a number of days relative to the current date, automatically handling month and year boundaries.
    pub fn add_days(self, delta: i32) -> Self {
        civil_from_days(self.ordinal() + i64::from(delta))
    }
}

/// A task in a journal, with the `- [ ]` / `- [x]` prefix removed from its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalTask {
    pub text: String,
    pub checked: bool,
}

impl From<CalendarDate> for JournalDate {
    fn from(date: CalendarDate) -> Self {
        Self {
            year: date.year,
            month: date.month,
            day: date.day,
        }
    }
}

/// Current UTC date; the project has no date library, so no new dependency is added for journal support.
pub fn today() -> JournalDate {
    let days = (unix_seconds() / 86_400) as i64;
    civil_from_days(days)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Howard Hinnant's civil-from-days algorithm: UNIX day count → year/month/day.
fn civil_from_days(days: i64) -> JournalDate {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (mp + if mp < 10 { 3 } else { -9 }) as u32;
    if month <= 2 {
        year += 1;
    }
    JournalDate {
        year: year as i32,
        month,
        day,
    }
}

/// Year/month/day → UNIX day count, the inverse of `civil_from_days`.
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = year - i32::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = month as i32 + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day as i32 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    i64::from(era) * 146_097 + i64::from(doe) - 719_468
}

/// Editable body text and persistence path for one day.
#[derive(Debug, Clone)]
pub struct JournalDay {
    pub date: JournalDate,
    pub path: PathBuf,
    /// Optional `# YYYY-MM-DD` line at the start of the file, preserved verbatim on save.
    heading_prefix: String,
    /// Body text shown on the aggregation page.
    pub body: String,
    /// UTF-8 byte caret within `body`.
    pub cursor: usize,
    pub selection: Option<(usize, usize)>,
    /// IME pre-edit text, not yet written into `body`.
    pub preedit: String,
}

impl JournalDay {
    fn load(path: PathBuf, date: JournalDate) -> io::Result<Self> {
        let raw = fs::read_to_string(&path)?;
        let (heading_prefix, body) = split_heading(&raw, date);
        Ok(Self {
            date,
            path,
            heading_prefix,
            body,
            cursor: 0,
            selection: None,
            preedit: String::new(),
        })
    }

    /// Write the body and optional title line back to the date file.
    pub fn save(&self) -> io::Result<()> {
        fs::write(&self.path, format!("{}{}", self.heading_prefix, self.body))
    }

    fn clamp_cursor(body: &str, cursor: usize) -> usize {
        let mut cursor = cursor.min(body.len());
        while cursor > 0 && !body.is_char_boundary(cursor) {
            cursor -= 1;
        }
        cursor
    }

    fn line_starts(body: &str) -> Vec<usize> {
        let mut starts = vec![0];
        for (index, byte) in body.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(index + 1);
            }
        }
        starts
    }

    fn move_byte(body: &str, cursor: usize, delta_chars: i32) -> usize {
        let cursor = Self::clamp_cursor(body, cursor);
        if delta_chars > 0 {
            body[cursor..]
                .char_indices()
                .nth(delta_chars as usize - 1)
                .map(|(offset, character)| cursor + offset + character.len_utf8())
                .unwrap_or(body.len())
        } else if delta_chars == 0 {
            cursor
        } else {
            let count = (-delta_chars) as usize;
            let starts: Vec<usize> = body[..cursor]
                .char_indices()
                .map(|(index, _)| index)
                .collect();
            if starts.len() >= count {
                starts[starts.len() - count]
            } else {
                0
            }
        }
    }

    fn move_line(body: &str, cursor: usize, delta_lines: i32) -> usize {
        let starts = Self::line_starts(body);
        let cursor = Self::clamp_cursor(body, cursor);
        let line = starts
            .iter()
            .position(|start| *start > cursor)
            .map(|index| index.saturating_sub(1))
            .unwrap_or(starts.len() - 1);
        let column = body[starts[line]..cursor].chars().count() as i32;
        let target = (line as i32 + delta_lines).clamp(0, starts.len() as i32 - 1) as usize;
        let line_end = if target + 1 < starts.len() {
            starts[target + 1] - 1
        } else {
            body.len()
        };
        let mut offset = starts[target];
        for (_, character) in body[starts[target]..line_end].char_indices() {
            if offset - starts[target] >= column as usize {
                break;
            }
            offset += character.len_utf8();
        }
        Self::clamp_cursor(body, offset)
    }

    fn line_bounds(body: &str, cursor: usize) -> (usize, usize) {
        let starts = Self::line_starts(body);
        let cursor = Self::clamp_cursor(body, cursor);
        let line = starts
            .iter()
            .position(|start| *start > cursor)
            .map(|index| index.saturating_sub(1))
            .unwrap_or(starts.len() - 1);
        let start = starts[line];
        let end = if line + 1 < starts.len() {
            starts[line + 1] - 1
        } else {
            body.len()
        };
        (start, end)
    }

    fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection.take() else {
            return false;
        };
        let (start, end) = (start.min(end), start.max(end));
        let start = Self::clamp_cursor(&self.body, start);
        let end = Self::clamp_cursor(&self.body, end);
        self.body.replace_range(start..end, "");
        self.cursor = start;
        true
    }

    fn insertion_point(&mut self) -> usize {
        self.delete_selection();
        self.cursor = Self::clamp_cursor(&self.body, self.cursor);
        self.cursor
    }
}

/// Split the leading `# YYYY-MM-DD` line off from the body.
fn split_heading(raw: &str, date: JournalDate) -> (String, String) {
    let expected = format!("# {}", date.file_name().trim_end_matches(".md"));
    if let Some(newline) = raw.find('\n') {
        let first = raw[..newline].trim_end_matches('\r');
        if first == expected {
            return (raw[..newline + 1].to_owned(), raw[newline + 1..].to_owned());
        }
    }
    (String::new(), raw.to_owned())
}

/// State of the journal aggregation page: one or more days in reverse chronological order.
#[derive(Debug, Clone)]
pub struct JournalState {
    pub days: Vec<JournalDay>,
    pub active: usize,
    pub scroll_y: i32,
    pub revision: u64,
    /// Earliest date in the loaded window; scrolling to the bottom extends further down from it.
    pub loaded_from: JournalDate,
    /// Whether keyboard caret movement extends the selection, set by pl-app from the Shift state.
    extend_selection: bool,
}

/// Load result; when `created_today` is true the file tree must be refreshed.
#[derive(Debug, Clone, Copy)]
pub struct LoadOutcome {
    pub created_today: bool,
}

impl JournalState {
    /// Scan existing journal files; by default only the last two weeks (including today) are loaded.
    /// A missing file for today is created; missing files for past days are not.
    pub fn load(root: &Path) -> io::Result<(Self, LoadOutcome)> {
        let today = today();
        let today_path = root.join(today.relative_path());
        if let Some(parent) = today_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let created_today = !today_path.exists();
        if created_today {
            fs::write(&today_path, "")?;
        }

        let journals_root = root.join("Journals");
        let mut paths = Vec::new();
        collect_markdown_files(&journals_root, &mut paths);
        let earliest = today.add_days(1 - DEFAULT_LOAD_DAYS);
        let mut days = Vec::new();
        for path in paths {
            let Some(date) = JournalDate::from_path(&path) else {
                continue;
            };
            if date < earliest || date > today {
                continue;
            }
            if let Ok(day) = JournalDay::load(path, date) {
                days.push(day);
            }
        }
        days.sort_by(|a, b| b.date.ordinal().cmp(&a.date.ordinal()));
        let active = days.iter().position(|day| day.date == today).unwrap_or(0);
        Ok((
            Self {
                days,
                active,
                scroll_y: 0,
                revision: 1,
                loaded_from: earliest,
                extend_selection: false,
            },
            LoadOutcome { created_today },
        ))
    }

    pub fn active_day(&self) -> Option<&JournalDay> {
        self.days.get(self.active)
    }

    pub fn active_day_mut(&mut self) -> Option<&mut JournalDay> {
        self.days.get_mut(self.active)
    }

    /// After files are changed externally (for example a task dragged away on the Calendar page), synchronize the bodies of loaded dates.
    pub fn reload_body(&mut self, date: JournalDate, body: String) {
        if let Some(day) = self.days.iter_mut().find(|day| day.date == date) {
            day.body = body;
            day.cursor = JournalDay::clamp_cursor(&day.body, day.cursor);
            day.selection = None;
            day.preedit.clear();
        }
    }

    /// Load a date outside the default window on demand and return its index in the reverse-ordered list.
    /// The insertion point may precede the active day, so the active index is corrected and the layout version refreshed accordingly.
    pub fn ensure_date(&mut self, root: &Path, date: JournalDate) -> Option<usize> {
        if let Some(index) = self.days.iter().position(|day| day.date == date) {
            return Some(index);
        }
        let path = root.join(date.relative_path());
        let day = JournalDay::load(path, date).ok()?;
        let index = self
            .days
            .iter()
            .position(|loaded| loaded.date < date)
            .unwrap_or(self.days.len());
        self.days.insert(index, day);
        if index <= self.active {
            self.active += 1;
        }
        self.revision += 1;
        Some(index)
    }

    /// Extend `days` days further down from `loaded_from`, loading date files in that range.
    /// If no file exists in the range, keep searching downward until one is found or `max_steps` extensions are reached.
    /// Return whether a new file was loaded this time; either way `loaded_from` advances to avoid rescanning.
    pub fn extend_window(&mut self, root: &Path, days: i32, max_steps: usize) -> bool {
        let days = days.clamp(1, 365);
        let mut cursor = self.loaded_from;
        let mut found = false;
        for _ in 0..max_steps {
            let mut next = cursor;
            for _ in 0..days {
                next = next.add_days(-1);
                if root.join(next.relative_path()).is_file()
                    && self.ensure_date(root, next).is_some()
                {
                    found = true;
                }
            }
            cursor = next;
            if found {
                break;
            }
        }
        self.loaded_from = cursor;
        found
    }

    /// Switch the active date and save the previous day.
    pub fn set_active(&mut self, index: usize) {
        if index >= self.days.len() || index == self.active {
            return;
        }
        let _ = self.save_active();
        self.active = index;
        if let Some(day) = self.days.get_mut(index) {
            day.cursor = day.body.len();
            day.selection = None;
            day.preedit.clear();
        }
    }

    pub fn set_cursor(&mut self, day_index: usize, offset: usize, extend: bool) {
        if day_index >= self.days.len() {
            return;
        }
        if day_index != self.active {
            let _ = self.save_active();
            self.active = day_index;
        }
        if let Some(day) = self.days.get_mut(day_index) {
            let offset = JournalDay::clamp_cursor(&day.body, offset);
            if extend {
                let anchor = day
                    .selection
                    .map(|(start, end)| if start <= offset { start } else { end });
                day.selection = Some((anchor.unwrap_or(offset), offset));
            } else {
                day.selection = None;
            }
            day.cursor = offset;
        }
    }

    /// Number of characters to move the caret; a negative `delta` means leftward.
    pub fn move_cursor(&mut self, delta: i32) {
        let extend = self.extend_selection;
        let Some(day) = self.active_day_mut() else {
            return;
        };
        let next = JournalDay::move_byte(&day.body, day.cursor, delta);
        if extend {
            let anchor = day
                .selection
                .map(|(start, end)| if start <= day.cursor { start } else { end });
            day.selection = Some((anchor.unwrap_or(day.cursor), next));
        } else {
            day.selection = None;
        }
        day.cursor = next;
    }

    pub fn move_vertical(&mut self, delta_lines: i32) {
        let Some(day) = self.active_day_mut() else {
            return;
        };
        let next = JournalDay::move_line(&day.body, day.cursor, delta_lines);
        day.cursor = next;
        day.selection = None;
    }

    pub fn move_home(&mut self) {
        let Some(day) = self.active_day_mut() else {
            return;
        };
        day.cursor = JournalDay::line_bounds(&day.body, day.cursor).0;
        day.selection = None;
    }

    pub fn move_end(&mut self) {
        let Some(day) = self.active_day_mut() else {
            return;
        };
        day.cursor = JournalDay::line_bounds(&day.body, day.cursor).1;
        day.selection = None;
    }

    pub fn select_all(&mut self) {
        if let Some(day) = self.active_day_mut() {
            day.selection = Some((0, day.body.len()));
            day.cursor = day.body.len();
        }
    }

    pub fn selection_text(&self) -> Option<String> {
        let day = self.active_day()?;
        let (start, end) = day.selection?;
        let (start, end) = (start.min(end), start.max(end));
        Some(day.body.get(start..end)?.to_owned())
    }

    pub fn insert_text(&mut self, text: &str) {
        let Some(day) = self.active_day_mut() else {
            return;
        };
        let cursor = day.insertion_point();
        day.body.insert_str(cursor, text);
        day.cursor = cursor + text.len();
        day.preedit.clear();
        self.revision += 1;
        let _ = self.save_active();
    }

    pub fn backspace(&mut self) {
        let Some(day) = self.active_day_mut() else {
            return;
        };
        if !day.delete_selection() {
            let cursor = JournalDay::clamp_cursor(&day.body, day.cursor);
            if cursor > 0 {
                let start = JournalDay::move_byte(&day.body, cursor, -1);
                day.body.replace_range(start..cursor, "");
                day.cursor = start;
            }
        }
        self.revision += 1;
        let _ = self.save_active();
    }

    pub fn delete_forward(&mut self) {
        let Some(day) = self.active_day_mut() else {
            return;
        };
        if !day.delete_selection() {
            let cursor = JournalDay::clamp_cursor(&day.body, day.cursor);
            let end = JournalDay::move_byte(&day.body, cursor, 1);
            day.body.replace_range(cursor..end, "");
        }
        self.revision += 1;
        let _ = self.save_active();
    }

    pub fn set_preedit(&mut self, text: String) {
        if let Some(day) = self.active_day_mut() {
            day.preedit = text;
        }
    }

    pub fn clear_preedit(&mut self) {
        if let Some(day) = self.active_day_mut() {
            day.preedit.clear();
        }
    }

    pub fn commit_preedit(&mut self, text: &str) {
        if text.is_empty() {
            self.clear_preedit();
            return;
        }
        self.insert_text(text);
    }

    pub fn save_active(&self) -> io::Result<()> {
        match self.active_day() {
            Some(day) => day.save(),
            None => Ok(()),
        }
    }

    /// Scroll by lines; positive `delta_lines` scrolls down, matching the wheel direction of a normal editor.
    pub fn scroll(&mut self, delta_lines: f32, max_scroll: i32) {
        let pixels = (delta_lines * SCROLL_LINE_HEIGHT as f32).round() as i32;
        self.scroll_y = (self.scroll_y + pixels).clamp(0, max_scroll.max(0));
    }

    /// Whether the selection expands with the caret, written by pl-app before keyboard events.
    pub fn set_extend_selection(&mut self, extend: bool) {
        self.extend_selection = extend;
    }
}

/// Parse a task line of the form `- [ ] Task` / `- [x] Task`, also accepting `*` / `+` bullets and leading indentation.
pub fn parse_task_line(line: &str) -> Option<(String, bool)> {
    let line = line.trim();
    let rest = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("+ "))?;
    let (checked, text) = if let Some(text) = rest
        .strip_prefix("[x] ")
        .or_else(|| rest.strip_prefix("[X] "))
    {
        (true, text)
    } else if let Some(text) = rest.strip_prefix("[ ] ") {
        (false, text)
    } else {
        return None;
    };
    let text = text.trim();
    (!text.is_empty()).then(|| (text.to_owned(), checked))
}

/// Read the body of a journal for the given date, dropping the optional `# YYYY-MM-DD` title line.
pub fn body_for(root: &Path, date: JournalDate) -> Option<String> {
    let path = root.join(date.relative_path());
    let raw = fs::read_to_string(path).ok()?;
    Some(split_heading(&raw, date).1)
}

/// Read the task list from a journal for the given date; return an empty list if the file does not exist.
/// Pseudo-task lines inside code fences are ignored, consistent with the Related card's extraction rules.
pub fn tasks_for(root: &Path, date: JournalDate) -> Vec<JournalTask> {
    let Some(body) = body_for(root, date) else {
        return Vec::new();
    };
    let mut in_fence = false;
    let mut tasks = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some((text, checked)) = parse_task_line(line) {
            tasks.push(JournalTask { text, checked });
        }
    }
    tasks
}

/// Result of moving a task across dates: the latest bodies of both date files (without title lines).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedTask {
    pub source_body: String,
    pub target_body: String,
}

/// Move the `task_index`-th task from the source date's journal to the target date's journal.
///
/// Indexing matches [`tasks_for`]: code fences are skipped and tasks are counted in file order.
/// What is moved is the raw task line (preserving indentation and bullet); if the target file does not exist, create its directory and file,
/// writing a title line consistent with the journal convention. If the target exists, keep its title line and existing body.
/// For the same date or an out-of-range index, leave files unchanged and return `None`.
pub fn move_task(
    root: &Path,
    source: JournalDate,
    target: JournalDate,
    task_index: usize,
) -> io::Result<Option<MovedTask>> {
    if source == target {
        return Ok(None);
    }
    let source_path = root.join(source.relative_path());
    let raw = fs::read_to_string(&source_path)?;
    let (source_heading, source_body) = split_heading(&raw, source);
    let Some((start, end, line)) = task_line_span(&source_body, task_index) else {
        return Ok(None);
    };
    let mut source_body = source_body;
    source_body.replace_range(start..end, "");
    fs::write(&source_path, format!("{source_heading}{source_body}"))?;

    let target_path = root.join(target.relative_path());
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let (target_heading, target_body) = match fs::read_to_string(&target_path) {
        Ok(raw) => split_heading(&raw, target),
        Err(_) => (format!("# {}\n", target.short_label()), String::new()),
    };
    let mut target_body = target_body;
    if !target_body.is_empty() && !target_body.ends_with('\n') {
        target_body.push('\n');
    }
    target_body.push_str(&line);
    target_body.push('\n');
    fs::write(&target_path, format!("{target_heading}{target_body}"))?;

    Ok(Some(MovedTask {
        source_body,
        target_body,
    }))
}

/// Find the full byte range of the `task_index`-th real task line, including the trailing newline.
fn task_line_span(body: &str, task_index: usize) -> Option<(usize, usize, String)> {
    let mut in_fence = false;
    let mut seen = 0;
    let mut offset = 0;
    for segment in body.split_inclusive('\n') {
        let without_newline = segment.strip_suffix('\n').unwrap_or(segment);
        let line = without_newline
            .strip_suffix('\r')
            .unwrap_or(without_newline);
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            offset += segment.len();
            continue;
        }
        if !in_fence && parse_task_line(line).is_some() {
            if seen == task_index {
                return Some((offset, offset + segment.len(), line.to_owned()));
            }
            seen += 1;
        }
        offset += segment.len();
    }
    None
}

fn collect_markdown_files(dir: &Path, output: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect_markdown_files(&path, output);
        } else if kind.is_file()
            && path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case("md"))
        {
            output.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "plumark_journals_{}_{}",
            std::process::id(),
            unique
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn date_helpers_format_name_label_and_weekday() {
        let date = JournalDate::from_file_name("2026-12-06.md").unwrap();
        assert_eq!(date.file_name(), "2026-12-06.md");
        assert_eq!(date.label(), "December 6, 2026");
        assert_eq!(date.weekday(), "Sun");
        assert_eq!(date.relative_dir(), Path::new("Journals/2026/2026-12"));
        assert_eq!(
            date.relative_path(),
            Path::new("Journals/2026/2026-12/2026-12-06.md")
        );
        assert_eq!(date.add_days(1).file_name(), "2026-12-07.md");
        assert_eq!(date.add_days(-6).file_name(), "2026-11-30.md");
        assert!(JournalDate::from_file_name("2026-13-40.md").is_none());
        assert_eq!(
            JournalDate::from_path(Path::new("vault/Journals/2026/2026-12/2026-12-06.md")),
            Some(date)
        );
        assert_eq!(
            JournalDate::from_path(Path::new("vault/Journals/2026/12/2026-12-06.md")),
            None
        );
        assert_eq!(
            JournalDate::from_path(Path::new("vault/Journals/2026/2026-11/2026-12-06.md")),
            None
        );
    }

    #[test]
    fn civil_conversion_round_trip() {
        let date = JournalDate {
            year: 2026,
            month: 12,
            day: 6,
        };
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 6)), date);
        assert_eq!(
            civil_from_days(0),
            JournalDate {
                year: 1970,
                month: 1,
                day: 1
            }
        );
    }

    #[test]
    fn load_creates_today_and_limits_to_recent_two_weeks() {
        let root = temp_root();
        let recent = today().add_days(-3);
        let recent_path = root.join(recent.relative_dir()).join(recent.file_name());
        fs::create_dir_all(recent_path.parent().unwrap()).unwrap();
        fs::write(
            &recent_path,
            format!("# {}\nold entry\n", recent.short_label()),
        )
        .unwrap();

        let too_old = today().add_days(-DEFAULT_LOAD_DAYS - 1);
        let old_path = root.join(too_old.relative_dir()).join(too_old.file_name());
        fs::create_dir_all(old_path.parent().unwrap()).unwrap();
        fs::write(&old_path, "too old\n").unwrap();

        let future = today().add_days(1);
        let future_path = root.join(future.relative_dir()).join(future.file_name());
        fs::create_dir_all(future_path.parent().unwrap()).unwrap();
        fs::write(&future_path, "future\n").unwrap();

        let (state, outcome) = JournalState::load(&root).unwrap();
        assert!(outcome.created_today);
        assert_eq!(state.days.len(), 2);
        assert_eq!(state.days[0].date, today());
        assert_eq!(state.days[1].date, recent);
        assert_eq!(state.days[0].body, "");

        let (second, outcome) = JournalState::load(&root).unwrap();
        assert!(!outcome.created_today);
        assert_eq!(second.days.len(), 2);

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn load_ignores_files_outside_the_year_month_directory_layout() {
        let root = temp_root();
        let expected = today().add_days(-1);
        let valid = root.join(expected.relative_path());
        fs::create_dir_all(valid.parent().unwrap()).unwrap();
        fs::write(&valid, "valid\n").unwrap();

        let legacy = root
            .join("Journals")
            .join(expected.year.to_string())
            .join(format!("{:02}", expected.month))
            .join(expected.file_name());
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, "legacy\n").unwrap();

        let (state, _) = JournalState::load(&root).unwrap();
        assert_eq!(state.days.len(), 2);
        assert_eq!(state.days[0].date, today());
        assert_eq!(state.days[1].date, expected);
        assert_eq!(state.days[1].body, "valid\n");

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn ensure_date_loads_day_outside_default_window_on_demand() {
        let root = temp_root();
        let (mut state, _) = JournalState::load(&root).unwrap();
        assert_eq!(state.days.len(), 1);

        let future = today().add_days(2);
        let path = root.join(future.relative_dir()).join(future.file_name());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "on demand\n").unwrap();

        let index = state.ensure_date(&root, future).unwrap();
        assert_eq!(index, 0);
        assert_eq!(state.active, 1);
        assert_eq!(state.days[index].body, "on demand\n");
        assert_eq!(state.ensure_date(&root, future), Some(0));

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn extend_window_loads_next_week_and_keeps_going_when_missing() {
        let root = temp_root();
        let (mut state, _) = JournalState::load(&root).unwrap();
        let initial_from = state.loaded_from;
        assert_eq!(state.days.len(), 1);

        let next_week = today().add_days(-(DEFAULT_LOAD_DAYS + 6));
        let path = root.join(next_week.relative_path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "older entry\n").unwrap();

        // The first chunk scans today-14 .. today-20 and hits today-20.
        assert!(state.extend_window(&root, SCROLL_EXTEND_DAYS, SCROLL_EXTEND_MAX_STEPS));
        assert_eq!(state.loaded_from, next_week);
        assert!(state.days.iter().any(|day| day.date == next_week));
        assert_eq!(state.days.last().unwrap().date, next_week);

        // Another 11 consecutive days below have no file; a hit comes only after crossing a whole chunk.
        let much_older = today().add_days(-(DEFAULT_LOAD_DAYS + 17));
        let path = root.join(much_older.relative_path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "much older\n").unwrap();
        assert!(state.extend_window(&root, SCROLL_EXTEND_DAYS, SCROLL_EXTEND_MAX_STEPS));
        assert!(state.days.iter().any(|day| day.date == much_older));
        assert_eq!(state.loaded_from, much_older.add_days(-3));

        // An empty range advances the cursor and returns false, so the same batch of dates is never scanned twice.
        let before = state.loaded_from;
        assert!(!state.extend_window(&root, SCROLL_EXTEND_DAYS, SCROLL_EXTEND_MAX_STEPS));
        assert!(state.loaded_from < before);
        assert_eq!(initial_from, today().add_days(1 - DEFAULT_LOAD_DAYS));

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn editing_saves_to_the_active_date_file() {
        let root = temp_root();
        let (mut state, _) = JournalState::load(&root).unwrap();
        let path = state.active_day().unwrap().path.clone();
        state.insert_text("hello");
        state.insert_text(" €€");
        state.backspace();
        assert_eq!(fs::read_to_string(&path).unwrap(), "hello €");

        state.set_cursor(0, 0, false);
        state.move_cursor(1);
        state.insert_text("X");
        assert_eq!(fs::read_to_string(&path).unwrap(), "hXello €");

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn parse_task_line_supports_bullets_indent_and_checked_markers() {
        assert_eq!(
            parse_task_line("- [ ] todo"),
            Some(("todo".to_owned(), false))
        );
        assert_eq!(
            parse_task_line("  * [X] done"),
            Some(("done".to_owned(), true))
        );
        assert_eq!(
            parse_task_line("+ [x] mixed"),
            Some(("mixed".to_owned(), true))
        );
        assert_eq!(parse_task_line("- plain text"), None);
        assert_eq!(parse_task_line("- [ ]   "), None);
    }

    #[test]
    fn tasks_for_loads_the_date_file_and_skips_code_fences() {
        let root = temp_root();
        let date = JournalDate {
            year: 2026,
            month: 12,
            day: 6,
        };
        let path = root.join(date.relative_dir()).join(date.file_name());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            "# 2026-12-06\n- [ ] first\n  - [x] second\n```\n- [ ] fake\n```\nplain\n",
        )
        .unwrap();

        assert_eq!(
            tasks_for(&root, date),
            vec![
                JournalTask {
                    text: "first".to_owned(),
                    checked: false,
                },
                JournalTask {
                    text: "second".to_owned(),
                    checked: true,
                },
            ]
        );
        assert!(tasks_for(&root, JournalDate { day: 7, ..date }).is_empty());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn move_task_creates_target_file_and_removes_the_original_line() {
        let root = temp_root();
        let source = JournalDate {
            year: 2026,
            month: 12,
            day: 6,
        };
        let target = source.add_days(1);
        let source_path = root.join(source.relative_path());
        fs::create_dir_all(source_path.parent().unwrap()).unwrap();
        fs::write(
            &source_path,
            format!(
                "# {}\n- [ ] first\n  - [x] second\nplain\n",
                source.short_label()
            ),
        )
        .unwrap();

        let moved = move_task(&root, source, target, 1)
            .unwrap()
            .expect("task should be moved");
        assert_eq!(
            fs::read_to_string(&source_path).unwrap(),
            format!("# {}\n- [ ] first\nplain\n", source.short_label())
        );
        let target_path = root.join(target.relative_path());
        assert_eq!(
            fs::read_to_string(&target_path).unwrap(),
            format!("# {}\n  - [x] second\n", target.short_label())
        );
        assert_eq!(moved.source_body, "- [ ] first\nplain\n");
        assert_eq!(moved.target_body, "  - [x] second\n");
        assert_eq!(tasks_for(&root, source).len(), 1);
        assert_eq!(tasks_for(&root, target).len(), 1);

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn move_task_appends_to_an_existing_file_and_ignores_fenced_tasks() {
        let root = temp_root();
        let source = JournalDate {
            year: 2026,
            month: 12,
            day: 6,
        };
        let target = source.add_days(2);
        let source_path = root.join(source.relative_path());
        fs::create_dir_all(source_path.parent().unwrap()).unwrap();
        fs::write(
            &source_path,
            "# 2026-12-06\n```\n- [ ] fake\n```\n- [ ] real\n",
        )
        .unwrap();
        let target_path = root.join(target.relative_path());
        fs::create_dir_all(target_path.parent().unwrap()).unwrap();
        fs::write(
            &target_path,
            format!("# {}\n- [ ] keep", target.short_label()),
        )
        .unwrap();

        assert!(move_task(&root, source, target, 0).unwrap().is_some());
        assert_eq!(
            fs::read_to_string(&source_path).unwrap(),
            "# 2026-12-06\n```\n- [ ] fake\n```\n"
        );
        assert_eq!(
            fs::read_to_string(&target_path).unwrap(),
            format!("# {}\n- [ ] keep\n- [ ] real\n", target.short_label())
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn move_task_leaves_files_untouched_for_same_date_or_missing_task() {
        let root = temp_root();
        let source = JournalDate {
            year: 2026,
            month: 12,
            day: 6,
        };
        let source_path = root.join(source.relative_path());
        fs::create_dir_all(source_path.parent().unwrap()).unwrap();
        fs::write(&source_path, "- [ ] only\n").unwrap();

        assert!(move_task(&root, source, source, 0).unwrap().is_none());
        assert!(move_task(&root, source, source.add_days(1), 5)
            .unwrap()
            .is_none());
        assert_eq!(fs::read_to_string(&source_path).unwrap(), "- [ ] only\n");
        assert!(!root.join(source.add_days(1).relative_path()).exists());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reload_body_updates_a_loaded_day_after_external_edits() {
        let root = temp_root();
        let (mut state, _) = JournalState::load(&root).unwrap();
        let index = state.active;
        let date = state.active_day().unwrap().date;
        state.reload_body(date, "- [ ] after\n".to_owned());
        assert_eq!(state.days[index].body, "- [ ] after\n");
        assert_eq!(state.active_day().unwrap().date, date);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn wheel_scroll_uses_line_height_and_direction() {
        let root = temp_root();
        let (mut state, _) = JournalState::load(&root).unwrap();
        state.scroll(1.0, 100);
        assert_eq!(state.scroll_y, SCROLL_LINE_HEIGHT);
        state.scroll(-1.0, 100);
        assert_eq!(state.scroll_y, 0);
        fs::remove_dir_all(&root).unwrap();
    }
}
