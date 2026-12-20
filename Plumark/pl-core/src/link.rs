//! Link overlay state: hit information, action menu, and input state of the link-edit dialog.
//!
//! It lives in `pl-core` so the parsing, view, and app layers can share one data structure,
//! while keeping `pl-core` independent of Markdown parsing crates.

use std::ops::Range;

use super::{clamp_char_boundary, AppState, TextSelection};

/// Position of a Markdown link in the source and its resolved target address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkInfo {
    /// Byte range of the link text in the source.
    pub label: Range<usize>,
    /// Resolved jump target.
    pub destination: String,
    /// Byte range of the full `[text](address)` in the source.
    pub source: Range<usize>,
}

/// Which field is currently being edited in the link-edit dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkEditField {
    Label,
    Destination,
}

/// State of a single-line input field in the link dialog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkTextField {
    pub text: String,
    /// Caret byte offset.
    pub cursor: usize,
    pub selection: Option<TextSelection>,
    /// IME pre-edit text.
    pub preedit: String,
}

impl LinkTextField {
    pub fn from_text(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self {
            text,
            cursor,
            selection: None,
            preedit: String::new(),
        }
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        self.selection
            .map(|selection| (selection.start(), selection.end()))
    }

    pub fn insert_text(&mut self, value: &str) {
        if value.is_empty() {
            return;
        }
        let (start, end) = self.selection_range().unwrap_or((self.cursor, self.cursor));
        let start = clamp_char_boundary(&self.text, start);
        let end = clamp_char_boundary(&self.text, end);
        self.text.replace_range(start..end, value);
        self.cursor = start + value.len();
        self.selection = None;
    }

    pub fn backspace(&mut self) {
        if let Some((start, end)) = self.selection_range() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.selection = None;
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let start = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    pub fn delete_forward(&mut self) {
        if let Some((start, end)) = self.selection_range() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.selection = None;
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        let end = self.text[self.cursor..]
            .char_indices()
            .nth(1)
            .map(|(index, _)| self.cursor + index)
            .unwrap_or(self.text.len());
        self.text.replace_range(self.cursor..end, "");
    }

    pub fn move_cursor(&mut self, delta: isize, extend: bool) {
        let from = self.cursor;
        if delta >= 0 {
            for _ in 0..delta {
                if self.cursor >= self.text.len() {
                    break;
                }
                self.cursor += self.text[self.cursor..]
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
                self.cursor -= self.text[..self.cursor]
                    .chars()
                    .next_back()
                    .map(char::len_utf8)
                    .unwrap_or(1);
            }
        }
        if extend {
            let anchor = self
                .selection
                .map(|selection| selection.anchor)
                .unwrap_or(from);
            self.selection = Some(TextSelection {
                anchor,
                head: self.cursor,
            });
        } else {
            self.selection = None;
        }
    }

    pub fn move_cursor_edge(&mut self, end: bool, extend: bool) {
        let from = self.cursor;
        self.cursor = if end { self.text.len() } else { 0 };
        if extend {
            let anchor = self
                .selection
                .map(|selection| selection.anchor)
                .unwrap_or(from);
            self.selection = Some(TextSelection {
                anchor,
                head: self.cursor,
            });
        } else {
            self.selection = None;
        }
    }

    pub fn select_all(&mut self) {
        self.selection = Some(TextSelection {
            anchor: 0,
            head: self.text.len(),
        });
        self.cursor = self.text.len();
    }

    pub fn set_preedit(&mut self, text: String) {
        self.preedit = text;
    }

    pub fn commit_preedit(&mut self, text: &str) {
        self.insert_text(text);
        self.preedit.clear();
    }

    /// Append the pre-edit text to the input field for drawing the caret and selection.
    pub fn displayed(&self) -> String {
        let cursor = clamp_char_boundary(&self.text, self.cursor);
        format!(
            "{}{}{}",
            &self.text[..cursor],
            self.preedit,
            &self.text[cursor..]
        )
    }
}

/// Floating toolbar shown when the caret lands inside link text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkToolbarState {
    pub anchor: (i32, i32),
    pub link: LinkInfo,
}

