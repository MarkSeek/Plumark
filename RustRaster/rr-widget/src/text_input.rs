//! Reusable immediate-mode text input widget: style, real-glyph layout, drawing, hit testing, and key handling.
//!
//! The editing state and cursor/selection/preedit semantics live in `rr_core::text::{TextBuffer, TextInput}`;
//! this module computes measured layout once per frame and shares it between caret painting,
//! IME anchoring, selection rendering, and pointer hit testing.

use rr_core::text::text_layout::{wrap_ranges_with, wrap_text};
use rr_core::text::{TextBuffer, TextInput, TextInputLayout, TextPointerState};
use rr_core::{Color, RectI, WidgetId};
use rr_frame::Frame;
use rr_input::KeyModifiers;
use rr_style::Theme;
use rr_text::{ApproxMeasurer, TextMeasurer};

/// Layout strategy of a text input box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextInputMode {
    /// Single-line input with optional secret masking and ellipsis truncation.
    #[default]
    SingleLine,
    /// Wrapped multi-line input with vertical scrolling.
    Wrapped,
}

/// Visual configuration of a text input box.
#[derive(Debug, Clone)]
pub struct TextInputStyle {
    pub font_size: f32,
    pub line_height: i32,
    /// Horizontal and vertical padding inside `rect`.
    pub padding: i32,
    pub radius: i32,
    pub mode: TextInputMode,
    /// Replace characters with bullets (for secrets).
    pub secret: bool,
    pub placeholder: Option<String>,
    /// Optional background fill; when `None`, the caller draws the panel.
    pub fill: Option<Color>,
    /// Optional 1px border drawn around `fill`.
    pub border: Option<Color>,
    pub text_color: Color,
    pub selection_color: Color,
    pub selection_text_color: Color,
    pub caret_color: Color,
    pub placeholder_color: Color,
    /// Baseline offset from the top of each visual line; defaults to `(line_height + font_size) / 2`.
    pub baseline_offset: Option<i32>,
    /// Extra width reserved on the left (e.g. a search icon).
    pub left_inset: i32,
    /// Extra width reserved on the right.
    pub right_inset: i32,
}

impl TextInputStyle {
    /// Style defaults derived from an engine theme; application layers override colors/fonts as needed.
    pub fn from_theme(
        theme: &Theme,
        font_size: f32,
        line_height: i32,
        mode: TextInputMode,
    ) -> Self {
        let tokens = theme.tokens;
        Self {
            font_size,
            line_height,
            padding: tokens.padding.round() as i32,
            radius: tokens.radius,
            mode,
            secret: false,
            placeholder: None,
            fill: Some(tokens.surface),
            border: Some(tokens.border),
            text_color: tokens.text,
            selection_color: tokens.accent.with_alpha(90),
            selection_text_color: tokens.text,
            caret_color: tokens.accent,
            placeholder_color: tokens.text_muted,
            baseline_offset: None,
            left_inset: 0,
            right_inset: 0,
        }
    }

    /// Available text width inside `rect`.
    pub fn text_width(&self, rect: RectI) -> f32 {
        (rect.width - self.padding * 2 - self.left_inset - self.right_inset).max(1) as f32
    }

    fn line_baseline_offset(&self) -> i32 {
        self.baseline_offset
            .unwrap_or(((self.line_height as f32 + self.font_size) / 2.0).round() as i32)
    }

    /// Vertical band of the glyph ink, caret, selection highlight, and IME anchor for a visual line.
    ///
    /// UI/CJK glyph ink spans roughly `[baseline - 0.85em, baseline + 0.15em]`, so the band is
    /// centered at `baseline - 0.35em` with a small padding. Deriving all three from the same
    /// band keeps the text vertically centered in its highlight regardless of `baseline_offset`.
    pub fn text_band(&self, line_top: i32) -> (i32, i32) {
        let baseline = line_top + self.line_baseline_offset();
        let height = (self.font_size * 1.25).round().max(1.0) as i32;
        let center = baseline - (self.font_size * 0.35).round() as i32;
        (center - height / 2, height)
    }
}

