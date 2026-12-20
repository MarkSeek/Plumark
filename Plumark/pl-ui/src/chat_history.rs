//! Inline history view for the Chat page: a search box at the top and a conversation list grouped by day.
//!
//! It is drawn inside the Chat panel rather than covering the whole window; the hit entry index refers to the filtered list.

use crate::icons::{self, Icon};
use crate::primitives::{approx_text_width, caret, hline, outlined_panel, scrollbar, text};
use pl_core::{ids, scrollbar_geometry, AppState, CHAT_LIST_HEADER_HEIGHT};
use rr_core::RectI;
use rr_frame::Frame;

const SEARCH_HEIGHT: i32 = 42;
const SEARCH_TEXT_X_OFFSET: i32 = 36;
const GROUP_HEADER_HEIGHT: i32 = 30;
const GROUP_SEPARATOR: i32 = 1;
const ROW_HEIGHT: i32 = 40;
const LIST_TOP_GAP: i32 = 6;
const LIST_BOTTOM_GAP: i32 = 8;
const META_FONT_SIZE: f32 = pl_theme::FONT_HINT - 4.0;

/// Search box rectangle, located below the Chat page title row.
pub fn search_rect(panel: RectI) -> RectI {
    RectI::new(
        panel.x + 6,
        panel.y + CHAT_LIST_HEADER_HEIGHT + 2,
        (panel.width - 12).max(20),
        SEARCH_HEIGHT,
    )
}

/// Scrollable area of the conversation list.
pub fn list_rect(panel: RectI) -> RectI {
    let top = search_rect(panel).bottom() + LIST_TOP_GAP;
    RectI::new(
        panel.x + 8,
        top,
        (panel.width - 16).max(1),
        (panel.bottom() - LIST_BOTTOM_GAP - top).max(0),
    )
}

/// Scrollbar track, hugging the right edge of the panel.
pub fn scroll_track_rect(panel: RectI) -> RectI {
    let list = list_rect(panel);
    RectI::new(panel.right() - 7, list.y + 4, 6, (list.height - 8).max(0))
}

#[derive(Clone, Copy)]
enum LayoutRow {
    /// The boolean indicates whether a group separator must be drawn first.
    Group(bool),
    /// Index within the filtered list.
    Entry(usize),
}

/// Groups are bucketed by UTC day, consistent with `CalendarDate::now()`.
fn day_bucket(updated_at: u64) -> i64 {
    (updated_at / 86_400) as i64
}

fn group_label(updated_at: u64) -> &'static str {
    let today = day_bucket(pl_core::chat_unix_seconds());
    match today - day_bucket(updated_at) {
        0 => "Today",
        1 => "Yesterday",
        _ => "Earlier",
    }
}

/// Row sequence after filtering and expanding groups, shared by drawing and hit testing.
fn layout_rows(state: &AppState) -> Vec<LayoutRow> {
    let visible = state.chat_history.visible_indices();
    let mut rows = Vec::new();
    let mut previous: Option<&'static str> = None;
    for (filtered, index) in visible.into_iter().enumerate() {
        let label = group_label(state.chat_history.entries[index].updated_at);
        if previous != Some(label) {
            rows.push(LayoutRow::Group(previous.is_some()));
            previous = Some(label);
        }
        rows.push(LayoutRow::Entry(filtered));
    }
    rows
}

fn row_height(row: LayoutRow) -> i32 {
    match row {
        LayoutRow::Group(separator) => GROUP_HEADER_HEIGHT + separator as i32,
        LayoutRow::Entry(_) => ROW_HEIGHT,
    }
}

/// Total height of all rows, used for scrollbar calculations.
pub fn content_height(state: &AppState) -> i32 {
    layout_rows(state).into_iter().map(row_height).sum()
}

pub fn max_scroll(state: &AppState, panel: RectI) -> i32 {
    (content_height(state) - list_rect(panel).height).max(0)
}

/// Rectangle of the `filtered`-th conversation row; returns `None` when scrolled out of the viewport.
pub fn row_rect(state: &AppState, panel: RectI, filtered: usize) -> Option<RectI> {
    let list = list_rect(panel);
    let mut y = list.y - state.chat_history.scroll_y;
    for row in layout_rows(state) {
        match row {
            LayoutRow::Group(_) => y += row_height(row),
            LayoutRow::Entry(index) if index == filtered => {
                let rect = RectI::new(list.x + 2, y, (list.width - 16).max(1), ROW_HEIGHT);
                return (rect.bottom() >= list.y && rect.y <= list.y + list.height).then_some(rect);
            }
            LayoutRow::Entry(_) => y += row_height(row),
        }
    }
    None
}

