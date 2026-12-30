//! Markdown source editing and rendering: soft wrapping, line numbers, syntax highlighting, IME pre-edit, and caret.
//!
//! Long lines are wrapped into multiple visual lines by the available width; drawing, selection, hit testing, and scrolling all share one visual-line table.

use std::cell::RefCell;
use std::rc::Rc;

use pl_core::{scrollbar_geometry, AppState};
use pl_highlight::source_line_colors;
use rr_core::{Color, RectI};
use rr_frame::Frame;

use pl_ui::primitives::{text, STANDARD_SCROLLBAR};
use rr_text::TextMeasurer;
use rr_widget::{caret_with_ime, draw_scrollbar, paint_line_highlights, HighlightRange};

/// A visual line produced by wrapping a source line, recording its byte range within the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisualLine {
    /// Source line index.
    pub line: usize,
    /// Starting byte offset within the line.
    pub start: usize,
    /// Ending byte offset within the line.
    pub end: usize,
}

#[derive(Debug, Clone, Copy)]
struct LineChar {
    start: usize,
    end: usize,
    width: f32,
    whitespace: bool,
}

#[derive(Debug, Clone)]
struct VisualMetrics {
    offsets: Vec<usize>,
    advances: Vec<f32>,
}

/// Result of one source layout pass, shared by wrapping, selection measurement, and hit testing.
#[derive(Debug, Clone, Default)]
pub struct SourceLayout {
    pub visuals: Vec<VisualLine>,
    /// Syntax token colors for each source line; empty for lines outside fenced code blocks.
    pub line_colors: Vec<Vec<Option<Color>>>,
    metrics: Vec<VisualMetrics>,
}

impl SourceLayout {
    fn push_visual(&mut self, line: usize, chars: &[LineChar]) {
        let start = chars.first().map_or(0, |character| character.start);
        let end = chars.last().map_or(0, |character| character.end);
        let mut offsets = Vec::with_capacity(chars.len() + 1);
        let mut advances = Vec::with_capacity(chars.len() + 1);
        offsets.push(start);
        advances.push(0.0);
        let mut width = 0.0f32;
        for character in chars {
            width += character.width;
            offsets.push(character.end);
            advances.push(width);
        }
        self.visuals.push(VisualLine { line, start, end });
        self.metrics.push(VisualMetrics { offsets, advances });
    }

    /// Width of the text before a given byte offset within a visual line.
    fn prefix_width(&self, visual_index: usize, byte_end: usize) -> f32 {
        let Some(metrics) = self.metrics.get(visual_index) else {
            return 0.0;
        };
        let position = metrics
            .offsets
            .iter()
            .take_while(|&&offset| offset <= byte_end)
            .count();
        metrics.advances[position.saturating_sub(1)]
    }

    /// Byte offset corresponding to a horizontal coordinate within a visual line, using cached glyph advances to decide character midpoints.
    pub(crate) fn offset_at_x(&self, visual_index: usize, relative_x: f32) -> usize {
        let Some(metrics) = self.metrics.get(visual_index) else {
            return 0;
        };
        let mut offset = metrics.offsets[0];
        for index in 1..metrics.offsets.len() {
            let start_advance = metrics.advances[index - 1];
            let width = metrics.advances[index] - start_advance;
            if relative_x < start_advance + width * 0.5 {
                break;
            }
            offset = metrics.offsets[index];
        }
        offset
    }

    fn content_height(&self) -> i32 {
        self.visuals.len() as i32 * pl_theme::SOURCE_LINE_HEIGHT + pl_theme::SOURCE_TOP_PADDING
    }
}

const SOURCE_CACHE_LIMIT: usize = 6;
/// Upper and lower glyph bounds relative to the baseline; scaled with the font size to cover the full glyph.
const SOURCE_ASCENT: i32 = 16;
const SOURCE_DESCENT: i32 = 4;

