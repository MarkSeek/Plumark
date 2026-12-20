//! Chat history: session entries persisted across launches and the interaction state of the history panel.
//!
//! `pl-core` holds only in-memory structures; JSON reading and writing is done by `pl-config` into the corresponding vault's session directory.

use super::{clamp_char_boundary, TextSelection};
use crate::mock::{ChatMessage, ChatRole};
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum number of history sessions kept per vault.
pub const MAX_CHAT_HISTORY: usize = 50;
/// Maximum number of characters shown in a history title.
const TITLE_CHARS: usize = 48;
const FALLBACK_TITLE: &str = "New Chat";

/// Current Unix seconds; falls back to 0 if the system clock is invalid.
pub fn chat_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// An archived chat session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatHistoryEntry {
    /// Persistent identifier of the session, unique within a vault.
    pub id: String,
    /// List title, taken from the first user message.
    pub title: String,
    /// Unix seconds of the most recent update.
    pub updated_at: u64,
    /// Full message sequence, including tool summaries and message statuses.
    pub messages: Vec<ChatMessage>,
}

impl ChatHistoryEntry {
    /// Use the first line of the first user message as the title, truncating it if too long.
    pub fn title_from(messages: &[ChatMessage]) -> String {
        let first = messages
            .iter()
            .find(|message| message.role == ChatRole::User && !message.text.trim().is_empty())
            .map(|message| message.text.trim());
        let Some(first) = first else {
            return FALLBACK_TITLE.to_owned();
        };
        let line = first.lines().next().unwrap_or_default().trim();
        if line.is_empty() {
            return FALLBACK_TITLE.to_owned();
        }
        let mut title = String::new();
        for (index, character) in line.chars().enumerate() {
            if index >= TITLE_CHARS {
                title.push('…');
                break;
            }
            title.push(character);
        }
        title
    }

    /// Generate an identifier from the current milliseconds that does not collide with existing sessions.
    pub fn new_id(existing: &[Self]) -> String {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0);
        let base = format!("{millis:016x}");
        if !existing.iter().any(|entry| entry.id == base) {
            return base;
        }
        for suffix in 1..u32::MAX {
            let id = format!("{base}-{suffix:x}");
            if !existing.iter().any(|entry| entry.id == id) {
                return id;
            }
        }
        base
    }
}

/// Chat history list and inline history-view state on the Chat page; `entries` are ordered with the most recently updated first.
#[derive(Debug, Clone, Default)]
pub struct ChatHistoryState {
    pub entries: Vec<ChatHistoryEntry>,
    /// The currently active session; `None` means no message has been sent yet.
    pub active_id: Option<String>,
    /// Whether the Chat page shows the history view.
    pub open: bool,
    /// List scroll offset, in logical pixels.
    pub scroll_y: i32,
    /// Search keyword.
    pub query: String,
    /// Caret byte offset in the search box.
    pub cursor: usize,
    pub selection: Option<TextSelection>,
    /// IME pre-edit text, not added to `query` until committed.
    pub preedit: String,
}

impl ChatHistoryState {
    pub fn open(&mut self) {
        self.open = true;
        self.scroll_y = 0;
        self.query.clear();
        self.cursor = 0;
        self.selection = None;
        self.preedit.clear();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.selection = None;
        self.preedit.clear();
    }

    pub fn set_preedit(&mut self, text: String) {
        self.preedit = text;
    }

    pub fn commit_preedit(&mut self, text: &str) {
        self.insert_text(text);
        self.preedit.clear();
    }

    pub fn query_selection_range(&self) -> Option<(usize, usize)> {
        self.selection
            .map(|selection| (selection.start(), selection.end()))
    }

    pub fn insert_text(&mut self, value: &str) {
        if value.is_empty() {
            return;
        }
        let (start, end) = self
            .query_selection_range()
            .unwrap_or((self.cursor, self.cursor));
        let start = clamp_char_boundary(&self.query, start);
        let end = clamp_char_boundary(&self.query, end);
        self.query.replace_range(start..end, value);
        self.cursor = start + value.len();
        self.selection = None;
        self.scroll_y = 0;
    }