/// Apply an editing key to any [`TextBuffer`]; returns `true` when the key was consumed.
///
/// Overlay-specific keys (list navigation, Enter to send, Tab, Escape) should be handled by the
/// application before calling this helper.
pub fn handle_text_key(
    buffer: &mut dyn TextBuffer,
    key: &str,
    text: Option<&str>,
    modifiers: KeyModifiers,
    multiline: bool,
) -> bool {
    let cmd = modifiers.control || modifiers.meta;
    let extend = modifiers.shift;
    match key {
        "a" | "A" if cmd => {
            buffer.select_all();
            true
        }
        "Backspace" => {
            if cmd {
                buffer.delete_word(false);
            } else {
                buffer.backspace();
            }
            true
        }
        "Delete" => {
            if cmd {
                buffer.delete_word(true);
            } else {
                buffer.delete_forward();
            }
            true
        }
        "ArrowLeft" => {
            if cmd {
                buffer.move_cursor_word(-1, extend);
            } else {
                buffer.move_cursor(-1, extend);
            }
            true
        }
        "ArrowRight" => {
            if cmd {
                buffer.move_cursor_word(1, extend);
            } else {
                buffer.move_cursor(1, extend);
            }
            true
        }
        "Home" => {
            if cmd {
                buffer.move_cursor_document(false, extend);
            } else {
                buffer.move_cursor_edge(false, extend);
            }
            true
        }
        "End" => {
            if cmd {
                buffer.move_cursor_document(true, extend);
            } else {
                buffer.move_cursor_edge(true, extend);
            }
            true
        }
        "Enter" | "NumpadEnter" if multiline && !cmd => {
            buffer.insert_text("\n");
            true
        }
        _ => {
            if cmd {
                false
            } else if let Some(value) = text {
                buffer.insert_text(value);
                true
            } else {
                false
            }
        }
    }
}

/// Draw a caret and register the IME candidate anchor at the same position.
pub fn caret_with_ime(
    frame: &mut Frame,
    x: i32,
    top: i32,
    bottom: i32,
    ime_height: i32,
    color: Color,
) {
    frame.line(x, top, x, bottom, 1, color);
    frame.set_ime_cursor(RectI::new(x, top, 1, ime_height.max(1)));
}

/// Draw a caret line without setting the IME anchor.
pub fn caret(frame: &mut Frame, x: i32, top: i32, bottom: i32, color: Color) {
    frame.line(x, top, x, bottom, 1, color);
}

/// Compute the displayed text, real glyph advances, wrap/truncation, selection coordinates, and caret.
pub fn layout_text_input(
    input: &TextInput,
    style: &TextInputStyle,
    rect: RectI,
    measurer: &mut dyn TextMeasurer,
) -> TextInputLayout {
    let previous_scroll = input.layout.with(|layout| layout.scroll_y);
    let max_width = style.text_width(rect);
    let display = input.displayed_text();
    let mut layout = match style.mode {
        TextInputMode::Wrapped => layout_wrapped(input, &display, style, max_width, measurer),
        TextInputMode::SingleLine => layout_single_line(input, style, max_width, measurer),
    };
    layout.viewport_height = rect.height.max(1);
    layout.content_height = (layout.lines.len() as i32 * style.line_height).max(style.line_height);
    let max_scroll = (layout.content_height - layout.viewport_height).max(0);
    let caret_top = layout.caret_line as i32 * style.line_height;
    let mut scroll = previous_scroll.clamp(0, max_scroll);
    if caret_top < scroll {
        scroll = caret_top;
    } else if caret_top + style.line_height > scroll + layout.viewport_height {
        scroll = caret_top + style.line_height - layout.viewport_height;
    }
    layout.scroll_y = scroll.clamp(0, max_scroll);
    layout
}