/// `(top, height)` of the band shared by the caret and the text background (selection and search highlights).
fn text_band(baseline: i32) -> (i32, i32) {
    let top = baseline - SOURCE_ASCENT - pl_theme::SELECTION_PADDING_Y;
    let height = SOURCE_ASCENT + SOURCE_DESCENT + pl_theme::SELECTION_PADDING_Y * 2;
    (top, height)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SourceLayoutKey {
    doc_index: usize,
    revision: u64,
    text_rect: RectI,
}

#[derive(Debug, Clone)]
struct SourceLayoutEntry {
    key: SourceLayoutKey,
    layout: Rc<SourceLayout>,
}

/// Cache source layout by document version and text area, avoiding repeated text measurement during drag selection.
#[derive(Debug, Default)]
pub struct SourceLayoutCache {
    entries: RefCell<Vec<SourceLayoutEntry>>,
}

impl SourceLayoutCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_or_layout(
        &self,
        doc_index: usize,
        revision: u64,
        lines: &[String],
        text_rect: RectI,
        wrap: bool,
        measurer: &mut dyn TextMeasurer,
    ) -> Rc<SourceLayout> {
        let key = SourceLayoutKey {
            doc_index,
            revision,
            text_rect,
        };
        if let Some(layout) = self.lookup(key) {
            return layout;
        }
        let max_width = if wrap {
            text_width(text_rect)
        } else {
            100_000.0
        };
        let layout = Rc::new(build_source_layout(lines, max_width, measurer));
        self.store(SourceLayoutEntry {
            key,
            layout: Rc::clone(&layout),
        });
        layout
    }

    fn lookup(&self, key: SourceLayoutKey) -> Option<Rc<SourceLayout>> {
        let mut entries = self.entries.borrow_mut();
        let index = entries.iter().position(|entry| entry.key == key)?;
        let entry = entries.remove(index);
        entries.push(entry.clone());
        Some(entry.layout)
    }

    fn store(&self, entry: SourceLayoutEntry) {
        let mut entries = self.entries.borrow_mut();
        if let Some(index) = entries.iter().position(|cached| cached.key == entry.key) {
            entries.remove(index);
        }
        entries.push(entry);
        while entries.len() > SOURCE_CACHE_LIMIT {
            entries.remove(0);
        }
    }
}

/// Available width for body text: the text area width minus the line-number gutter.
fn text_width(text_rect: RectI) -> f32 {
    (text_rect.width - pl_theme::SOURCE_GUTTER_WIDTH).max(80) as f32
}

/// Wrap source lines into visual lines by the available width, preferring to break after whitespace.
pub fn wrap_lines(
    lines: &[String],
    max_width: f32,
    measurer: &mut dyn TextMeasurer,
) -> Vec<VisualLine> {
    build_source_layout(lines, max_width, measurer).visuals
}

fn build_source_layout(
    lines: &[String],
    max_width: f32,
    measurer: &mut dyn TextMeasurer,
) -> SourceLayout {
    let mut result = SourceLayout::default();
    result.line_colors = source_line_colors(lines);
    for (line_index, line) in lines.iter().enumerate() {
        let chars: Vec<LineChar> = line
            .char_indices()
            .map(|(offset, character)| {
                let end = offset + character.len_utf8();
                LineChar {
                    start: offset,
                    end,
                    width: measurer.measure(&line[offset..end], pl_theme::body_font_size(), None),
                    whitespace: character == ' ' || character == '\t',
                }
            })
            .collect();
        if chars.is_empty() {
            result.push_visual(line_index, &[]);
            continue;
        }

        let mut start_index = 0usize;
        let mut width = 0.0f32;
        let mut last_break: Option<usize> = None;
        for (index, character) in chars.iter().enumerate() {
            if width + character.width > max_width && index > start_index {
                let break_index = last_break
                    .filter(|&position| position > start_index)
                    .unwrap_or(index);
                result.push_visual(line_index, &chars[start_index..break_index]);
                start_index = break_index;
                width = chars[start_index..=index]
                    .iter()
                    .map(|item| item.width)
                    .sum();
                last_break = None;
            } else {
                width += character.width;
            }
            if character.whitespace {
                last_break = Some(index + 1);
            }
        }
        result.push_visual(line_index, &chars[start_index..]);
    }
    result
}

