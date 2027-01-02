//! Link overlay state: hit information, action menu, and input state of the link-edit dialog.
//!
//! It lives in `pl-core` so the parsing, view, and app layers can share one data structure,
//! while keeping `pl-core` independent of Markdown parsing crates.

use std::ops::Range;

use super::{AppState, TextInput};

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
pub type LinkTextField = TextInput;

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
            label: LinkTextField::new(label),
            destination: LinkTextField::new(destination),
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
        self.close_canvas_context_menu();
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
        self.close_canvas_context_menu();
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
        let mut field = LinkTextField::new("hello");
        field.select_all();
        field.insert_text("hi");
        assert_eq!(field.text, "hi");
        assert_eq!(field.cursor, 2);
        assert!(field.selection.is_none());
    }

    #[test]
    fn text_field_backspace_respects_utf8_boundaries() {
        let mut field = LinkTextField::new("€");
        field.backspace();
        assert!(field.text.is_empty());
        assert_eq!(field.cursor, 0);
    }

    #[test]
    fn move_cursor_can_extend_selection() {
        let mut field = LinkTextField::new("abcd");
        field.move_cursor_edge(false, false);
        field.move_cursor(2, true);
        assert_eq!(field.selection_range(), Some((0, 2)));
        field.move_cursor(-1, true);
        assert_eq!(field.selection_range(), Some((0, 1)));
    }

    #[test]
    fn displayed_text_includes_preedit_at_cursor() {
        let mut field = LinkTextField::new("ab");
        field.move_cursor_edge(false, false);
        field.set_preedit("€".to_owned());
        assert_eq!(field.displayed_text(), "€ab");
    }
}