/// Locate the caret by estimated text width when the search box is clicked.
pub fn search_cursor_at(state: &AppState, panel: RectI, x: i32) -> usize {
    let query = &state.chat_history.query;
    let text_x = search_rect(panel).x + SEARCH_TEXT_X_OFFSET;
    let target = (x - text_x) as f32;
    for (index, character) in query.char_indices() {
        let width = approx_text_width(&query[..index + character.len_utf8()], pl_theme::FONT_META);
        if width > target {
            return index;
        }
    }
    query.len()
}

/// Draw the history search box and grouped list inside the Chat panel.
pub fn draw(frame: &mut Frame, state: &AppState, panel: RectI) {
    draw_search(frame, state, panel);

    let list = list_rect(panel);
    if state.chat_history.visible_indices().is_empty() {
        let message = if state.chat_history.entries.is_empty() {
            "No conversations yet. Start a chat to see it here."
        } else {
            "No conversations match your search."
        };
        text(
            frame,
            list.x + 10,
            list.y + 26,
            message,
            pl_theme::FONT_META,
            pl_theme::TEXT_MUTED,
        );
        return;
    }

    frame.push_clip(list);
    let mut y = list.y - state.chat_history.scroll_y;
    let mut previous: Option<&'static str> = None;
    for (filtered, index) in state.chat_history.visible_indices().into_iter().enumerate() {
        let entry = &state.chat_history.entries[index];
        let label = group_label(entry.updated_at);
        if previous != Some(label) {
            if previous.is_some() {
                hline(
                    frame,
                    list.x + 4,
                    y + 3,
                    (list.width - 20).max(0),
                    pl_theme::BORDER,
                );
                y += GROUP_SEPARATOR;
            }
            text(
                frame,
                list.x + 6,
                y + 19,
                label,
                META_FONT_SIZE,
                pl_theme::TEXT_MUTED,
            );
            y += GROUP_HEADER_HEIGHT;
            previous = Some(label);
        }
        let row = RectI::new(list.x + 2, y, (list.width - 16).max(1), ROW_HEIGHT);
        if row.bottom() >= list.y && row.y <= list.y + list.height {
            draw_row(frame, state, row, filtered, entry);
        }
        y += ROW_HEIGHT;
    }
    frame.pop_clip();

    let max = max_scroll(state, panel);
    if max > 0 {
        let track = scroll_track_rect(panel);
        let geometry = scrollbar_geometry(
            track.y,
            track.height,
            content_height(state),
            state.chat_history.scroll_y,
        );
        scrollbar(
            frame,
            track.x,
            geometry.track_top,
            geometry.track_height,
            geometry.thumb_y,
            geometry.thumb_height,
            pl_theme::INPUT,
            pl_theme::BORDER,
        );
        frame.hit_rect(ids::CHAT_HISTORY_SCROLL, track);
    }
}

fn draw_search(frame: &mut Frame, state: &AppState, panel: RectI) {
    let search = search_rect(panel);
    let history = &state.chat_history;
    outlined_panel(frame, search, 6, pl_theme::INPUT, pl_theme::BORDER);
    icons::draw(
        frame,
        Icon::Search,
        search.x + 11,
        search.y + (SEARCH_HEIGHT - 17) / 2,
        17,
        pl_theme::ICON,
    );
    let text_x = search.x + SEARCH_TEXT_X_OFFSET;
    let baseline = search.y + 27;
    if history.query.is_empty() && history.preedit.is_empty() {
        text(
            frame,
            text_x,
            baseline,
            "Search history conversations",
            pl_theme::FONT_META,
            pl_theme::TEXT_MUTED,
        );
    } else {
        if let Some((start, end)) = history.query_selection_range() {
            if end > start {
                let start = start.min(history.query.len());
                let end = end.min(history.query.len());
                let left =
                    text_x + approx_text_width(&history.query[..start], pl_theme::FONT_META) as i32;
                let width =
                    approx_text_width(&history.query[start..end], pl_theme::FONT_META).max(1.0);
                frame.rect(
                    RectI::new(left, search.y + 12, width as i32, 18),
                    pl_theme::SELECTION_DIM,
                );
            }
        }
        text(
            frame,
            text_x,
            baseline,
            history.query.as_str(),
            pl_theme::FONT_META,
            pl_theme::TEXT,
        );
        if !history.preedit.is_empty() {
            let query_width = approx_text_width(&history.query, pl_theme::FONT_META) as i32;
            text(
                frame,
                text_x + query_width,
                baseline,
                history.preedit.as_str(),
                pl_theme::FONT_META,
                pl_theme::TEXT_SECONDARY,
            );
        }
    }
    let cursor_text = format!(
        "{}{}",
        &history.query[..history.cursor.min(history.query.len())],
        history.preedit
    );
    let caret_x = text_x + approx_text_width(&cursor_text, pl_theme::FONT_META) as i32;
    caret(
        frame,
        caret_x.min(search.right() - 6),
        search.y + 11,
        search.y + 32,
        pl_theme::ACCENT,
    );
    frame.hit_rect(ids::CHAT_HISTORY_SEARCH_INPUT, search);
}