fn layout_wrapped(
    input: &TextInput,
    display: &str,
    style: &TextInputStyle,
    max_width: f32,
    measurer: &mut dyn TextMeasurer,
) -> TextInputLayout {
    let lines = wrap_ranges_with(display, max_width, style.font_size, |text, size| {
        measurer.measure(text, size, None)
    });
    let mut advances = Vec::with_capacity(display.len() + 1);
    let mut offsets = Vec::with_capacity(display.len() + 1);
    advances.push(0.0);
    let mut width = 0.0f32;
    for (index, character) in display.char_indices() {
        width += measurer.measure(&character.to_string(), style.font_size, None);
        let committed = input.display_offset_to_text(index);
        for _ in 0..character.len_utf8() {
            advances.push(width);
            offsets.push(committed);
        }
    }
    offsets.push(input.text.len());
    let caret_visible =
        rr_core::text::clamp_char_boundary(display, input.text_offset_to_display(input.cursor));
    let caret_line = lines
        .iter()
        .position(|&(start, end)| caret_visible >= start && caret_visible <= end)
        .unwrap_or(0);
    TextInputLayout {
        lines,
        advances,
        visible: display.to_owned(),
        offsets,
        caret: caret_visible,
        caret_line,
        ..TextInputLayout::default()
    }
}

fn layout_single_line(
    input: &TextInput,
    style: &TextInputStyle,
    max_width: f32,
    measurer: &mut dyn TextMeasurer,
) -> TextInputLayout {
    let text = &input.text;
    let cursor = rr_core::text::clamp_char_boundary(text, input.cursor);
    // (visible char, committed byte offset, measured advance)
    let mut chars: Vec<(char, usize, f32)> = Vec::new();
    let mut caret_char = 0usize;
    for (index, character) in text.char_indices() {
        if index == cursor {
            caret_char = chars.len();
        }
        let advance = measurer.measure(&character.to_string(), style.font_size, None);
        chars.push((character, index, advance));
    }
    if cursor == text.len() {
        caret_char = chars.len();
    }
    for character in input.preedit.chars() {
        let advance = measurer.measure(&character.to_string(), style.font_size, None);
        chars.insert(caret_char, (character, cursor, advance));
        caret_char += 1;
    }
    if style.secret {
        let bullet = measurer.measure("•", style.font_size, None);
        for (character, _, advance) in &mut chars {
            *character = '•';
            *advance = bullet;
        }
    }

    let ellipsis = measurer.measure("…", style.font_size, None);
    let mut keep = chars.len();
    let mut total = 0.0f32;
    for (index, (_, _, advance)) in chars.iter().enumerate() {
        let reserve = if index + 1 < chars.len() {
            ellipsis
        } else {
            0.0
        };
        if total + advance + reserve > max_width {
            keep = index;
            break;
        }
        total += advance;
    }
    let truncated = keep < chars.len();

    let mut visible = String::new();
    let mut offsets = Vec::with_capacity(keep + 2);
    let mut advances = Vec::with_capacity(keep + 2);
    advances.push(0.0);
    total = 0.0;
    for (character, text_offset, advance) in chars.iter().take(keep) {
        visible.push(*character);
        total += advance;
        for _ in 0..character.len_utf8() {
            offsets.push(*text_offset);
            advances.push(total);
        }
    }
    if truncated {
        visible.push('…');
        total += ellipsis;
        for _ in 0..'…'.len_utf8() {
            offsets.push(chars[keep].1);
            advances.push(total);
        }
        caret_char = caret_char.min(keep);
        offsets.push(chars[keep].1);
    } else {
        offsets.push(text.len());
    }
    let caret = visible
        .char_indices()
        .nth(caret_char)
        .map(|(index, _)| index)
        .unwrap_or(visible.len());
    TextInputLayout {
        lines: vec![(0, visible.len())],
        advances,
        visible,
        offsets,
        caret,
        caret_line: 0,
        ..TextInputLayout::default()
    }
}

/// Optional shell and leading icon drawn around a shared [`TextInput`].
#[derive(Debug, Clone, Copy)]
pub struct OutlinedInputStyle {
    pub radius: i32,
    pub fill: Color,
    /// When `None`, only the fill is painted (no 1px border).
    pub border: Option<Color>,
    /// Leading icon offset from the input rect's top-left corner.
    pub leading_offset: (i32, i32),
    pub leading_color: Color,
}

