//! Shared text-buffer primitives: UTF-8 boundary clamping, word boundaries, selections, and width wrapping.
//!
//! Immediate-mode widgets and applications share these algorithms so cursor placement,
//! selection, and hit testing agree on the same byte-offset semantics.

use std::borrow::Cow;
use std::cell::RefCell;
use std::time::Instant;

/// Text selection, represented by an anchor and an active end, both byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSelection {
    pub anchor: usize,
    pub head: usize,
}

impl TextSelection {
    /// Smaller endpoint of the selection.
    pub fn start(self) -> usize {
        self.anchor.min(self.head)
    }

    /// Larger endpoint of the selection.
    pub fn end(self) -> usize {
        self.anchor.max(self.head)
    }

    /// Whether the selection is empty.
    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }
}

/// Clamp a byte offset to a UTF-8 character boundary within `value`.
pub fn clamp_char_boundary(value: &str, offset: usize) -> usize {
    let mut offset = offset.min(value.len());
    while offset > 0 && !value.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

fn word_category(character: char) -> u8 {
    if character.is_alphanumeric() || character == '_' {
        1
    } else if character.is_whitespace() {
        2
    } else {
        3
    }
}

/// Start position of the word before the caret: skip whitespace first, then skip characters of the same kind.
pub fn prev_word_offset(value: &str, offset: usize) -> usize {
    let mut cursor = clamp_char_boundary(value, offset);
    while let Some((index, character)) = value[..cursor].char_indices().next_back() {
        if !character.is_whitespace() {
            break;
        }
        cursor = index;
    }
    let category = value[..cursor].chars().next_back().map(word_category);
    while let Some(category) = category {
        let Some((index, character)) = value[..cursor].char_indices().next_back() else {
            break;
        };
        if word_category(character) != category {
            break;
        }
        cursor = index;
    }
    cursor
}

/// Start position of the word after the caret: consume the current word first, then skip punctuation and whitespace.
pub fn next_word_offset(value: &str, offset: usize) -> usize {
    let mut cursor = clamp_char_boundary(value, offset);
    if value[cursor..]
        .chars()
        .next()
        .is_some_and(char::is_alphanumeric)
    {
        let mut end = cursor;
        for (index, character) in value[cursor..].char_indices() {
            if !character.is_alphanumeric() && character != '_' {
                break;
            }
            end = cursor + index + character.len_utf8();
        }
        cursor = end;
    }
    while let Some(character) = value[cursor..].chars().next() {
        if character.is_alphanumeric() || character == '_' {
            break;
        }
        cursor += character.len_utf8();
    }
    cursor
}

/// Expand outward from the clicked byte offset to select a word made of characters of the same kind.
pub fn word_range_in(value: &str, offset: usize) -> (usize, usize) {
    let offset = clamp_char_boundary(value, offset);
    let Some(category) = value[offset..]
        .chars()
        .next()
        .or_else(|| value[..offset].chars().next_back())
        .map(word_category)
    else {
        return (0, 0);
    };
    let mut start = offset;
    while start > 0 {
        let Some((index, character)) = value[..start].char_indices().next_back() else {
            break;
        };
        if word_category(character) != category {
            break;
        }
        start = index;
    }
    let mut end = offset;
    for (index, character) in value[offset..].char_indices() {
        if word_category(character) != category {
            break;
        }
        end = offset + index + character.len_utf8();
    }
    (start, end)
}

/// Text width estimation and wrapping: shared by drawing and layout estimation to keep the algorithms from drifting apart.
pub mod text_layout {
    /// Approximately estimate text width, used for wrapping and segment coloring within a line.
    pub fn approx_text_width(value: &str, font_size: f32) -> f32 {
        let unit = font_size * 0.58;
        value
            .chars()
            .map(|character| {
                if character == ' ' {
                    unit * 0.38
                } else if "iljtfr.,:;'".contains(character) {
                    unit * 0.42
                } else if character.is_ascii() {
                    unit
                } else {
                    font_size
                }
            })
            .sum()
    }

    /// Hard-break an overlong word by character and return the final segment that can stand alone on a line.
    fn split_long_word(
        lines: &mut Vec<String>,
        word: &str,
        max_width: f32,
        font_size: f32,
    ) -> String {
        let mut piece = String::new();
        for character in word.chars() {
            let candidate = format!("{piece}{character}");
            if !piece.is_empty() && approx_text_width(&candidate, font_size) > max_width {
                lines.push(std::mem::take(&mut piece));
            }
            piece.push(character);
        }
        piece
    }

    /// Wrap by pixel width; preserve explicit newlines and break very long words or Chinese runs by character when there is no space.
    pub fn wrap_text(value: &str, max_width: f32, font_size: f32) -> Vec<String> {
        let max_width = max_width.max(font_size);
        let mut lines = Vec::new();
        for paragraph in value.split('\n') {
            if paragraph.trim().is_empty() {
                lines.push(String::new());
                continue;
            }
            let mut current = String::new();
            for word in paragraph.split_whitespace() {
                if current.is_empty() {
                    current = if approx_text_width(word, font_size) <= max_width {
                        word.to_owned()
                    } else {
                        split_long_word(&mut lines, word, max_width, font_size)
                    };
                    continue;
                }
                let candidate = format!("{current} {word}");
                if approx_text_width(&candidate, font_size) <= max_width {
                    current = candidate;
                } else {
                    lines.push(std::mem::take(&mut current));
                    current = if approx_text_width(word, font_size) <= max_width {
                        word.to_owned()
                    } else {
                        split_long_word(&mut lines, word, max_width, font_size)
                    };
                }
            }
            lines.push(current);
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        lines
    }

    /// Wrap by pixel width and return each line's byte range in the original text; original bytes and whitespace are preserved,
    /// so input drawing, caret positioning, and selection hits can share it, avoiding offset mismatches from rewriting text.
    pub fn wrap_ranges(value: &str, max_width: f32, font_size: f32) -> Vec<(usize, usize)> {
        wrap_ranges_with(value, max_width, font_size, approx_text_width)
    }

    /// Same wrapping rules as `wrap_ranges`, but character widths are supplied by the caller,
    /// so drawing and caret placement can use real shaped widths instead of estimates.
    pub fn wrap_ranges_with(
        value: &str,
        max_width: f32,
        font_size: f32,
        mut measure: impl FnMut(&str, f32) -> f32,
    ) -> Vec<(usize, usize)> {
        let max_width = max_width.max(font_size);
        let mut lines = Vec::new();
        let mut line_start = 0usize;
        let mut width = 0.0f32;
        for (index, character) in value.char_indices() {
            if character == '\n' {
                lines.push((line_start, index));
                line_start = index + 1;
                width = 0.0;
                continue;
            }
            let char_width = measure(&character.to_string(), font_size);
            if width > 0.0 && width + char_width > max_width {
                lines.push((line_start, index));
                line_start = index;
                width = 0.0;
            }
            width += char_width;
        }
        lines.push((line_start, value.len()));
        lines
    }
}

/// Measured geometry shared by drawing, hit testing, caret navigation, and scrolling.
#[derive(Debug, Clone, Default)]
pub struct TextInputLayout {
    /// Byte ranges of each visual line in `visible`.
    pub lines: Vec<(usize, usize)>,
    /// Cumulative measured width at each byte offset of `visible`; length is `visible.len() + 1`.
    pub advances: Vec<f32>,
    /// Text actually drawn, including preedit, secret masking, and ellipsis truncation.
    pub visible: String,
    /// Visible byte offset -> committed text byte offset; length is `visible.len() + 1`.
    pub offsets: Vec<usize>,
    /// Visible byte offset where the caret belongs.
    pub caret: usize,
    /// Visual line containing the caret.
    pub caret_line: usize,
    /// Vertical scroll offset in logical pixels.
    pub scroll_y: i32,
    /// Total content height in logical pixels.
    pub content_height: i32,
    /// Viewport height in logical pixels, used to clamp scrolling.
    pub viewport_height: i32,
    /// Width used to compute this layout.
    pub wrap_width: f32,
}

impl TextInputLayout {
    /// Committed byte offset corresponding to a visible byte offset.
    pub fn committed_at(&self, visible_offset: usize) -> usize {
        self.offsets
            .get(visible_offset.min(self.visible.len()))
            .copied()
            .unwrap_or(0)
    }

    /// Visible byte offset at or after a committed byte offset.
    pub fn visible_offset_for(&self, committed: usize) -> usize {
        let position = self
            .offsets
            .iter()
            .position(|&offset| offset >= committed)
            .unwrap_or(self.visible.len());
        position.min(self.visible.len())
    }

    /// Visible byte offset at a horizontal coordinate relative to the text origin, using character midpoints.
    pub fn offset_at_x(&self, line_index: usize, relative_x: f32) -> usize {
        let Some(&(start, end)) = self.lines.get(line_index) else {
            return 0;
        };
        let base = self.advances.get(start).copied().unwrap_or(0.0);
        for (index, character) in self.visible[start..end].char_indices() {
            let byte = start + index;
            let left = self.advances.get(byte).copied().unwrap_or(0.0) - base;
            let right = self
                .advances
                .get(byte + character.len_utf8())
                .copied()
                .unwrap_or(left)
                - base;
            if relative_x < (left + right) * 0.5 {
                return byte;
            }
        }
        end
    }

    /// Visual line containing a visible byte offset.
    pub fn line_at(&self, visible_offset: usize) -> usize {
        for (index, &(start, end)) in self.lines.iter().enumerate() {
            if visible_offset <= end || index + 1 == self.lines.len() {
                return index;
            }
            if visible_offset < start {
                return index.saturating_sub(1);
            }
        }
        0
    }
}

/// Interior-mutable cache written during the read-only draw phase.
#[derive(Debug, Clone, Default)]
pub struct TextInputLayoutCache {
    layout: RefCell<TextInputLayout>,
}

impl TextInputLayoutCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self) -> TextInputLayout {
        self.layout.borrow().clone()
    }

    pub fn with<R>(&self, f: impl FnOnce(&TextInputLayout) -> R) -> R {
        f(&self.layout.borrow())
    }

    pub fn set(&self, layout: TextInputLayout) {
        *self.layout.borrow_mut() = layout;
    }

    pub fn set_scroll_y(&self, scroll_y: i32) {
        self.layout.borrow_mut().scroll_y = scroll_y;
    }

    pub fn clear(&self) {
        *self.layout.borrow_mut() = TextInputLayout::default();
    }
}