fn draw_row(
    frame: &mut Frame,
    state: &AppState,
    row: RectI,
    filtered: usize,
    entry: &pl_core::ChatHistoryEntry,
) {
    let active = state.chat_history.active_id.as_deref() == Some(entry.id.as_str());
    let hovered = state.is_hovered(ids::chat_history_entry(filtered));
    if active || hovered {
        frame.round_rect(
            row,
            4,
            if active {
                pl_theme::SELECTION_DIM
            } else {
                pl_theme::HOVER
            },
        );
    }
    let time = relative_time(entry.updated_at);
    let time_width = approx_text_width(&time, META_FONT_SIZE) as i32;
    let title_width = (row.width - time_width - 26).max(10) as f32;
    text(
        frame,
        row.x + 8,
        row.y + 25,
        ellipsize(&entry.title, title_width),
        pl_theme::FONT_META,
        if active {
            pl_theme::ACCENT
        } else {
            pl_theme::TEXT
        },
    );
    text(
        frame,
        row.right() - time_width - 10,
        row.y + 25,
        time,
        META_FONT_SIZE,
        pl_theme::TEXT_MUTED,
    );
    frame.hit_rect(ids::chat_history_entry(filtered), row);
}

/// Truncate the title to the available width so it does not overlap the timestamp on the right.
fn ellipsize(value: &str, max_width: f32) -> String {
    if approx_text_width(value, pl_theme::FONT_META) <= max_width {
        return value.to_owned();
    }
    let mut output = String::new();
    for character in value.chars() {
        output.push(character);
        if approx_text_width(&output, pl_theme::FONT_META) + 10.0 > max_width {
            output.pop();
            output.push('…');
            break;
        }
    }
    output
}

/// Relative time description; future timestamps are shown as "just now".
fn relative_time(updated_at: u64) -> String {
    let seconds = pl_core::chat_unix_seconds().saturating_sub(updated_at);
    if seconds < 60 {
        "just now".to_owned()
    } else if seconds < 3600 {
        format!("{} minutes ago", seconds / 60)
    } else if seconds < 86_400 {
        format!("{} hours ago", seconds / 3600)
    } else {
        format!("{} days ago", seconds / 86_400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pl_core::ChatHistoryEntry;

    fn entry(id: &str, title: &str, updated_at: u64) -> ChatHistoryEntry {
        ChatHistoryEntry {
            id: id.to_owned(),
            title: title.to_owned(),
            updated_at,
            messages: Vec::new(),
        }
    }

    #[test]
    fn groups_and_rows_follow_scroll_offset() {
        let mut state = AppState::default();
        let now = pl_core::chat_unix_seconds();
        state.chat_history.entries = vec![
            entry("a", "today", now),
            entry("b", "yesterday", now.saturating_sub(86_400)),
            entry("c", "older", now.saturating_sub(86_400 * 3)),
        ];
        state.chat_history.scroll_y = 20;
        let panel = RectI::new(0, 0, 270, 647);
        let first = row_rect(&state, panel, 0).unwrap();
        assert_eq!(first.y, list_rect(panel).y + GROUP_HEADER_HEIGHT - 20);
        assert_eq!(
            content_height(&state),
            GROUP_HEADER_HEIGHT * 3 + 2 + ROW_HEIGHT * 3
        );
        let short_panel = RectI::new(0, 0, 270, 220);
        assert!(max_scroll(&state, short_panel) > 0);
    }

    #[test]
    fn search_filters_titles_and_messages() {
        let mut state = AppState::default();
        let mut message_entry = entry("a", "first", 0);
        message_entry.messages.push(pl_core::mock::ChatMessage {
            role: pl_core::mock::ChatRole::User,
            text: "special keyword".to_owned(),
            state: pl_core::mock::ChatMessageState::Done,
            tool_log: Vec::new(),
        });
        state.chat_history.entries = vec![message_entry, entry("b", "KEYWORD title", 0)];
        state.chat_history.query = "keyword".to_owned();
        assert_eq!(state.chat_history.visible_indices(), vec![0, 1]);
        state.chat_history.query = "first".to_owned();
        assert_eq!(state.chat_history.visible_indices(), vec![0]);
        state.chat_history.query = "missing".to_owned();
        assert!(state.chat_history.visible_indices().is_empty());
    }

    #[test]
    fn relative_time_formats_recent_updates() {
        let now = pl_core::chat_unix_seconds();
        assert_eq!(relative_time(now), "just now");
        assert_eq!(relative_time(now - 120), "2 minutes ago");
        assert_eq!(relative_time(now - 7200), "2 hours ago");
        assert_eq!(relative_time(now - 172_800), "2 days ago");
    }
}