/// Link-edit dialog: keeps the original link range so saving can replace it as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkEditState {
    pub link: LinkInfo,
    pub label: LinkTextField,
    pub destination: LinkTextField,
    pub field: LinkEditField,
}

impl LinkEditState {
    pub fn new(link: LinkInfo, label: String, destination: String) -> Self {
        Self {
            link,
            label: LinkTextField::from_text(label),
            destination: LinkTextField::from_text(destination),
            field: LinkEditField::Label,
        }
    }

    pub fn active_field(&self) -> &LinkTextField {
        match self.field {
            LinkEditField::Label => &self.label,
            LinkEditField::Destination => &self.destination,
        }
    }

    pub fn active_field_mut(&mut self) -> &mut LinkTextField {
        match self.field {
            LinkEditField::Label => &mut self.label,
            LinkEditField::Destination => &mut self.destination,
        }
    }

    pub fn toggle_field(&mut self) {
        self.field = match self.field {
            LinkEditField::Label => LinkEditField::Destination,
            LinkEditField::Destination => LinkEditField::Label,
        };
    }
}

impl AppState {
    pub fn link_toolbar(&self) -> Option<&LinkToolbarState> {
        self.link_toolbar.as_ref()
    }

    pub fn close_link_toolbar(&mut self) {
        self.link_toolbar = None;
    }

    /// Open the link toolbar at the given mouse position, closing other overlays that could obscure it.
    pub fn open_link_toolbar(&mut self, link: LinkInfo, anchor: (i32, i32)) {
        self.close_context_menu();
        self.close_tree_menu();
        self.close_tab_menu();
        self.close_tab_context_menu();
        self.close_selection_toolbar();
        self.link_edit = None;
        self.link_toolbar = Some(LinkToolbarState { anchor, link });
    }

    pub fn link_edit(&self) -> Option<&LinkEditState> {
        self.link_edit.as_ref()
    }

    pub fn link_edit_mut(&mut self) -> Option<&mut LinkEditState> {
        self.link_edit.as_mut()
    }

    /// Open the edit dialog; the caller is responsible for extracting the link text from the source.
    pub fn open_link_edit(&mut self, link: LinkInfo, label: String) {
        self.close_link_toolbar();
        self.close_context_menu();
        self.close_selection_toolbar();
        let destination = link.destination.clone();
        self.link_edit = Some(LinkEditState::new(link, label, destination));
    }

    pub fn close_link_edit(&mut self) {
        self.link_edit = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_field_replaces_selection_and_tracks_cursor() {
        let mut field = LinkTextField::from_text("hello");
        field.select_all();
        field.insert_text("hi");
        assert_eq!(field.text, "hi");
        assert_eq!(field.cursor, 2);
        assert!(field.selection.is_none());
    }

    #[test]
    fn text_field_backspace_respects_utf8_boundaries() {
        let mut field = LinkTextField::from_text("€");
        field.backspace();
        assert!(field.text.is_empty());
        assert_eq!(field.cursor, 0);
    }

    #[test]
    fn move_cursor_can_extend_selection() {
        let mut field = LinkTextField::from_text("abcd");
        field.move_cursor_edge(false, false);
        field.move_cursor(2, true);
        assert_eq!(field.selection_range(), Some((0, 2)));
        field.move_cursor(-1, true);
        assert_eq!(field.selection_range(), Some((0, 1)));
    }

    #[test]
    fn displayed_text_includes_preedit_at_cursor() {
        let mut field = LinkTextField::from_text("ab");
        field.move_cursor_edge(false, false);
        field.set_preedit("€".to_owned());
        assert_eq!(field.displayed(), "€ab");
    }
}