/// Shared editing semantics for all text input surfaces, including document editors with custom storage.
pub trait TextBuffer {
    fn text(&self) -> Cow<'_, str>;
    fn cursor(&self) -> usize;
    fn set_cursor_raw(&mut self, offset: usize);
    fn selection(&self) -> Option<TextSelection>;
    fn set_selection_raw(&mut self, selection: Option<TextSelection>);
    fn preedit(&self) -> &str;
    fn set_preedit_raw(&mut self, preedit: String);
    /// Replace a byte range and place the caret after the replacement; implementations may record undo.
    fn replace_range(&mut self, start: usize, end: usize, replacement: &str);

    fn selection_range(&self) -> Option<(usize, usize)> {
        self.selection()
            .map(|selection| (selection.start(), selection.end()))
    }

    fn set_cursor(&mut self, offset: usize, extend: bool) {
        let text = self.text();
        let offset = clamp_char_boundary(text.as_ref(), offset);
        if extend {
            let anchor = self
                .selection()
                .map(|selection| selection.anchor)
                .unwrap_or(self.cursor());
            self.set_selection_raw(Some(TextSelection {
                anchor,
                head: offset,
            }));
        } else {
            self.set_selection_raw(None);
        }
        self.set_cursor_raw(offset);
    }

    fn select_range(&mut self, start: usize, end: usize) {
        let text = self.text();
        let start = clamp_char_boundary(text.as_ref(), start);
        let end = clamp_char_boundary(text.as_ref(), end.max(start));
        self.set_selection_raw(Some(TextSelection {
            anchor: start,
            head: end,
        }));
        self.set_cursor_raw(end);
    }

