//! Emoji picker state: query input, selected item, scroll position, and insertion target.
//!
//! The data itself lives in `pl-emoji`; this crate holds only the mutable state shared with UI events,
//! avoiding a reverse dependency from `pl-core` on higher-level crates.

use super::{clamp_char_boundary, AppState, TextSelection};

/// Which input box receives the shortcode after the picker closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmojiTarget {
    Source,
    Wysiwyg,
    Chat,
}

impl Default for EmojiTarget {
    fn default() -> Self {
        Self::Wysiwyg
    }
}

/// Interaction state of the panel opened with Ctrl+Shift+E.
#[derive(Debug, Clone, Default)]
pub struct EmojiPickerState {
    pub open: bool,
    pub target: EmojiTarget,
    pub query: String,
    /// Query caret, as a byte offset.
    pub cursor: usize,
    pub selection: Option<TextSelection>,
    /// IME pre-edit text, not added to `query` until committed.
    pub preedit: String,
    /// Index of the currently selected result.
    pub selected: usize,
    /// Scroll offset of the results grid, in logical pixels.
    pub scroll_y: i32,
}

impl EmojiPickerState {
    pub fn open(&mut self, target: EmojiTarget) {
        self.open = true;
        self.target = target;
        self.query.clear();
        self.cursor = 0;
        self.selection = None;
        self.preedit.clear();
        self.selected = 0;
        self.scroll_y = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.preedit.clear();
        self.selection = None;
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
        self.selected = 0;
    }

    pub fn backspace(&mut self) {
        if let Some((start, end)) = self.query_selection_range() {
            self.query.replace_range(start..end, "");
            self.cursor = start;
            self.selection = None;
            self.selected = 0;
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let start = self.query[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0);
        self.query.replace_range(start..self.cursor, "");
        self.cursor = start;
        self.selected = 0;
    }

    pub fn delete_forward(&mut self) {
        if let Some((start, end)) = self.query_selection_range() {
            self.query.replace_range(start..end, "");
            self.cursor = start;
            self.selection = None;
            self.selected = 0;
            return;
        }
        if self.cursor >= self.query.len() {
            return;
        }
        let end = self.query[self.cursor..]
            .char_indices()
            .nth(1)
            .map(|(index, _)| self.cursor + index)
            .unwrap_or(self.query.len());
        self.query.replace_range(self.cursor..end, "");
        self.selected = 0;
    }

    pub fn move_cursor(&mut self, delta: isize) {
        self.selection = None;
        if delta >= 0 {
            for _ in 0..delta {
                if self.cursor >= self.query.len() {
                    break;
                }
                self.cursor += self.query[self.cursor..]
                    .chars()
                    .next()
                    .map(char::len_utf8)
                    .unwrap_or(1);
            }
        } else {
            for _ in 0..(-delta) {
                if self.cursor == 0 {
                    break;
                }
                self.cursor -= self.query[..self.cursor]
                    .chars()
                    .next_back()
                    .map(char::len_utf8)
                    .unwrap_or(1);
            }
        }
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

    pub fn set_preedit(&mut self, text: String) {
        self.preedit = text;
    }

    pub fn commit_preedit(&mut self, text: &str) {
        self.insert_text(text);
        self.preedit.clear();
    }

    pub fn select(&mut self, index: usize, count: usize) {
        self.selected = index.min(count.saturating_sub(1));
    }

    pub fn scroll(&mut self, delta: i32) {
        self.scroll_y = (self.scroll_y + delta).max(0);
    }

    /// Append the pre-edit text to the query for drawing the input box.
    pub fn displayed_query(&self) -> String {
        let cursor = clamp_char_boundary(&self.query, self.cursor);
        format!(
            "{}{}{}",
            &self.query[..cursor],
            self.preedit,
            &self.query[cursor..]
        )
    }
}

impl AppState {
    /// Open the emoji panel and close any other overlays that could obscure it.
    pub fn open_emoji_picker(&mut self, target: EmojiTarget) {
        self.emoji_picker.open(target);
        self.context_menu = None;
        self.tree_menu = None;
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.selection_toolbar = None;
        self.close_link_toolbar();
        self.close_link_edit();
        self.search.close();
    }

    /// Close the emoji panel.
    pub fn close_emoji_picker(&mut self) {
        self.emoji_picker.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_editing_respects_cursor_and_selection() {
        let mut picker = EmojiPickerState::default();
        picker.insert_text("fire");
        picker.backspace();
        assert_eq!(picker.query, "fir");
        picker.move_cursor(-1);
        picker.insert_text("x");
        assert_eq!(picker.query, "fixr");
        picker.select_all();
        picker.insert_text("cat");
        assert_eq!(picker.query, "cat");
    }

    #[test]
    fn opening_picker_resets_query_and_remembers_target() {
        let mut state = AppState::default();
        state.open_emoji_picker(EmojiTarget::Chat);
        assert!(state.emoji_picker.open);
        assert_eq!(state.emoji_picker.target, EmojiTarget::Chat);
        state.emoji_picker.insert_text("smile");
        state.close_emoji_picker();
        assert!(!state.emoji_picker.open);
        state.open_emoji_picker(EmojiTarget::Source);
        assert_eq!(state.emoji_picker.query, "");
        assert_eq!(state.emoji_picker.target, EmojiTarget::Source);
    }
}