    pub fn backspace(&mut self) {
        if let Some((start, end)) = self.query_selection_range() {
            if end > start {
                self.query.replace_range(start..end, "");
                self.cursor = start;
                self.selection = None;
                self.scroll_y = 0;
                return;
            }
        }
        let cursor = self.cursor.min(self.query.len());
        if cursor == 0 {
            return;
        }
        let start = self.query[..cursor]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0);
        self.query.replace_range(start..cursor, "");
        self.cursor = start;
        self.scroll_y = 0;
    }

    pub fn delete_forward(&mut self) {
        if let Some((start, end)) = self.query_selection_range() {
            if end > start {
                self.query.replace_range(start..end, "");
                self.cursor = start;
                self.selection = None;
                self.scroll_y = 0;
                return;
            }
        }
        let cursor = self.cursor.min(self.query.len());
        if cursor >= self.query.len() {
            return;
        }
        let end = self.query[cursor..]
            .chars()
            .next()
            .map(|character| cursor + character.len_utf8())
            .unwrap_or(self.query.len());
        self.query.replace_range(cursor..end, "");
        self.scroll_y = 0;
    }

    pub fn move_cursor(&mut self, delta: isize) {
        self.selection = None;
        let cursor = self.cursor.min(self.query.len());
        self.cursor = if delta < 0 {
            let back = (-delta) as usize;
            self.query[..cursor]
                .char_indices()
                .rev()
                .nth(back - 1)
                .map(|(index, _)| index)
                .unwrap_or(0)
        } else {
            self.query[cursor..]
                .char_indices()
                .nth(delta as usize)
                .map(|(index, _)| cursor + index)
                .unwrap_or(self.query.len())
        };
    }

    pub fn move_cursor_edge(&mut self, end: bool) {
        self.selection = None;
        self.cursor = if end { self.query.len() } else { 0 };
    }

    pub fn select_all(&mut self) {
        self.selection = Some(TextSelection {
            anchor: 0,
            head: self.query.len(),
        });
        self.cursor = self.query.len();
    }

    /// Show the session when its title or message body matches the search term; an empty query shows all.
    pub fn matches(&self, entry: &ChatHistoryEntry) -> bool {
        let query = self.query.trim().to_lowercase();
        query.is_empty()
            || entry.title.to_lowercase().contains(&query)
            || entry
                .messages
                .iter()
                .any(|message| message.text.to_lowercase().contains(&query))
    }

    /// Index into `entries` for the current filtered result, in the same order as drawn.
    pub fn visible_indices(&self) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| self.matches(entry))
            .map(|(index, _)| index)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{ChatMessageState, ChatRole};

    fn message(role: ChatRole, text: &str) -> ChatMessage {
        ChatMessage {
            role,
            text: text.to_owned(),
            state: ChatMessageState::Done,
            tool_log: Vec::new(),
        }
    }

    #[test]
    fn title_uses_first_user_message() {
        let messages = vec![
            message(ChatRole::Assistant, "assistant first"),
            message(ChatRole::User, "  Hello history\nsecond line "),
            message(ChatRole::User, "another"),
        ];
        assert_eq!(ChatHistoryEntry::title_from(&messages), "Hello history");
    }

    #[test]
    fn title_falls_back_and_truncates() {
        let empty = vec![message(ChatRole::Assistant, "only assistant")];
        assert_eq!(ChatHistoryEntry::title_from(&empty), FALLBACK_TITLE);
        let long = vec![message(ChatRole::User, &"€".repeat(TITLE_CHARS + 10))];
        let title = ChatHistoryEntry::title_from(&long);
        assert_eq!(title.chars().count(), TITLE_CHARS + 1);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn new_id_avoids_existing_entries() {
        let existing = vec![ChatHistoryEntry {
            id: "0".to_owned(),
            title: FALLBACK_TITLE.to_owned(),
            updated_at: 0,
            messages: Vec::new(),
        }];
        let id = ChatHistoryEntry::new_id(&existing);
        assert_ne!(id, existing[0].id);
        assert_ne!(id, "0");
    }

    #[test]
    fn search_query_editing_tracks_cursor_and_selection() {
        let mut state = ChatHistoryState::default();
        state.insert_text("history");
        assert_eq!(state.query, "history");
        assert_eq!(state.cursor, "history".len());
        state.backspace();
        assert_eq!(state.query, "histor");
        state.insert_text("y chat");
        assert_eq!(state.query, "history chat");
        state.move_cursor(-1);
        state.delete_forward();
        assert_eq!(state.query, "history cha");
        state.select_all();
        assert_eq!(
            state.query_selection_range(),
            Some((0, "history cha".len()))
        );
        state.insert_text("x");
        assert_eq!(state.query, "x");
    }
}