    fn select_all(&mut self) {
        let len = self.text().len();
        self.select_range(0, len);
    }

    fn clear_selection(&mut self) {
        self.set_selection_raw(None);
    }

    /// Collapse a non-empty selection to one end when moving without Shift.
    fn collapse_selection(&mut self, delta: i32) -> bool {
        let Some(selection) = self.selection() else {
            return false;
        };
        self.set_selection_raw(None);
        let target = if delta < 0 {
            selection.start()
        } else {
            selection.end()
        };
        self.set_cursor_raw(target);
        true
    }

    fn insert_text(&mut self, value: &str) -> usize {
        if value.is_empty() {
            return self.cursor();
        }
        let text = self.text();
        let (start, end) = self
            .selection_range()
            .unwrap_or((self.cursor(), self.cursor()));
        let start = clamp_char_boundary(text.as_ref(), start);
        let end = clamp_char_boundary(text.as_ref(), end.max(start));
        self.replace_range(start, end, value);
        self.cursor()
    }

    fn backspace(&mut self) -> usize {
        if let Some((start, end)) = self.selection_range() {
            self.replace_range(start, end, "");
            return self.cursor();
        }
        if self.cursor() == 0 {
            return 0;
        }
        let text = self.text();
        let offset = clamp_char_boundary(text.as_ref(), self.cursor());
        let previous = text.as_ref()[..offset]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0);
        self.replace_range(previous, offset, "");
        self.cursor()
    }

    fn delete_forward(&mut self) -> usize {
        if let Some((start, end)) = self.selection_range() {
            self.replace_range(start, end, "");
            return self.cursor();
        }
        let text = self.text();
        let offset = clamp_char_boundary(text.as_ref(), self.cursor());
        let end = text.as_ref()[offset..]
            .char_indices()
            .next()
            .map(|(index, character)| offset + index + character.len_utf8())
            .unwrap_or(offset);
        self.replace_range(offset, end, "");
        self.cursor()
    }

    fn delete_word(&mut self, forward: bool) {
        let text = self.text();
        let value = text.as_ref();
        let (start, end) = self.selection_range().unwrap_or_else(|| {
            let offset = clamp_char_boundary(value, self.cursor());
            if forward {
                (offset, next_word_offset(value, offset))
            } else {
                (prev_word_offset(value, offset), offset)
            }
        });
        if start < end {
            self.replace_range(start, end, "");
        }
    }

    fn move_cursor(&mut self, delta: i32, extend: bool) {
        if !extend && self.collapse_selection(delta) {
            return;
        }
        let text = self.text();
        let value = text.as_ref();
        let mut offset = clamp_char_boundary(value, self.cursor());
        if delta >= 0 {
            for _ in 0..delta {
                match value[offset..].chars().next() {
                    Some(character) => offset += character.len_utf8(),
                    None => break,
                }
            }
        } else {
            for _ in 0..delta.abs() {
                match value[..offset].char_indices().next_back() {
                    Some((index, _)) => offset = index,
                    None => break,
                }
            }
        }
        self.set_cursor(offset, extend);
    }

    fn move_cursor_word(&mut self, delta: i32, extend: bool) {
        if !extend && self.collapse_selection(delta) {
            return;
        }
        let text = self.text();
        let value = text.as_ref();
        let offset = clamp_char_boundary(value, self.cursor());
        let target = if delta < 0 {
            prev_word_offset(value, offset)
        } else {
            next_word_offset(value, offset)
        };
        self.set_cursor(target, extend);
    }

    fn move_cursor_edge(&mut self, end: bool, extend: bool) {
        if !extend && self.collapse_selection(if end { 1 } else { -1 }) {
            return;
        }
        let text = self.text();
        let value = text.as_ref();
        let mut offset = clamp_char_boundary(value, self.cursor());
        if end {
            while let Some(character) = value[offset..].chars().next() {
                if character == '\n' {
                    break;
                }
                offset += character.len_utf8();
            }
        } else {
            while let Some((index, character)) = value[..offset].char_indices().next_back() {
                if character == '\n' {
                    offset = index + 1;
                    break;
                }
                offset = index;
            }
        }
        self.set_cursor(offset, extend);
    }

    fn move_cursor_document(&mut self, end: bool, extend: bool) {
        let target = if end { self.text().len() } else { 0 };
        self.set_cursor(target, extend);
    }

    fn word_range_at(&self, offset: usize) -> (usize, usize) {
        let text = self.text();
        word_range_in(text.as_ref(), offset)
    }

    fn displayed_text(&self) -> String {
        let text = self.text();
        let value = text.as_ref();
        let cursor = clamp_char_boundary(value, self.cursor());
        if self.preedit().is_empty() {
            value.to_owned()
        } else {
            format!("{}{}{}", &value[..cursor], self.preedit(), &value[cursor..])
        }
    }

    /// Committed byte offset -> offset in `displayed_text()`.
    fn text_offset_to_display(&self, offset: usize) -> usize {
        let text = self.text();
        let cursor = clamp_char_boundary(text.as_ref(), self.cursor());
        let offset = clamp_char_boundary(text.as_ref(), offset);
        if self.preedit().is_empty() || offset <= cursor {
            offset
        } else {
            offset + self.preedit().len()
        }
    }

    /// Offset in `displayed_text()` -> committed byte offset.
    fn display_offset_to_text(&self, offset: usize) -> usize {
        let text = self.text();
        let value = text.as_ref();
        let cursor = clamp_char_boundary(value, self.cursor());
        let preedit_len = self.preedit().len();
        if preedit_len == 0 || offset <= cursor {
            clamp_char_boundary(value, offset)
        } else if offset < cursor + preedit_len {
            cursor
        } else {
            clamp_char_boundary(value, offset - preedit_len)
        }
    }

    fn set_preedit(&mut self, text: String) {
        self.set_preedit_raw(text);
    }

    fn clear_preedit(&mut self) {
        self.set_preedit_raw(String::new());
    }

    fn commit_preedit(&mut self, value: &str) {
        self.clear_preedit();
        self.insert_text(value);
    }
}

