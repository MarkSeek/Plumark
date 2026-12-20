//! Shared search types: hit results, query input state, and dialog interaction state.
//!
//! These types live in `pl-core` so `pl-search` (which depends on `pl-core`) and
//! `pl-view` (which only reads `AppState`) can share one set of data without creating a dependency cycle.

use super::{clamp_char_boundary, AppState, TextSelection};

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
    /// Index of the matched document in `AppState::docs`.
    pub doc_index: usize,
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

/// Interaction state of the Ctrl+P search dialog.
///
/// `open` only controls whether the overlay is shown; the query, results, and selection are kept after closing,
/// so the editor can keep drawing hit highlights.
#[derive(Debug, Clone, Default)]
pub struct SearchState {
    pub open: bool,
    pub query: String,
    /// Query caret, as a byte offset.
    pub cursor: usize,
    /// Query selection, as byte offsets.
    pub selection: Option<TextSelection>,
    /// IME pre-edit text, shown at the caret but not yet added to `query`.
    pub preedit: String,
    pub case_sensitive: bool,
    pub hits: Vec<SearchHit>,
    /// Index of the currently selected result.
    pub selected: usize,
    /// Scroll offset of the results list, in logical pixels.
    pub scroll_y: i32,
}

impl SearchState {
    /// Open the dialog and select all existing query text so a new keyword can be typed directly.
    pub fn open(&mut self) {
        self.open = true;
        self.cursor = self.query.len();
        self.selection = Some(TextSelection {
            anchor: 0,
            head: self.query.len(),
        });
        self.scroll_y = 0;
        self.selected = if self.query.is_empty() {
            0
        } else {
            self.selected.min(self.hits.len().saturating_sub(1))
        };
    }

    /// Close the dialog while keeping the query and hits for editor highlighting.
    pub fn close(&mut self) {
        self.open = false;
        self.preedit.clear();
    }

    /// Ordered selection range within the query.
    pub fn query_selection_range(&self) -> Option<(usize, usize)> {
        self.selection
            .map(|selection| (selection.start(), selection.end()))
    }

    /// Replace the entire query directly.
    pub fn set_query(&mut self, value: &str) {
        self.query = value.to_owned();
        self.cursor = self.query.len();
        self.selection = None;
        self.preedit.clear();
    }

    /// Insert text, replacing the current selection.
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
    }

    /// Backspace: delete the selection when one exists, otherwise delete the character before the caret.
    pub fn backspace(&mut self) {
        if let Some((start, end)) = self.query_selection_range() {
            self.query.replace_range(start..end, "");
            self.cursor = start;
            self.selection = None;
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
    }

    /// Delete: delete the selection when one exists, otherwise delete the character after the caret.
    pub fn delete_forward(&mut self) {
        if let Some((start, end)) = self.query_selection_range() {
            self.query.replace_range(start..end, "");
            self.cursor = start;
            self.selection = None;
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
    }

    /// Move the caret by characters and clear the selection.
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

    /// Move the caret to the start or end of the query.
    pub fn move_cursor_edge(&mut self, end: bool) {
        self.selection = None;
        self.cursor = if end { self.query.len() } else { 0 };
    }

    /// Select the whole query.
    pub fn select_all(&mut self) {
        self.selection = Some(TextSelection {
            anchor: 0,
            head: self.query.len(),
        });
        self.cursor = self.query.len();
    }

    /// Set the IME pre-edit text.
    pub fn set_preedit(&mut self, text: String) {
        self.preedit = text;
    }

    /// Commit IME text at the caret.
    pub fn commit_preedit(&mut self, text: &str) {
        self.insert_text(text);
        self.preedit.clear();
    }

    /// Select the given result, clamped to the valid range.
    pub fn select_hit(&mut self, index: usize) {
        self.selected = index.min(self.hits.len().saturating_sub(1));
    }

    /// With no query the dialog shows recent files; with a query it shows search results.
    pub fn showing_recent(&self) -> bool {
        self.query.is_empty()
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
    /// Open the search dialog and close other overlays that could obscure it.
    pub fn open_search(&mut self) {
        self.search.open();
        self.context_menu = None;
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
        assert_eq!(state.query, "review");
        state.backspace();
        assert_eq!(state.query, "revie");
        state.move_cursor(-1);
        state.delete_forward();
        assert_eq!(state.query, "revi");
        state.select_all();
        state.insert_text("note");
        assert_eq!(state.query, "note");
    }

    #[test]
    fn unicode_cursor_moves_by_char_not_byte() {
        let mut state = SearchState::default();
        state.insert_text("€€€€");
        state.move_cursor(-2);
        assert_eq!(state.cursor, "€€".len());
        state.backspace();
        assert_eq!(state.query, "€€€");
    }

    #[test]
    fn preedit_is_displayed_until_committed() {
        let mut state = SearchState::default();
        state.insert_text("ab");
        state.move_cursor(-1);
        state.set_preedit("€".to_owned());
        assert_eq!(state.displayed_query(), "a€b");
        assert_eq!(state.query, "ab");
        state.commit_preedit("€");
        assert_eq!(state.query, "a€b");
        assert!(state.preedit.is_empty());
    }
}
