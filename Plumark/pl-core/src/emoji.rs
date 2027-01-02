//! Emoji picker state: query input, selected item, scroll position, and insertion target.
//!
//! The data itself lives in `pl-emoji`; this crate holds only the mutable state shared with UI events,
//! avoiding a reverse dependency from `pl-core` on higher-level crates.

use super::AppState;
use rr_core::text::TextInput;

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
    /// Query text box, including caret, selection, and IME pre-edit.
    pub input: TextInput,
    /// Index of the currently selected result.
    pub selected: usize,
    /// Scroll offset of the results grid, in logical pixels.
    pub scroll_y: i32,
}

impl EmojiPickerState {
    pub fn query(&self) -> &str {
        &self.input.text
    }

    pub fn open(&mut self, target: EmojiTarget) {
        self.open = true;
        self.target = target;
        self.input.set_text("");
        self.selected = 0;
        self.scroll_y = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.input.clear_preedit();
        self.input.clear_selection();
    }

    pub fn query_selection_range(&self) -> Option<(usize, usize)> {
        self.input.selection_range()
    }

    pub fn insert_text(&mut self, value: &str) {
        self.input.insert_text(value);
        self.selected = 0;
    }

    pub fn backspace(&mut self) {
        self.input.backspace();
        self.selected = 0;
    }

    pub fn delete_forward(&mut self) {
        self.input.delete_forward();
        self.selected = 0;
    }

    pub fn move_cursor(&mut self, delta: isize) {
        self.input.move_cursor(delta as i32, false);
    }

    pub fn move_cursor_edge(&mut self, end: bool) {
        self.input.move_cursor_document(end, false);
    }

    pub fn select_all(&mut self) {
        self.input.select_all();
    }

    pub fn set_preedit(&mut self, text: String) {
        self.input.set_preedit(text);
    }

    pub fn commit_preedit(&mut self, text: &str) {
        self.insert_text(text);
        self.input.clear_preedit();
    }

    pub fn select(&mut self, index: usize, count: usize) {
        self.selected = index.min(count.saturating_sub(1));
    }

    pub fn scroll(&mut self, delta: i32) {
        self.scroll_y = (self.scroll_y + delta).max(0);
    }

    /// Append the pre-edit text to the query for drawing the input box.
    pub fn displayed_query(&self) -> String {
        self.input.displayed_text()
    }
}

impl AppState {
    /// Open the emoji panel and close any other overlays that could obscure it.
    pub fn open_emoji_picker(&mut self, target: EmojiTarget) {
        self.emoji_picker.open(target);
        self.context_menu = None;
        self.canvas_context_menu = None;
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
        assert_eq!(picker.query(), "fir");
        picker.move_cursor(-1);
        picker.insert_text("x");
        assert_eq!(picker.query(), "fixr");
        picker.select_all();
        picker.insert_text("cat");
        assert_eq!(picker.query(), "cat");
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
        assert_eq!(state.emoji_picker.query(), "");
        assert_eq!(state.emoji_picker.target, EmojiTarget::Source);
    }
}