/// Concrete state of a single-line or wrapped multi-line text input box.
#[derive(Debug, Clone, Default)]
pub struct TextInput {
    pub text: String,
    pub cursor: usize,
    pub selection: Option<TextSelection>,
    pub preedit: String,
    /// Draw-time layout cache shared by drawing, caret navigation, hit testing, and scrolling.
    pub layout: TextInputLayoutCache,
}

impl PartialEq for TextInput {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
            && self.cursor == other.cursor
            && self.selection == other.selection
            && self.preedit == other.preedit
    }
}

impl Eq for TextInput {}

impl TextInput {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            cursor: text.len(),
            text,
            ..Self::default()
        }
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.selection = None;
        self.preedit.clear();
        self.layout.clear();
    }

    pub fn set_text(&mut self, value: impl Into<String>) {
        self.text = value.into();
        self.cursor = self.text.len();
        self.selection = None;
        self.preedit.clear();
        self.layout.clear();
    }

    /// Move the caret vertically using the measured wrap layout (wrapped mode only).
    pub fn move_cursor_vertical(&mut self, delta: i32, extend: bool) {
        let layout = self.layout.get();
        if layout.lines.is_empty() {
            return;
        }
        let target_line =
            (layout.caret_line as i32 + delta).clamp(0, layout.lines.len() as i32 - 1) as usize;
        let caret_x = layout.advances.get(layout.caret).copied().unwrap_or(0.0);
        let visible = layout.offset_at_x(target_line, caret_x);
        let committed = layout.committed_at(visible);
        self.set_cursor(committed, extend);
    }

    /// Move the caret to the start or end of the current wrapped visual line.
    pub fn move_cursor_line_edge(&mut self, end: bool, extend: bool) {
        let layout = self.layout.get();
        if let Some(&(start, line_end)) = layout.lines.get(layout.caret_line) {
            let visible = if end { line_end } else { start };
            let committed = layout.committed_at(visible);
            self.set_cursor(committed, extend);
        } else {
            self.move_cursor_document(end, extend);
        }
    }

    /// Scroll the wrapped content by `delta_lines`, clamped to the measured content height.
    pub fn scroll_lines(&mut self, delta_lines: f32, line_height: i32) -> i32 {
        let mut layout = self.layout.get();
        let max_scroll = (layout.content_height - layout.viewport_height).max(0);
        let pixels = (delta_lines * line_height as f32).round() as i32;
        layout.scroll_y = (layout.scroll_y + pixels).clamp(0, max_scroll);
        let scroll_y = layout.scroll_y;
        self.layout.set(layout);
        scroll_y
    }

    /// Maximum scroll offset derived from the latest measured layout.
    pub fn max_scroll(&self) -> i32 {
        self.layout
            .with(|layout| (layout.content_height - layout.viewport_height).max(0))
    }

    /// Inherent forwarding methods so callers need not import [`TextBuffer`] explicitly.
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        <Self as TextBuffer>::selection_range(self)
    }

    pub fn set_cursor(&mut self, offset: usize, extend: bool) {
        <Self as TextBuffer>::set_cursor(self, offset, extend);
    }

    pub fn select_range(&mut self, start: usize, end: usize) {
        <Self as TextBuffer>::select_range(self, start, end);
    }

    pub fn select_all(&mut self) {
        <Self as TextBuffer>::select_all(self);
    }

    pub fn clear_selection(&mut self) {
        <Self as TextBuffer>::clear_selection(self);
    }

    pub fn insert_text(&mut self, value: &str) -> usize {
        <Self as TextBuffer>::insert_text(self, value)
    }

    pub fn backspace(&mut self) -> usize {
        <Self as TextBuffer>::backspace(self)
    }

    pub fn delete_forward(&mut self) -> usize {
        <Self as TextBuffer>::delete_forward(self)
    }

    pub fn delete_word(&mut self, forward: bool) {
        <Self as TextBuffer>::delete_word(self, forward);
    }

    pub fn move_cursor(&mut self, delta: i32, extend: bool) {
        <Self as TextBuffer>::move_cursor(self, delta, extend);
    }

    pub fn move_cursor_word(&mut self, delta: i32, extend: bool) {
        <Self as TextBuffer>::move_cursor_word(self, delta, extend);
    }

    pub fn move_cursor_edge(&mut self, end: bool, extend: bool) {
        <Self as TextBuffer>::move_cursor_edge(self, end, extend);
    }

    pub fn move_cursor_document(&mut self, end: bool, extend: bool) {
        <Self as TextBuffer>::move_cursor_document(self, end, extend);
    }

    pub fn word_range_at(&self, offset: usize) -> (usize, usize) {
        <Self as TextBuffer>::word_range_at(self, offset)
    }

    pub fn displayed_text(&self) -> String {
        <Self as TextBuffer>::displayed_text(self)
    }

    pub fn text_offset_to_display(&self, offset: usize) -> usize {
        <Self as TextBuffer>::text_offset_to_display(self, offset)
    }

    pub fn display_offset_to_text(&self, offset: usize) -> usize {
        <Self as TextBuffer>::display_offset_to_text(self, offset)
    }

    pub fn set_preedit(&mut self, text: String) {
        <Self as TextBuffer>::set_preedit(self, text);
    }

    pub fn clear_preedit(&mut self) {
        <Self as TextBuffer>::clear_preedit(self);
    }

    pub fn commit_preedit(&mut self, value: &str) {
        <Self as TextBuffer>::commit_preedit(self, value);
    }
}

