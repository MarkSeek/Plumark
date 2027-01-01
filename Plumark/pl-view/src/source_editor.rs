//! Markdown source editing and rendering: soft wrapping, line numbers, syntax highlighting, IME pre-edit, and caret.
//!
//! Long lines are wrapped into multiple visual lines by the available width; drawing, selection, hit testing, and scrolling all share one visual-line table.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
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

/// Wrapped byte ranges and per-character advances of one source line.
/// Shared across revisions so editing one line does not re-measure the rest of the document.
#[derive(Debug, Clone)]
struct LineWrap {
    text: String,
    segments: Vec<(usize, usize)>,
    metrics: Vec<VisualMetrics>,
}

impl LineWrap {
    fn push_visual(
        segments: &mut Vec<(usize, usize)>,
        metrics: &mut Vec<VisualMetrics>,
        chars: &[LineChar],
    ) {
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
        segments.push((start, end));
        metrics.push(VisualMetrics { offsets, advances });
    }

    fn measure(line: &str, max_width: f32, measurer: &mut dyn TextMeasurer) -> Self {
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
        let mut segments = Vec::new();
        let mut metrics = Vec::new();
        if chars.is_empty() {
            Self::push_visual(&mut segments, &mut metrics, &[]);
            return Self {
                text: line.to_owned(),
                segments,
                metrics,
            };
        }

        let mut start_index = 0usize;
        let mut width = 0.0f32;
        let mut last_break: Option<usize> = None;
        for (index, character) in chars.iter().enumerate() {
            if width + character.width > max_width && index > start_index {
                let break_index = last_break
                    .filter(|&position| position > start_index)
                    .unwrap_or(index);
                Self::push_visual(
                    &mut segments,
                    &mut metrics,
                    &chars[start_index..break_index],
                );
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
        Self::push_visual(&mut segments, &mut metrics, &chars[start_index..]);
        Self {
            text: line.to_owned(),
            segments,
            metrics,
        }
    }
}

/// Result of one source layout pass, shared by wrapping, selection measurement, and hit testing.
#[derive(Debug, Clone, Default)]
pub struct SourceLayout {
    pub visuals: Vec<VisualLine>,
    /// Syntax token colors for each source line; empty for lines outside fenced code blocks.
    pub line_colors: Vec<Vec<Option<Color>>>,
    line_wraps: Vec<Rc<LineWrap>>,
    /// `visual_start[i]` is the first visual index belonging to source line `i`.
    visual_start: Vec<usize>,
}

impl SourceLayout {
    fn visual_metrics(&self, visual_index: usize) -> Option<&VisualMetrics> {
        let visual = *self.visuals.get(visual_index)?;
        let local = visual_index.checked_sub(*self.visual_start.get(visual.line)?)?;
        self.line_wraps.get(visual.line)?.metrics.get(local)
    }

    /// Width of the text before a given byte offset within a visual line.
    fn prefix_width(&self, visual_index: usize, byte_end: usize) -> f32 {
        let Some(metrics) = self.visual_metrics(visual_index) else {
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
        let Some(metrics) = self.visual_metrics(visual_index) else {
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
/// Maximum number of distinct line wraps retained across edits in one document.
const LINE_WRAP_CACHE_LIMIT: usize = 20_000;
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
    gutter_width: i32,
}

/// Minimum gap between the widest line number and the first source column.
const GUTTER_GAP: i32 = 12;

/// Width of the line-number gutter for a document with `line_count` lines.
/// Scales with the widest line number so large numbers never overlap source text.
pub fn source_gutter_width(line_count: usize, measurer: &mut dyn TextMeasurer) -> i32 {
    let digits = line_count.max(1).to_string().len();
    if digits <= 2 {
        return pl_theme::SOURCE_GUTTER_WIDTH;
    }
    let widest = measurer.measure(&"9".repeat(digits), pl_theme::FONT_META, None);
    (widest.ceil() as i32 + GUTTER_GAP).max(pl_theme::SOURCE_GUTTER_WIDTH)
}

#[derive(Debug, Clone)]
struct SourceLayoutEntry {
    key: SourceLayoutKey,
    layout: Rc<SourceLayout>,
}

/// Fast 64-bit FNV-1a hash used to index cached line wraps.
fn line_hash(line: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in line.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Per-document cache of wrapped lines, keyed by line content hash and wrap width.
#[derive(Debug, Default)]
struct LineWrapStore {
    doc_index: Option<usize>,
    width_bits: u32,
    font_bits: u32,
    entries: HashMap<u64, Rc<LineWrap>>,
    order: VecDeque<u64>,
}

impl LineWrapStore {
    fn prepare(&mut self, doc_index: usize, max_width: f32, font_size: f32) {
        let width_bits = max_width.to_bits();
        let font_bits = font_size.to_bits();
        if self.doc_index == Some(doc_index)
            && self.width_bits == width_bits
            && self.font_bits == font_bits
        {
            return;
        }
        self.entries.clear();
        self.order.clear();
        self.doc_index = Some(doc_index);
        self.width_bits = width_bits;
        self.font_bits = font_bits;
    }

    fn get(&self, line: &str, hash: u64) -> Option<Rc<LineWrap>> {
        self.entries
            .get(&hash)
            .filter(|wrap| wrap.text == line)
            .map(Rc::clone)
    }

    fn insert(&mut self, hash: u64, wrap: LineWrap) -> Rc<LineWrap> {
        let shared = Rc::new(wrap);
        if let Some(previous) = self.entries.insert(hash, Rc::clone(&shared)) {
            if previous.text != shared.text {
                self.order.retain(|key| *key != hash);
                self.order.push_back(hash);
            }
        } else {
            self.order.push_back(hash);
        }
        while self.order.len() > LINE_WRAP_CACHE_LIMIT {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
        shared
    }
}

/// Cache source layout by document version and text area, reusing per-line wraps across edits.
#[derive(Debug, Default)]
pub struct SourceLayoutCache {
    entries: RefCell<Vec<SourceLayoutEntry>>,
    line_wraps: RefCell<LineWrapStore>,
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
        let gutter_width = source_gutter_width(lines.len(), measurer);
        let key = SourceLayoutKey {
            doc_index,
            revision,
            text_rect,
            gutter_width,
        };
        if let Some(layout) = self.lookup(key) {
            return layout;
        }
        let max_width = if wrap {
            text_width(text_rect, gutter_width)
        } else {
            100_000.0
        };
        let font_size = pl_theme::body_font_size();
        let mut store = self.line_wraps.borrow_mut();
        store.prepare(doc_index, max_width, font_size);
        let line_wraps: Vec<Rc<LineWrap>> = lines
            .iter()
            .map(|line| {
                let hash = line_hash(line);
                match store.get(line, hash) {
                    Some(cached) => cached,
                    None => store.insert(hash, LineWrap::measure(line, max_width, measurer)),
                }
            })
            .collect();
        drop(store);
        let layout = Rc::new(assemble_source_layout(lines, line_wraps));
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
fn text_width(text_rect: RectI, gutter_width: i32) -> f32 {
    (text_rect.width - gutter_width).max(80) as f32
}

/// Wrap source lines into visual lines by the available width, preferring to break after whitespace.
pub fn wrap_lines(
    lines: &[String],
    max_width: f32,
    measurer: &mut dyn TextMeasurer,
) -> Vec<VisualLine> {
    build_source_layout(lines, max_width, measurer).visuals
}

fn line_has_code_fence(line: &str) -> bool {
    let trimmed = line.trim_start();
    let marker = trimmed.as_bytes().first().copied();
    matches!(marker, Some(b'`' | b'~'))
        && trimmed
            .bytes()
            .take_while(|&byte| Some(byte) == marker)
            .count()
            >= 3
}

fn line_colors(lines: &[String]) -> Vec<Vec<Option<Color>>> {
    if lines.iter().any(|line| line_has_code_fence(line)) {
        source_line_colors(lines)
    } else {
        Vec::new()
    }
}

fn assemble_source_layout(lines: &[String], line_wraps: Vec<Rc<LineWrap>>) -> SourceLayout {
    let mut visuals = Vec::new();
    let mut visual_start = Vec::with_capacity(line_wraps.len() + 1);
    visual_start.push(0);
    for (line_index, wrap) in line_wraps.iter().enumerate() {
        for &(start, end) in &wrap.segments {
            visuals.push(VisualLine {
                line: line_index,
                start,
                end,
            });
        }
        visual_start.push(visuals.len());
    }
    SourceLayout {
        visuals,
        line_colors: line_colors(lines),
        line_wraps,
        visual_start,
    }
}

fn build_source_layout(
    lines: &[String],
    max_width: f32,
    measurer: &mut dyn TextMeasurer,
) -> SourceLayout {
    let wraps = lines
        .iter()
        .map(|line| Rc::new(LineWrap::measure(line, max_width, measurer)))
        .collect();
    assemble_source_layout(lines, wraps)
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

    let gutter_width = source_gutter_width(state.active_editor.lines.len(), measurer);
    let text_x = text_rect.x + gutter_width;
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
    let preedit = &state.active_editor.editor_preedit;
    let preedit_width = if preedit.is_empty() {
        0.0
    } else {
        measurer.measure(preedit, pl_theme::body_font_size(), None)
    };
    let preedit_insert = (!preedit.is_empty()).then_some((cursor_in_line, preedit_width));

    for visual_index in first_visual..last_visual {
        let visual = &visuals[visual_index];
        let baseline =
            content_top + visual_index as i32 * line_height - state.active_editor.doc_scroll_y;
        let line = &state.active_editor.lines[visual.line];
        let segment = &line[visual.start..visual.end];
        let line_offset = state.active_editor.line_start_byte(visual.line);
        let style = line_style(line);

        if visual.start == 0 && state.settings.values.show_line_numbers {
            let label = (visual.line + 1).to_string();
            let label_width = measurer.measure(&label, pl_theme::FONT_META, None).ceil() as i32;
            let number_x = (text_x - GUTTER_GAP - label_width).max(gutter_x);
            text(
                frame,
                number_x,
                baseline,
                label,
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
                let shift =
                    if visual_index == cursor_visual && offset - line_offset >= cursor_in_line {
                        preedit_width
                    } else {
                        0.0
                    };
                Some(
                    text_x as f32 + layout.prefix_width(visual_index, offset - line_offset) + shift,
                )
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
            if visual_index == cursor_visual {
                preedit_insert
            } else {
                None
            },
        );
        if visual.start == 0 {
            if let Some((prefix, color)) = style.prefix {
                let prefix_shift = if visual_index == cursor_visual && cursor_in_line == 0 {
                    preedit_width.round() as i32
                } else {
                    0
                };
                text(
                    frame,
                    text_x + prefix_shift,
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
            if !preedit.is_empty() {
                text(
                    frame,
                    text_x + advance as i32,
                    baseline,
                    preedit,
                    pl_theme::body_font_size(),
                    pl_theme::ACCENT,
                );
            }
            if focused {
                let caret_x = text_x + advance as i32 + preedit_width.round() as i32;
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
/// When `preedit_insert` is set, bytes at or after its insertion point shift right by its width
/// so composing IME text is inserted inline instead of painted over existing characters.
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
    preedit_insert: Option<(usize, f32)>,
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
        if let Some((insert, _)) = preedit_insert {
            let insert_rel = insert.saturating_sub(visual.start);
            if insert_rel > start && insert_rel < end {
                end = insert_rel;
            }
        }
        let run = &segment[start..end];
        let run_source = visual.start + start;
        let shift = match preedit_insert {
            Some((insert, width)) if run_source >= insert => width.round() as i32,
            _ => 0,
        };
        let x = text_x + layout.prefix_width(visual_index, run_source) as i32 + shift;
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
        assert_eq!(measurer.calls, after_first);
        assert!(!Rc::ptr_eq(&first, &revised));

        let mut edited = lines.clone();
        edited[0].push('x');
        let edited_layout = cache.get_or_layout(0, 3, &edited, text_rect, true, &mut measurer);
        assert_eq!(measurer.calls, after_first + "textx".len());
        assert_ne!(edited_layout.visuals[0].end, first.visuals[0].end);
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
    fn preedit_moves_caret_and_ime_anchor_past_composing_text() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.active_editor.lines = vec!["hello".to_owned()].into();
        state.set_mode(pl_core::ViewMode::Source);
        state.active_editor.cursor_col = 2;
        state.set_editor_preedit("nd".to_owned());

        let (source, _) = crate::panes(&state);
        let cache = SourceLayoutCache::new();
        let mut measurer = ApproxMeasurer;
        let mut frame = Frame::new();
        frame.begin();
        draw_source(&mut frame, source, &state, true, &cache, &mut measurer);

        let text_x = crate::editor_text_rect(source).x + pl_theme::SOURCE_GUTTER_WIDTH;
        let before = measurer.measure("he", pl_theme::body_font_size(), None);
        let composing = measurer.measure("nd", pl_theme::body_font_size(), None);
        let expected = text_x + before as i32 + composing.round() as i32;
        let caret = frame
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::CURSOR => Some(*rect),
                _ => None,
            })
            .expect("caret rect");
        assert_eq!(caret.x, expected);
        assert_eq!(frame.ime_cursor.expect("IME anchor").x, expected);
        assert!(frame.commands.iter().any(|command| matches!(
            command,
            DrawCommand::Text { text, color, .. }
                if text == "nd" && *color == pl_theme::ACCENT
        )));
    }

    #[test]
    fn preedit_inserts_inline_without_overlapping_trailing_text() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.active_editor.lines = vec!["hello".to_owned()].into();
        state.set_mode(pl_core::ViewMode::Source);
        state.active_editor.cursor_col = 2;
        state.set_editor_preedit("nd".to_owned());

        let (source, _) = crate::panes(&state);
        let cache = SourceLayoutCache::new();
        let mut measurer = ApproxMeasurer;
        let mut frame = Frame::new();
        frame.begin();
        draw_source(&mut frame, source, &state, true, &cache, &mut measurer);

        let text_x = crate::editor_text_rect(source).x + pl_theme::SOURCE_GUTTER_WIDTH;
        let before = measurer.measure("he", pl_theme::body_font_size(), None);
        let composing = measurer.measure("nd", pl_theme::body_font_size(), None);
        let at = |value: &str| {
            frame
                .commands
                .iter()
                .find_map(|command| match command {
                    DrawCommand::Text { text, x, .. } if text == value => Some(*x),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing text run {value:?}"))
        };
        assert_eq!(at("he"), text_x);
        assert_eq!(at("nd"), text_x + before as i32);
        assert_eq!(at("llo"), text_x + before as i32 + composing.round() as i32);
        let caret = frame
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::CURSOR => Some(*rect),
                _ => None,
            })
            .expect("caret rect");
        assert!(caret.x >= at("llo"));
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

    #[test]
    fn wide_line_numbers_do_not_overlap_source_text() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.active_editor.lines = vec!["hello".to_owned(); 100_000].into();
        state.set_mode(pl_core::ViewMode::Source);
        state.active_editor.doc_scroll_y = 99_990 * pl_theme::SOURCE_LINE_HEIGHT;
        let (source, _) = crate::panes(&state);
        let cache = SourceLayoutCache::new();
        let mut measurer = ApproxMeasurer;
        let mut frame = Frame::new();
        frame.begin();
        draw_source(&mut frame, source, &state, false, &cache, &mut measurer);

        let label = "100000".to_owned();
        let number_x = frame
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::Text {
                    text, x, font_size, ..
                } if text == &label && *font_size == pl_theme::FONT_META => Some(*x),
                _ => None,
            })
            .expect("six-digit line number");
        let text_x = crate::editor_text_rect(source).x
            + source_gutter_width(state.active_editor.lines.len(), &mut measurer);
        let label_width = measurer.measure(&label, pl_theme::FONT_META, None);
        assert!(number_x as f32 + label_width + 1.0 <= text_x as f32);
    }
}