/// Draw an outlined input shell, optional leading icon, and the shared text input in hit order.
pub fn outlined_text_input(
    frame: &mut Frame,
    input: &TextInput,
    id: WidgetId,
    rect: RectI,
    style: &TextInputStyle,
    focused: bool,
    measurer: &mut dyn TextMeasurer,
    shell: Option<&OutlinedInputStyle>,
    leading: Option<&dyn Fn(&mut Frame, i32, i32, Color)>,
) {
    if let Some(shell) = shell {
        match shell.border {
            Some(border) => {
                crate::outlined_panel(frame, rect, shell.radius, shell.fill, border);
            }
            None => frame.round_rect(rect, shell.radius, shell.fill),
        }
        if let Some(icon) = leading {
            icon(
                frame,
                rect.x + shell.leading_offset.0,
                rect.y + shell.leading_offset.1,
                shell.leading_color,
            );
        }
    }
    draw_text_input(frame, input, id, rect, style, focused, measurer);
}

/// Draw a text input box and store its measured layout on `input` for subsequent event handling.
pub fn draw_text_input(
    frame: &mut Frame,
    input: &TextInput,
    id: WidgetId,
    rect: RectI,
    style: &TextInputStyle,
    focused: bool,
    measurer: &mut dyn TextMeasurer,
) {
    let layout = layout_text_input(input, style, rect, measurer);
    input.layout.set(layout.clone());
    paint_text_input(frame, input, id, rect, style, focused, &layout);
}

/// Paint a text input from a precomputed layout, registering its hit region and IME anchor.
///
/// Uses the cached layout when available, falling back to approximate measurement before the
/// first draw pass. Callers with a real shaper can compute the layout via [`layout_text_input`].
pub fn paint_text_input(
    frame: &mut Frame,
    input: &TextInput,
    id: WidgetId,
    rect: RectI,
    style: &TextInputStyle,
    focused: bool,
    layout: &TextInputLayout,
) {
    frame.hit_rect(id, rect);

    if let Some(border) = style.border {
        frame.round_rect(rect, style.radius, border);
        if let Some(fill) = style.fill {
            frame.round_rect(
                RectI::new(
                    rect.x + 1,
                    rect.y + 1,
                    rect.width.saturating_sub(2),
                    rect.height.saturating_sub(2),
                ),
                (style.radius - 1).max(0),
                fill,
            );
        }
    } else if let Some(fill) = style.fill {
        frame.round_rect(rect, style.radius, fill);
    }

    let text_x = rect.x + style.padding + style.left_inset;
    let text_y = rect.y + style.padding;
    frame.push_clip(rect);
    if layout.visible.is_empty() {
        if let Some(placeholder) = &style.placeholder {
            frame.text(
                text_x,
                text_y + style.line_baseline_offset(),
                placeholder.as_str(),
                style.font_size,
                style.placeholder_color,
                None,
            );
        }
        if focused {
            let (band_top, band_height) = style.text_band(text_y);
            caret_with_ime(
                frame,
                text_x,
                band_top,
                band_top + band_height,
                band_height,
                style.caret_color,
            );
        }
    } else {
        let selection = input.selection_range().map(|(start, end)| {
            (
                layout.visible_offset_for(start),
                layout.visible_offset_for(end),
            )
        });
        for (index, &(start, end)) in layout.lines.iter().enumerate() {
            let line_top = text_y + index as i32 * style.line_height - layout.scroll_y;
            if line_top + style.line_height < rect.y || line_top > rect.bottom() {
                continue;
            }
            let baseline = line_top + style.line_baseline_offset();
            let line_base = layout.advances.get(start).copied().unwrap_or(0.0);
            let (band_top, band_height) = style.text_band(line_top);
            if let Some((sel_start, sel_end)) = selection {
                let from = start.max(sel_start).min(end);
                let to = sel_end.min(end).max(from);
                if to > from {
                    let left = text_x
                        + (layout.advances.get(from).copied().unwrap_or(0.0) - line_base) as i32;
                    let width = (layout.advances.get(to).copied().unwrap_or(0.0)
                        - layout.advances.get(from).copied().unwrap_or(0.0))
                    .max(1.0) as i32;
                    frame.rect(
                        RectI::new(left, band_top, width, band_height),
                        style.selection_color,
                    );
                }
            }
            frame.text(
                text_x,
                baseline,
                &layout.visible[start..end],
                style.font_size,
                style.text_color,
                None,
            );
            if let Some((sel_start, sel_end)) = selection {
                let from = start.max(sel_start).min(end);
                let to = sel_end.min(end).max(from);
                if to > from {
                    let left = text_x
                        + (layout.advances.get(from).copied().unwrap_or(0.0) - line_base) as i32;
                    frame.text(
                        left,
                        baseline,
                        &layout.visible[from..to],
                        style.font_size,
                        style.selection_text_color,
                        None,
                    );
                }
            }
            if focused && index == layout.caret_line {
                let caret_visible = layout.caret.clamp(start, end);
                let caret_x = text_x
                    + (layout.advances.get(caret_visible).copied().unwrap_or(0.0) - line_base)
                        as i32;
                caret_with_ime(
                    frame,
                    caret_x,
                    band_top,
                    band_top + band_height,
                    band_height,
                    style.caret_color,
                );
            }
        }
    }
    frame.pop_clip();
}