/// Visual line containing the caret byte offset; a wrap point belongs to the following visual line.
pub fn cursor_visual_index(visuals: &[VisualLine], line: usize, byte_in_line: usize) -> usize {
    let mut fallback = 0usize;
    for (index, visual) in visuals.iter().enumerate() {
        if visual.line < line {
            fallback = index;
            continue;
        }
        if visual.line == line {
            fallback = index;
            if byte_in_line <= visual.end {
                return index;
            }
            continue;
        }
        break;
    }
    fallback
}

/// Height of the wrapped source content.
pub fn source_content_height(
    state: &AppState,
    rect: RectI,
    cache: &SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
) -> i32 {
    cache
        .get_or_layout(
            state.active_doc_key,
            state.active_editor.doc_revision,
            &state.active_editor.lines,
            crate::editor_text_rect(rect),
            state.settings.values.word_wrap,
            measurer,
        )
        .content_height()
}

/// Maximum source scroll offset, computed from the actual visible height and the wrapped content height.
pub fn source_max_scroll(
    state: &AppState,
    rect: RectI,
    cache: &SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
) -> i32 {
    (source_content_height(state, rect, cache, measurer) - rect.height).max(0)
}

/// Ensure the source caret stays inside the visible pane, accounting for soft-wrapped visual lines.
/// Returns whether the scroll offset changed.
pub fn ensure_source_cursor_visible(
    state: &mut AppState,
    cache: &SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
) -> bool {
    let (source, _) = crate::panes(state);
    if source.height <= 0 {
        return false;
    }
    let text_rect = crate::editor_text_rect(source);
    let layout = cache.get_or_layout(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &state.active_editor.lines,
        text_rect,
        state.settings.values.word_wrap,
        measurer,
    );
    let cursor_byte = state.byte_from_line_col(
        state.active_editor.cursor_line,
        state.active_editor.cursor_col,
    );
    let line_start = state.byte_from_line_col(state.active_editor.cursor_line, 0);
    let visual = cursor_visual_index(
        &layout.visuals,
        state.active_editor.cursor_line,
        cursor_byte - line_start,
    );
    let baseline = pl_theme::SOURCE_TOP_PADDING + visual as i32 * pl_theme::SOURCE_LINE_HEIGHT;
    let margin = 4;
    let top = baseline - SOURCE_ASCENT - margin;
    let bottom = baseline + SOURCE_DESCENT + margin;
    let max_scroll = source_max_scroll(state, source, cache, measurer);
    let next =
        rr_core::ensure_visible(top, bottom, state.active_editor.doc_scroll_y, source.height)
            .clamp(0, max_scroll);
    if next == state.active_editor.doc_scroll_y {
        return false;
    }
    state.active_editor.doc_scroll_y = next;
    true
}

