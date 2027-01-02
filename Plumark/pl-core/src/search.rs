//! Shared search types: hit results, query input state, and dialog interaction state.
//!
//! These types live in `pl-core` so `pl-search` (which depends on `pl-core`) and
//! `pl-view` (which only reads `AppState`) can share one set of data without creating a dependency cycle.

use std::path::PathBuf;

use super::{AppState, DocId};
use rr_core::text::TextInput;

/// Source of a hit: document body or file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchHitKind {
    /// The hit is in the document body; `byte_start` / `byte_end` are body byte offsets.
    #[default]
    Content,
    /// The hit is in the file name; `byte_start` / `byte_end` are title byte offsets.
    Filename,
}

/// A full-text search hit; byte offsets use the same coordinate system as `TextSelection`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchHit {
    /// Stable ID of the matched in-memory document; `None` for unopened disk files.
    pub doc_id: Option<DocId>,
    /// Hit source, determining whether byte offsets refer to the body or the file name.
    pub kind: SearchHitKind,
    /// Start of the hit range (original-text byte offset).
    pub byte_start: usize,
    /// End of the hit range (original-text byte offset).
    pub byte_end: usize,
    /// Line containing the hit, starting at 0.
    pub line: usize,
    /// Character column of the hit within its line, starting at 0.
    pub col: usize,
}

/// A context snippet around a content hit, captured together with the match so that
/// drawing results never needs to load the source document again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchSnippet {
    pub prefix: String,
    pub matched: String,
    pub suffix: String,
    pub ellipsis_before: bool,
    pub ellipsis_after: bool,
}

/// A search hit enriched with the information needed to render and open it without
/// keeping the whole vault in memory.
///
/// `path` is relative to the vault root (empty for in-memory demo documents), and
/// `title` is the file name. `hit.doc_id` is `Some` only for documents already
/// present in `AppState::docs`; unopened disk files use `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub hit: SearchHit,
    pub title: String,
    pub path: PathBuf,
    pub snippet: SearchSnippet,
}

/// Interaction state of the Ctrl+P search dialog.
///
/// `open` only controls whether the overlay is shown; the query, results, and selection are kept after closing,
/// so the editor can keep drawing hit highlights.
#[derive(Debug, Clone, Default)]
pub struct SearchState {
    pub open: bool,
    /// Query text box, including caret, selection, and IME pre-edit.
    pub input: TextInput,
    pub case_sensitive: bool,
    pub hits: Vec<SearchResult>,
    /// Whether a background search pass is still delivering result chunks.
    pub searching: bool,
    /// Whether the last pass stopped after hitting the result limit.
    pub truncated: bool,
    /// Index of the currently selected result.
    pub selected: usize,
    /// Scroll offset of the results list, in logical pixels.
    pub scroll_y: i32,
}

impl SearchState {
    pub fn query(&self) -> &str {
        &self.input.text
    }

    /// Open the dialog and select all existing query text so a new keyword can be typed directly.
    pub fn open(&mut self) {
        self.open = true;
        self.input.select_all();
        self.scroll_y = 0;
        self.selected = if self.input.text.is_empty() {
            0
        } else {
            self.selected.min(self.hits.len().saturating_sub(1))
        };
    }

    /// Close the dialog while keeping the query and hits for editor highlighting.
    pub fn close(&mut self) {
        self.open = false;
        self.input.clear_preedit();
    }

    /// Ordered selection range within the query.
    pub fn query_selection_range(&self) -> Option<(usize, usize)> {
        self.input.selection_range()
    }

    /// Replace the entire query directly.
    pub fn set_query(&mut self, value: &str) {
        self.input.set_text(value);
    }

    /// Insert text, replacing the current selection.
    pub fn insert_text(&mut self, value: &str) {
        self.input.insert_text(value);
    }

    /// Backspace: delete the selection when one exists, otherwise delete the character before the caret.
    pub fn backspace(&mut self) {
        self.input.backspace();
    }

    /// Delete: delete the selection when one exists, otherwise delete the character after the caret.
    pub fn delete_forward(&mut self) {
        self.input.delete_forward();
    }

    /// Move the caret by characters and clear the selection.
    pub fn move_cursor(&mut self, delta: isize) {
        self.input.move_cursor(delta as i32, false);
    }

    /// Move the caret to the start or end of the query.
    pub fn move_cursor_edge(&mut self, end: bool) {
        self.input.move_cursor_document(end, false);
    }

    /// Select the whole query.
    pub fn select_all(&mut self) {
        self.input.select_all();
    }

    /// Set the IME pre-edit text.
    pub fn set_preedit(&mut self, text: String) {
        self.input.set_preedit(text);
    }

    /// Commit IME text at the caret.
    pub fn commit_preedit(&mut self, text: &str) {
        self.input.commit_preedit(text);
    }

    /// Select the given result, clamped to the valid range.
    pub fn select_hit(&mut self, index: usize) {
        self.selected = index.min(self.hits.len().saturating_sub(1));
    }

    /// With no query the dialog shows recent files; with a query it shows search results.
    pub fn showing_recent(&self) -> bool {
        self.input.text.is_empty()
    }

    /// Select a row in the recent-file list; reset to zero when there are no rows.
    pub fn select_recent(&mut self, index: usize, count: usize) {
        self.selected = if count == 0 { 0 } else { index.min(count - 1) };
    }

    /// Scroll the results list; only positive (downward) offsets are allowed.
    pub fn scroll(&mut self, delta: i32) {
        self.scroll_y = (self.scroll_y + delta).max(0);
    }

    /// Append the pre-edit text to the query for drawing the input box.
    pub fn displayed_query(&self) -> String {
        self.input.displayed_text()
    }
}

impl AppState {
    /// Open the search dialog and close other overlays that could obscure it.
    pub fn open_search(&mut self) {
        self.search.open();
        self.context_menu = None;
        self.canvas_context_menu = None;
        self.tree_menu = None;
        self.tab_menu = None;
        self.close_link_toolbar();
        self.close_link_edit();
    }

    /// Close the dialog while keeping the query and hits for editor highlighting.
    pub fn close_search(&mut self) {
        self.search.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_and_delete_query_respects_cursor_and_selection() {
        let mut state = SearchState::default();
        state.insert_text("review");
        assert_eq!(state.query(), "review");
        state.backspace();
        assert_eq!(state.query(), "revie");
        state.move_cursor(-1);
        state.delete_forward();
        assert_eq!(state.query(), "revi");
        state.select_all();
        state.insert_text("note");
        assert_eq!(state.query(), "note");
    }

    #[test]
    fn unicode_cursor_moves_by_char_not_byte() {
        let mut state = SearchState::default();
        state.insert_text("€€€€");
        state.move_cursor(-2);
        assert_eq!(state.input.cursor, "€€".len());
        state.backspace();
        assert_eq!(state.query(), "€€€");
    }

    #[test]
    fn preedit_is_displayed_until_committed() {
        let mut state = SearchState::default();
        state.insert_text("ab");
        state.move_cursor(-1);
        state.set_preedit("€".to_owned());
        assert_eq!(state.displayed_query(), "a€b");
        assert_eq!(state.query(), "ab");
        state.commit_preedit("€");
        assert_eq!(state.query(), "a€b");
        assert!(state.input.preedit.is_empty());
    }
}