/// Translate a pointer position inside `rect` to a committed byte offset using the cached layout.
pub fn hit_text_input(
    input: &TextInput,
    style: &TextInputStyle,
    rect: RectI,
    point: (i32, i32),
) -> usize {
    let layout = input.layout.get();
    if layout.lines.is_empty() {
        return rr_core::text::clamp_char_boundary(&input.text, input.cursor);
    }
    let text_x = rect.x + style.padding + style.left_inset;
    let text_y = rect.y + style.padding;
    let rel_y = point.1 - text_y + layout.scroll_y;
    let line_index = (rel_y / style.line_height).clamp(0, layout.lines.len() as i32 - 1) as usize;
    let rel_x = (point.0 - text_x).clamp(0, style.text_width(rect) as i32) as f32;
    let visible = layout.offset_at_x(line_index, rel_x);
    let committed = layout.committed_at(visible);
    rr_core::text::clamp_char_boundary(&input.text, committed)
}

/// Translate a pointer position to a byte offset, using the draw-time cached layout or
/// measuring on demand when no layout has been computed yet (pre-draw or test paths).
pub fn hit_text_input_or_measure(
    input: &TextInput,
    style: &TextInputStyle,
    rect: RectI,
    point: (i32, i32),
    measurer: &mut dyn TextMeasurer,
) -> usize {
    let copy = input.clone();
    if copy.layout.with(|layout| layout.lines.is_empty()) {
        let layout = layout_text_input(&copy, style, rect, measurer);
        copy.layout.set(layout);
    }
    hit_text_input(&copy, style, rect, point)
}

/// Estimate the width of `text` without a font measurer, used only before the first draw pass.
pub fn approx_text_width(text: &str, font_size: f32) -> f32 {
    rr_core::text::text_layout::approx_text_width(text, font_size)
}

/// Estimate wrapping using approximate widths, used only before the first draw pass.
pub fn approx_wrap_text(text: &str, max_width: f32, font_size: f32) -> Vec<String> {
    wrap_text(text, max_width, font_size)
}

/// Fallback measurer for callers without a shaper (tests and pre-layout event paths).
pub fn approx_measurer() -> ApproxMeasurer {
    ApproxMeasurer
}

/// Clipboard bridge supplied by the application, keeping the engine free of platform dependencies.
pub trait TextClipboard {
    fn write_text(&self, text: &str) -> bool;
    fn read_text(&self) -> Option<String>;
}

/// Apply Ctrl/Cmd+C/X/V to any [`TextBuffer`] using the supplied clipboard bridge.
///
/// Ctrl/Cmd+A is handled by [`handle_text_key`]; overlay-specific keys should be handled by
/// the application before calling this helper.
pub fn handle_text_clipboard_key(
    buffer: &mut dyn TextBuffer,
    key: &str,
    modifiers: KeyModifiers,
    clipboard: &dyn TextClipboard,
) -> bool {
    if !(modifiers.control || modifiers.meta) {
        return false;
    }
    match key.to_ascii_lowercase().as_str() {
        "c" => {
            if let Some((start, end)) = buffer.selection_range() {
                let text = buffer.text();
                if let Some(piece) = text.get(start..end) {
                    if !piece.is_empty() {
                        clipboard.write_text(piece);
                    }
                }
            }
            true
        }
        "x" => {
            if let Some((start, end)) = buffer.selection_range() {
                let text = buffer.text();
                if let Some(piece) = text.get(start..end) {
                    if clipboard.write_text(piece) {
                        buffer.backspace();
                    }
                }
            }
            true
        }
        "v" => {
            if let Some(value) = clipboard.read_text() {
                buffer.insert_text(&value);
            }
            true
        }
        _ => false,
    }
}