/// Draw the source editing area; `rect` is the content region below the tab bar.
pub fn draw_source(
    frame: &mut Frame,
    rect: RectI,
    state: &AppState,
    focused: bool,
    cache: &SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
) {
    let content_top = rect.y + pl_theme::SOURCE_TOP_PADDING;
    let text_rect = crate::editor_text_rect(rect);
    let layout = cache.get_or_layout(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &state.active_editor.lines,
        text_rect,
        state.settings.values.word_wrap,
        measurer,
    );
    frame.push_clip(text_rect);

    let text_x = text_rect.x + pl_theme::SOURCE_GUTTER_WIDTH;
    let gutter_x = text_rect.x;
    let line_height = pl_theme::SOURCE_LINE_HEIGHT;
    let visuals = &layout.visuals;
    let first_visual = (state.active_editor.doc_scroll_y.max(0) / line_height) as usize;
    let visible_lines = text_rect.height / line_height + 2;
    let last_visual = (first_visual + visible_lines as usize).min(visuals.len());
    let selection = state.selection_range();
    let search_matches = state.search_matches_in_active_doc();
    let blank_selection_width = measurer
        .measure(" ", pl_theme::body_font_size(), None)
        .max(1.0);

    let cursor_byte = state.byte_from_line_col(
        state.active_editor.cursor_line,
        state.active_editor.cursor_col,
    );
    let cursor_in_line = cursor_byte.saturating_sub(
        state
            .active_editor
            .line_start_byte(state.active_editor.cursor_line),
    );
    let cursor_visual =
        cursor_visual_index(&visuals, state.active_editor.cursor_line, cursor_in_line);

    for visual_index in first_visual..last_visual {
        let visual = &visuals[visual_index];
        let baseline =
            content_top + visual_index as i32 * line_height - state.active_editor.doc_scroll_y;
        let line = &state.active_editor.lines[visual.line];
        let segment = &line[visual.start..visual.end];
        let line_offset = state.active_editor.line_start_byte(visual.line);
        let style = line_style(line);

        if visual.start == 0 && state.settings.values.show_line_numbers {
            text(
                frame,
                gutter_x,
                baseline,
                (visual.line + 1).to_string(),
                pl_theme::FONT_META,
                if visual.line == state.active_editor.cursor_line {
                    pl_theme::ACCENT
                } else {
                    pl_theme::TEXT_FAINT
                },
            );
        }

        // Draw search-hit backgrounds first; the selection drawn afterwards covers the current hit to highlight the jump target.
        let seg_start = line_offset + visual.start;
        let seg_end = line_offset + visual.end;
        let mut ranges: Vec<HighlightRange> = search_matches
            .iter()
            .map(|&(start, end)| HighlightRange {
                start,
                end,
                color: pl_theme::SEARCH_HIGHLIGHT,
            })
            .collect();
        if let Some((start, end)) = selection {
            ranges.push(HighlightRange {
                start,
                end,
                color: pl_theme::SELECTION_DIM,
            });
        }
        let (hl_start, hl_end) = if segment.is_empty() {
            // Empty lines have no glyph width, but a visible selection block must still be drawn for the adjacent newline bytes.
            if visual.line + 1 < state.active_editor.lines.len() {
                (line_offset, line_offset + 1)
            } else if line_offset > 0 {
                (line_offset - 1, line_offset)
            } else {
                (line_offset, line_offset)
            }
        } else {
            (seg_start, seg_end)
        };
        let x_at = |offset: usize| {
            if segment.is_empty() {
                (hl_start..=hl_end)
                    .contains(&offset)
                    .then_some(text_x as f32)
            } else if offset >= seg_start && offset <= seg_end {
                Some(text_x as f32 + layout.prefix_width(visual_index, offset - line_offset))
            } else {
                None
            }
        };
        let (band_top, band_height) = text_band(baseline);
        paint_line_highlights(
            frame,
            hl_start,
            hl_end,
            &ranges,
            x_at,
            band_top,
            band_height,
            blank_selection_width,
        );

        let token_colors = layout
            .line_colors
            .get(visual.line)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        draw_source_segment(
            frame,
            &layout,
            visual_index,
            visual,
            text_x,
            baseline,
            segment,
            style.base,
            token_colors,
        );
        if visual.start == 0 {
            if let Some((prefix, color)) = style.prefix {
                text(
                    frame,
                    text_x,
                    baseline,
                    prefix,
                    pl_theme::body_font_size(),
                    color,
                );
            }
        }

        if visual_index == cursor_visual {
            let before_end = cursor_in_line.min(visual.end);
            let advance = layout.prefix_width(cursor_visual, before_end);
            if !state.active_editor.editor_preedit.is_empty() {
                text(
                    frame,
                    text_x + advance as i32,
                    baseline,
                    &state.active_editor.editor_preedit,
                    pl_theme::body_font_size(),
                    pl_theme::ACCENT,
                );
            }
            if focused {
                let caret_x = text_x + advance as i32;
                caret_with_ime(
                    frame,
                    caret_x,
                    band_top,
                    band_top + band_height,
                    band_height,
                    pl_theme::CURSOR,
                );
            }
        }
    }

    frame.pop_clip();

    let content_height = visuals.len() as i32 * line_height + pl_theme::SOURCE_TOP_PADDING;
    let geometry = scrollbar_geometry(
        rect.y,
        rect.height,
        content_height,
        state.active_editor.doc_scroll_y,
    );
    if geometry.max_scroll <= 0 {
        return;
    }
    draw_scrollbar(frame, rect.right() - 6, geometry, &STANDARD_SCROLLBAR);
}