impl TextBuffer for TextInput {
    fn text(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.text)
    }

    fn cursor(&self) -> usize {
        self.cursor
    }

    fn set_cursor_raw(&mut self, offset: usize) {
        self.cursor = clamp_char_boundary(&self.text, offset);
    }

    fn selection(&self) -> Option<TextSelection> {
        self.selection
    }

    fn set_selection_raw(&mut self, selection: Option<TextSelection>) {
        self.selection = selection;
    }

    fn preedit(&self) -> &str {
        &self.preedit
    }

    fn set_preedit_raw(&mut self, preedit: String) {
        self.preedit = preedit;
    }

    fn replace_range(&mut self, start: usize, end: usize, replacement: &str) {
        let start = clamp_char_boundary(&self.text, start);
        let end = clamp_char_boundary(&self.text, end.max(start));
        self.text.replace_range(start..end, replacement);
        self.selection = None;
        self.cursor = clamp_char_boundary(&self.text, start + replacement.len());
    }
}

/// Maximum pointer distance in logical pixels between consecutive clicks of a multi-click sequence.
pub const MULTI_CLICK_RADIUS: i32 = 6;

/// Maximum elapsed time in milliseconds between consecutive clicks of a multi-click sequence.
pub const MULTI_CLICK_INTERVAL_MS: u128 = 500;