/// Apply a multi-click sequence to a text buffer at a known byte offset.
///
/// Double-click selects the word around `offset`, triple-click selects all text, and
/// other clicks place or extend the caret.
pub fn apply_text_click(buffer: &mut dyn TextBuffer, click_count: u8, offset: usize, extend: bool) {
    match click_count {
        2 => {
            let (start, end) = buffer.word_range_at(offset);
            buffer.select_range(start, end);
        }
        3 => buffer.select_all(),
        _ => buffer.set_cursor(offset, extend),
    }
}

/// Handle a pointer down on a shared [`TextInput`]: hit test, multi-click selection,
/// drag state tracking, and caret placement.
///
/// `point` must be in the same coordinate space as `rect`; consecutive clicks are counted
/// in that space. Returns the resolved click count.
pub fn handle_text_pointer_down<T: Copy + PartialEq>(
    input: &mut TextInput,
    pointer: &mut TextPointerState<T>,
    target: T,
    style: &TextInputStyle,
    rect: RectI,
    point: (i32, i32),
    modifiers: KeyModifiers,
    measurer: &mut dyn TextMeasurer,
) -> u8 {
    let offset = hit_text_input_or_measure(input, style, rect, point, measurer);
    let click_count = pointer.register_click(target, point);
    apply_text_click(input, click_count, offset, modifiers.shift);
    pointer.begin_drag(target);
    click_count
}