/// Split the text of a visual line by token color; uncolored bytes keep the line's base color.
fn draw_source_segment(
    frame: &mut Frame,
    layout: &SourceLayout,
    visual_index: usize,
    visual: &VisualLine,
    text_x: i32,
    baseline: i32,
    segment: &str,
    base_color: Color,
    colors: &[Option<Color>],
) {
    let font = pl_theme::body_font_size();
    let mut start = 0;
    while start < segment.len() {
        let color = colors.get(start).copied().flatten();
        let mut end = start + 1;
        while end < segment.len() && segment.is_char_boundary(end) {
            if colors.get(end).copied().flatten() != color {
                break;
            }
            end += 1;
        }
        while end < segment.len() && !segment.is_char_boundary(end) {
            end += 1;
        }
        let run = &segment[start..end];
        let x = text_x + layout.prefix_width(visual_index, visual.start + start) as i32;
        text(frame, x, baseline, run, font, color.unwrap_or(base_color));
        start = end;
    }
}

/// Base color of a single line and optional prefix highlight.
struct LineStyle {
    base: Color,
    prefix: Option<(&'static str, Color)>,
}

fn line_style(line: &str) -> LineStyle {
    if line == "---" {
        return LineStyle {
            base: pl_theme::TOKEN_HEADING,
            prefix: None,
        };
    }
    for (prefix, color) in [
        ("### ", pl_theme::TOKEN_HEADING),
        ("## ", pl_theme::TOKEN_HEADING),
        ("# ", pl_theme::TOKEN_HEADING),
        ("> ", pl_theme::TOKEN_QUOTE),
        ("- ", pl_theme::ACCENT),
    ] {
        if line.starts_with(prefix) {
            return LineStyle {
                base: pl_theme::TEXT,
                prefix: Some((prefix, color)),
            };
        }
    }
    LineStyle {
        base: pl_theme::TEXT_SECONDARY,
        prefix: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rr_core::FontId;
    use rr_frame::DrawCommand;
    use rr_text::ApproxMeasurer;

    #[derive(Default)]
    struct CountingMeasurer {
        calls: usize,
    }

    impl TextMeasurer for CountingMeasurer {
        fn measure(&mut self, text: &str, font_size: f32, font_id: Option<FontId>) -> f32 {
            self.calls += 1;
            ApproxMeasurer.measure(text, font_size, font_id)
        }
    }

    #[test]
    fn long_line_is_wrapped_into_visual_lines() {
        let lines = vec!["abcdefghij".to_owned()];
        let mut measurer = ApproxMeasurer;
        let visuals = wrap_lines(&lines, 40.0, &mut measurer);
        assert!(visuals.len() > 1);
        assert_eq!(visuals.first().unwrap().line, 0);
        assert_eq!(visuals.first().unwrap().start, 0);
        assert_eq!(visuals.last().unwrap().end, lines[0].len());
    }

    #[test]
    fn short_line_stays_one_visual_line() {
        let lines = vec!["short".to_owned(), String::new()];
        let mut measurer = ApproxMeasurer;
        let visuals = wrap_lines(&lines, 400.0, &mut measurer);
        assert_eq!(visuals.len(), 2);
        assert_eq!(
            visuals[0],
            VisualLine {
                line: 0,
                start: 0,
                end: 5
            }
        );
        assert_eq!(
            visuals[1],
            VisualLine {
                line: 1,
                start: 0,
                end: 0
            }
        );
    }

    #[test]
    fn source_layout_cache_reuses_measurement_for_same_key() {
        let lines = vec!["text".to_owned()];
        let cache = SourceLayoutCache::new();
        let text_rect = RectI::new(0, 0, 600, 400);
        let mut measurer = CountingMeasurer::default();

        let first = cache.get_or_layout(0, 1, &lines, text_rect, true, &mut measurer);
        let after_first = measurer.calls;
        assert!(after_first > 0);

        let second = cache.get_or_layout(0, 1, &lines, text_rect, true, &mut measurer);
        assert_eq!(measurer.calls, after_first);
        assert!(Rc::ptr_eq(&first, &second));

        let revised = cache.get_or_layout(0, 2, &lines, text_rect, true, &mut measurer);
        assert!(measurer.calls > after_first);
        assert!(!Rc::ptr_eq(&first, &revised));
    }

    #[test]
    fn selection_rect_uses_line_relative_advances() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.active_editor.lines = vec!["first".to_owned(), "0123456789".to_owned()].into();
        state.set_mode(pl_core::ViewMode::Source);
        let start = state.byte_from_line_col(1, 2);
        let end = state.byte_from_line_col(1, 5);
        state.select_document_range(start, end);

        let (source, _) = crate::panes(&state);
        let cache = SourceLayoutCache::new();
        let mut measurer = ApproxMeasurer;
        let mut frame = Frame::new();
        frame.begin();
        draw_source(&mut frame, source, &state, false, &cache, &mut measurer);

        let selection_rects: Vec<RectI> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::SELECTION_DIM => {
                    Some(*rect)
                }
                _ => None,
            })
            .collect();
        assert_eq!(selection_rects.len(), 1);