/// Records the most recent text click and the currently dragged text region.
///
/// `T` identifies the text region; applications supply their own target type (a `WidgetId`,
/// an application enum, or a plain integer). Keeping this state machine in `rr-core` lets every
/// text input share identical double-click, triple-click, and drag behavior.
#[derive(Debug, Clone, Copy)]
pub struct TextPointerState<T> {
    drag: Option<T>,
    click: Option<TextClick<T>>,
}

#[derive(Debug, Clone, Copy)]
struct TextClick<T> {
    target: T,
    point: (i32, i32),
    at: Instant,
    count: u8,
}

impl<T> Default for TextPointerState<T> {
    fn default() -> Self {
        Self {
            drag: None,
            click: None,
        }
    }
}

impl<T: Copy + PartialEq> TextPointerState<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear both click tracking and drag state.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Target of the currently in-progress text drag, if any.
    pub fn dragging(&self) -> Option<T> {
        self.drag
    }

    /// Start a text drag on `target`.
    pub fn begin_drag(&mut self, target: T) {
        self.drag = Some(target);
    }

    /// End the current text drag.
    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    /// Record a click and return its sequence count (1, 2, or 3).
    ///
    /// Clicks on the same `target` within [`MULTI_CLICK_RADIUS`] and
    /// [`MULTI_CLICK_INTERVAL_MS`] count as a sequence.
    pub fn register_click(&mut self, target: T, point: (i32, i32)) -> u8 {
        self.register_click_at(target, point, Instant::now())
    }

    /// Like [`Self::register_click`], with an explicit timestamp for deterministic testing.
    pub fn register_click_at(&mut self, target: T, point: (i32, i32), now: Instant) -> u8 {
        let count = match self.click {
            Some(click)
                if click.target == target
                    && (click.point.0 - point.0).abs() <= MULTI_CLICK_RADIUS
                    && (click.point.1 - point.1).abs() <= MULTI_CLICK_RADIUS
                    && now.duration_since(click.at).as_millis() <= MULTI_CLICK_INTERVAL_MS =>
            {
                click.count.saturating_add(1).min(3)
            }
            _ => 1,
        };
        self.click = Some(TextClick {
            target,
            point,
            at: now,
            count,
        });
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONT_SIZE: f32 = 14.0;

    #[test]
    fn wrap_text_breaks_long_words_and_keeps_newlines() {
        let lines = text_layout::wrap_text(
            "Journals/2026/2026-12/12-19.md, MEMORY/Memory.md\nnext line",
            100.0,
            FONT_SIZE,
        );
        assert!(lines.len() > 2);
        assert_eq!(lines.last().unwrap(), "next line");
        for line in &lines {
            assert!(text_layout::approx_text_width(line, FONT_SIZE) <= 100.001);
        }
    }

    #[test]
    fn wrap_ranges_preserves_original_bytes() {
        let value = "Hello world, welcome to\nPlumark editor";
        let lines = text_layout::wrap_ranges(value, 60.0, FONT_SIZE);
        assert!(lines.len() > 2);
        let joined = lines
            .iter()
            .map(|&(start, end)| &value[start..end])
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(joined.replace('\n', ""), value.replace('\n', ""));
        for &(start, end) in &lines {
            assert!(value.is_char_boundary(start) && value.is_char_boundary(end));
            assert!(start <= end && end <= value.len());
        }
    }

    #[test]
    fn word_offsets_skip_whitespace_and_punctuation() {
        assert_eq!(prev_word_offset("hello world", 11), 6);
        assert_eq!(prev_word_offset("hello  world", 12), 7);
        assert_eq!(next_word_offset("hello world", 0), 6);
        assert_eq!(next_word_offset("hello, world", 0), 7);
    }

    #[test]
    fn selection_endpoints_are_ordered() {
        let selection = TextSelection { anchor: 8, head: 3 };
        assert_eq!(selection.start(), 3);
        assert_eq!(selection.end(), 8);
        assert!(!selection.is_empty());
    }

    #[test]
    fn pointer_state_tracks_multi_click_and_drag() {
        let start = Instant::now();
        let mut state = TextPointerState::<u32>::new();
        assert_eq!(state.register_click_at(1, (10, 20), start), 1);
        assert_eq!(
            state.register_click_at(1, (14, 23), start + std::time::Duration::from_millis(100)),
            2
        );
        assert_eq!(
            state.register_click_at(1, (12, 21), start + std::time::Duration::from_millis(200)),
            3
        );
        assert_eq!(
            state.register_click_at(1, (12, 21), start + std::time::Duration::from_millis(800)),
            1
        );
        assert_eq!(
            state.register_click_at(2, (12, 21), start + std::time::Duration::from_millis(810)),
            1
        );
        assert_eq!(
            state.register_click_at(2, (40, 21), start + std::time::Duration::from_millis(820)),
            1
        );

        state.begin_drag(7);
        assert_eq!(state.dragging(), Some(7));
        state.end_drag();
        assert_eq!(state.dragging(), None);
        state.begin_drag(8);
        state.clear();
        assert_eq!(state.dragging(), None);
        assert_eq!(
            state.register_click_at(8, (0, 0), start + std::time::Duration::from_millis(830)),
            1
        );
    }
}