/// Extend a shared [`TextInput`] selection while dragging at `point`.
pub fn update_text_drag(
    input: &mut TextInput,
    style: &TextInputStyle,
    rect: RectI,
    point: (i32, i32),
    measurer: &mut dyn TextMeasurer,
) {
    let offset = hit_text_input_or_measure(input, style, rect, point, measurer);
    input.set_cursor(offset, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(mode: TextInputMode) -> TextInputStyle {
        TextInputStyle {
            font_size: 14.0,
            line_height: 20,
            padding: 0,
            radius: 0,
            mode,
            secret: false,
            placeholder: None,
            fill: None,
            border: None,
            text_color: Color::WHITE,
            selection_color: Color::rgba(0, 0, 255, 90),
            selection_text_color: Color::WHITE,
            caret_color: Color::WHITE,
            placeholder_color: Color::WHITE,
            baseline_offset: None,
            left_inset: 0,
            right_inset: 0,
        }
    }

    #[test]
    fn edits_respect_utf8_boundaries_and_selection() {
        let mut input = TextInput::new("é€");
        input.set_cursor(2, false);
        assert_eq!(input.cursor, 2);
        input.insert_text("A");
        assert_eq!(input.text, "éA€");
        input.backspace();
        assert_eq!(input.text, "é€");
        input.select_all();
        input.insert_text("x");
        assert_eq!(input.text, "x");
    }

    #[test]
    fn shift_selection_keeps_anchor_and_collapses() {
        let mut input = TextInput::new("hello world");
        input.set_cursor(0, false);
        for _ in 0..5 {
            input.move_cursor(1, true);
        }
        assert_eq!(input.selection_range(), Some((0, 5)));
        input.move_cursor(1, false);
        assert_eq!(input.selection, None);
        assert_eq!(input.cursor, 5);
    }

    #[test]
    fn double_click_word_range_matches_buffer() {
        let input = TextInput::new("hello world");
        assert_eq!(input.word_range_at(7), (6, 11));
    }

    #[test]
    fn preedit_display_and_offset_mapping_are_symmetric() {
        let mut input = TextInput::new("abcd");
        input.set_cursor(2, false);
        input.set_preedit("X".to_owned());
        assert_eq!(input.displayed_text(), "abXcd");
        assert_eq!(input.text_offset_to_display(3), 4);
        assert_eq!(input.display_offset_to_text(3), 2);
        assert_eq!(input.display_offset_to_text(4), 3);
        input.commit_preedit("X");
        assert_eq!(input.text, "abXcd");
        assert!(input.preedit.is_empty());

        // Multi-byte preedit: display offsets are UTF-8 byte offsets in the displayed string.
        let mut input = TextInput::new("abcd");
        input.set_cursor(2, false);
        input.set_preedit("€".to_owned());
        assert_eq!(input.displayed_text(), "ab€cd");
        assert_eq!(input.text_offset_to_display(3), 6);
        assert_eq!(input.display_offset_to_text(5), 2);
        assert_eq!(input.display_offset_to_text(6), 3);
    }

    #[test]
    fn single_line_layout_masks_secret_and_truncates_with_ellipsis() {
        let input = TextInput::new("abcdefghij");
        let mut style = style(TextInputMode::SingleLine);
        style.secret = true;
        let layout = layout_text_input(
            &input,
            &style,
            RectI::new(0, 0, 40, 20),
            &mut ApproxMeasurer,
        );
        assert!(layout.visible.ends_with('…'));
        assert!(layout
            .visible
            .chars()
            .all(|character| character == '•' || character == '…'));
        assert_eq!(layout.offsets.len(), layout.visible.len() + 1);
        assert_eq!(layout.advances.len(), layout.visible.len() + 1);
        assert_eq!(layout.committed_at(layout.caret), 1);
    }

    #[test]
    fn wrapped_layout_hit_test_uses_cached_real_advances() {
        let mut input = TextInput::new("abcdefghijklmnopqrstuvwxyz");
        input.set_cursor(0, false);
        let style = style(TextInputMode::Wrapped);
        let rect = RectI::new(0, 0, 60, 40);
        let layout = layout_text_input(&input, &style, rect, &mut ApproxMeasurer);
        assert!(layout.lines.len() > 1);
        input.layout.set(layout);
        let start = hit_text_input(&input, &style, rect, (0, 0));
        assert_eq!(start, 0);
        let second_line = hit_text_input(&input, &style, rect, (0, 20));
        assert_eq!(
            second_line,
            input.layout.with(|l| l.committed_at(l.lines[1].0))
        );
        input.set_cursor(0, false);
        input.move_cursor_vertical(1, false);
        assert_eq!(input.cursor, second_line);
    }

    #[test]
    fn draw_registers_hit_and_ime_anchor() {
        let input = TextInput::new("hello");
        let mut frame = Frame::new();
        frame.begin();
        draw_text_input(
            &mut frame,
            &input,
            WidgetId::new(1),
            RectI::new(10, 20, 100, 24),
            &style(TextInputMode::SingleLine),
            true,
            &mut ApproxMeasurer,
        );
        assert!(frame.hits.hit_test(20, 30).is_some());
        assert!(frame.ime_cursor.is_some());
    }

    #[test]
    fn empty_focused_input_draws_caret_and_ime_anchor() {
        let input = TextInput::default();
        let mut style = style(TextInputMode::SingleLine);
        style.placeholder = Some("Search".to_owned());
        let rect = RectI::new(10, 20, 100, 24);
        let mut frame = Frame::new();
        frame.begin();
        draw_text_input(
            &mut frame,
            &input,
            WidgetId::new(1),
            rect,
            &style,
            true,
            &mut ApproxMeasurer,
        );
        let caret = frame
            .commands
            .iter()
            .find_map(|command| match command {
                rr_frame::DrawCommand::Line {
                    x0,
                    y0,
                    x1,
                    y1,
                    color,
                    ..
                } if *color == style.caret_color => Some((*x0, *y0, *x1, *y1)),
                _ => None,
            })
            .expect("caret line on empty focused input");
        let (band_top, band_height) = style.text_band(rect.y + style.padding);
        assert_eq!(caret.0, rect.x + style.padding + style.left_inset);
        assert_eq!(caret.1, band_top);
        assert_eq!(caret.2, caret.0);
        assert_eq!(caret.3, band_top + band_height);
        assert_eq!(
            frame.ime_cursor,
            Some(RectI::new(caret.0, band_top, 1, band_height))
        );
    }

    #[test]
    fn selection_highlight_centers_on_glyph_ink_for_any_baseline() {
        for baseline_offset in [15, 16, 17, 18, 19] {
            let mut input = TextInput::new("测试一下文字底色");
            input.select_all();
            let mut style = style(TextInputMode::SingleLine);
            style.font_size = 14.0;
            style.baseline_offset = Some(baseline_offset);
            let rect = RectI::new(0, 0, 200, 28);
            let mut frame = Frame::new();
            frame.begin();
            draw_text_input(
                &mut frame,
                &input,
                WidgetId::new(1),
                rect,
                &style,
                true,
                &mut ApproxMeasurer,
            );
            let selection = frame
                .commands
                .iter()
                .find_map(|command| match command {
                    rr_frame::DrawCommand::FillRect { rect, color }
                        if *color == style.selection_color =>
                    {
                        Some(*rect)
                    }
                    _ => None,
                })
                .expect("selection highlight rect");
            let text_command = frame
                .commands
                .iter()
                .find_map(|command| match command {
                    rr_frame::DrawCommand::Text { baseline_y, .. } => Some(*baseline_y),
                    _ => None,
                })
                .expect("text baseline");
            let ink_center = text_command - (style.font_size * 0.35).round() as i32;
            assert_eq!(
                selection.y + selection.height / 2,
                ink_center,
                "selection must be centered on the glyph ink for baseline_offset={baseline_offset}"
            );
            let ime = frame.ime_cursor.expect("IME anchor");
            assert_eq!(ime.y, selection.y);
            assert_eq!(ime.height, selection.height);
        }
    }

    #[test]
    fn shared_clipboard_keys_copy_cut_and_paste() {
        use std::cell::RefCell;

        struct TestClipboard(RefCell<Option<String>>);
        impl TextClipboard for TestClipboard {
            fn write_text(&self, text: &str) -> bool {
                *self.0.borrow_mut() = Some(text.to_owned());
                true
            }
            fn read_text(&self) -> Option<String> {
                self.0.borrow().clone()
            }
        }

        let clipboard = TestClipboard(RefCell::new(None));
        let mut input = TextInput::new("hello world");
        let cmd = KeyModifiers {
            control: true,
            ..KeyModifiers::default()
        };
        input.select_range(0, 5);
        assert!(handle_text_clipboard_key(&mut input, "c", cmd, &clipboard));
        assert_eq!(clipboard.read_text().as_deref(), Some("hello"));
        assert_eq!(input.text, "hello world");

        assert!(handle_text_clipboard_key(&mut input, "x", cmd, &clipboard));
        assert_eq!(input.text, " world");
        assert_eq!(clipboard.read_text().as_deref(), Some("hello"));

        input.set_cursor(0, false);
        assert!(handle_text_clipboard_key(&mut input, "v", cmd, &clipboard));
        assert_eq!(input.text, "hello world");
        assert!(!handle_text_clipboard_key(
            &mut input,
            "v",
            KeyModifiers::default(),
            &clipboard
        ));
    }

    #[test]
    fn shared_pointer_down_selects_words_and_drags() {
        let mut input = TextInput::new("hello world");
        let mut pointer = TextPointerState::new();
        let style = style(TextInputMode::SingleLine);
        let rect = RectI::new(0, 0, 200, 20);
        let mut measurer = ApproxMeasurer;

        let first = handle_text_pointer_down(
            &mut input,
            &mut pointer,
            1u32,
            &style,
            rect,
            (8, 10),
            KeyModifiers::default(),
            &mut measurer,
        );
        assert_eq!(first, 1);
        assert_eq!(pointer.dragging(), Some(1));
        update_text_drag(&mut input, &style, rect, (40, 10), &mut measurer);
        assert!(input.selection_range().is_some());

        pointer.end_drag();
        input.clear_selection();
        let second = handle_text_pointer_down(
            &mut input,
            &mut pointer,
            1u32,
            &style,
            rect,
            (8, 10),
            KeyModifiers::default(),
            &mut measurer,
        );
        assert_eq!(second, 2);
        assert_eq!(input.selection_range(), Some((0, 5)));

        pointer.end_drag();
        let third = handle_text_pointer_down(
            &mut input,
            &mut pointer,
            1u32,
            &style,
            rect,
            (8, 10),
            KeyModifiers::default(),
            &mut measurer,
        );
        assert_eq!(third, 3);
        assert_eq!(input.selection_range(), Some((0, 11)));
    }
}