        let text_x = crate::editor_text_rect(source).x + pl_theme::SOURCE_GUTTER_WIDTH;
        let before = measurer.measure("01", pl_theme::body_font_size(), None);
        let selected = measurer.measure("234", pl_theme::body_font_size(), None);
        assert_eq!(selection_rects[0].x, text_x + before as i32);
        assert_eq!(selection_rects[0].width, selected as i32);
        assert_eq!(
            selection_rects[0].y,
            source.y + pl_theme::SOURCE_TOP_PADDING + pl_theme::SOURCE_LINE_HEIGHT
                - SOURCE_ASCENT
                - pl_theme::SELECTION_PADDING_Y
        );
        assert_eq!(
            selection_rects[0].height,
            SOURCE_ASCENT + SOURCE_DESCENT + pl_theme::SELECTION_PADDING_Y * 2
        );
    }

    #[test]
    fn caret_height_matches_selection_background() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.active_editor.lines = vec!["first".to_owned(), "second".to_owned()].into();
        state.set_mode(pl_core::ViewMode::Source);
        let start = state.byte_from_line_col(1, 1);
        state.select_document_range(start, start + 3);

        let (source, _) = crate::panes(&state);
        let cache = SourceLayoutCache::new();
        let mut measurer = ApproxMeasurer;
        let mut frame = Frame::new();
        frame.begin();
        draw_source(&mut frame, source, &state, true, &cache, &mut measurer);

        let background = frame
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::SELECTION_DIM => {
                    Some(*rect)
                }
                _ => None,
            })
            .expect("selection background");
        let caret = frame
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::CURSOR => Some(*rect),
                _ => None,
            })
            .expect("caret rect");
        assert_eq!((caret.y, caret.height), (background.y, background.height));
        let ime = frame.ime_cursor.expect("IME anchor");
        assert_eq!(ime.y, background.y);
        assert_eq!(ime.height, background.height);
    }

    #[test]
    fn empty_line_selection_draws_visible_rect() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.active_editor.lines =
            vec!["first".to_owned(), String::new(), "last".to_owned()].into();
        state.set_mode(pl_core::ViewMode::Source);
        let blank = state.byte_from_line_col(1, 0);
        state.select_document_range(blank, blank + 1);
        let (source, _) = crate::panes(&state);
        let cache = SourceLayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let mut frame = Frame::new();
        frame.begin();
        draw_source(&mut frame, source, &state, false, &cache, &mut measurer);

        let selection_rects: Vec<_> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::SELECTION_DIM => {
                    Some(*rect)
                }
                _ => None,
            })
            .collect();
        assert_eq!(selection_rects.len(), 1);
        assert_eq!(
            selection_rects[0].x,
            crate::editor_text_rect(source).x + pl_theme::SOURCE_GUTTER_WIDTH
        );
        assert!(selection_rects[0].width >= 1);
        assert_eq!(
            selection_rects[0].y,
            source.y + pl_theme::SOURCE_TOP_PADDING + pl_theme::SOURCE_LINE_HEIGHT
                - SOURCE_ASCENT
                - pl_theme::SELECTION_PADDING_Y
        );
    }

    #[test]
    fn trailing_empty_line_selection_draws_visible_rect() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.active_editor.lines = vec!["first".to_owned(), String::new()].into();
        state.set_mode(pl_core::ViewMode::Source);
        let blank = state.byte_from_line_col(1, 0);
        state.select_document_range(blank - 1, blank);
        let (source, _) = crate::panes(&state);
        let cache = SourceLayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let mut frame = Frame::new();
        frame.begin();
        draw_source(&mut frame, source, &state, false, &cache, &mut measurer);

        let selection_rects: Vec<_> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::SELECTION_DIM => {
                    Some(*rect)
                }
                _ => None,
            })
            .collect();
        assert_eq!(selection_rects.len(), 1);
        assert!(selection_rects[0].width >= 1);
        assert_eq!(
            selection_rects[0].y,
            source.y + pl_theme::SOURCE_TOP_PADDING + pl_theme::SOURCE_LINE_HEIGHT
                - SOURCE_ASCENT
                - pl_theme::SELECTION_PADDING_Y
        );
    }

    #[test]
    fn thematic_break_stays_literal_text_in_source() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.active_editor.lines = vec!["---".to_owned()].into();
        state.set_mode(pl_core::ViewMode::Source);
        let (source, _) = crate::panes(&state);
        let cache = SourceLayoutCache::new();
        let mut measurer = ApproxMeasurer;
        let mut frame = Frame::new();
        frame.begin();
        draw_source(&mut frame, source, &state, false, &cache, &mut measurer);

        assert!(frame.commands.iter().any(|command| matches!(
            command,
            DrawCommand::Text { text, color, .. }
                if text == "---" && *color == pl_theme::TOKEN_HEADING
        )));
        assert!(!frame
            .commands
            .iter()
            .any(|command| matches!(command, DrawCommand::Line { .. })));
    }

    #[test]
    fn fenced_code_is_colored_in_source_mode() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.active_editor.lines = vec![
            "```rust".to_owned(),
            "fn main() {}".to_owned(),
            "```".to_owned(),
        ]
        .into();
        state.set_mode(pl_core::ViewMode::Source);
        let (source, _) = crate::panes(&state);
        let cache = SourceLayoutCache::new();
        let mut measurer = ApproxMeasurer;
        let mut frame = Frame::new();
        frame.begin();
        draw_source(&mut frame, source, &state, false, &cache, &mut measurer);

        let keyword = frame.commands.iter().find_map(|command| match command {
            DrawCommand::Text { text, color, .. } if text == "fn" => Some(*color),
            _ => None,
        });
        assert!(
            keyword.is_some_and(|color| color != pl_theme::TEXT_SECONDARY),
            "keywords inside fences should use syntax color"
        );
    }
}
