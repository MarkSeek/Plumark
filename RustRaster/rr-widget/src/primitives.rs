//! Shared immediate-mode drawing primitives: text, separators, panels, scrollbars, carets,
//! width-constrained ellipsis, and range highlights.
//!
//! All functions take plain geometry, colors, and frame references so both the engine examples
//! and the application layer can reuse them without introducing reverse dependencies.

use rr_core::{Color, RectI};
use rr_frame::Frame;
use rr_text::TextMeasurer;

use crate::approx_text_width;

/// Draw a line of text at `baseline_y`.
pub fn text(
    frame: &mut Frame,
    x: i32,
    baseline_y: i32,
    value: impl Into<String>,
    font_size: f32,
    color: Color,
) {
    frame.text(x, baseline_y, value, font_size, color, None);
}

/// Color a line of text segment by segment using approximate widths, returning the cumulative width.
pub fn rich_text(
    frame: &mut Frame,
    x: i32,
    baseline_y: i32,
    segments: &[(&str, Color)],
    font_size: f32,
) -> i32 {
    rich_text_with(frame, x, baseline_y, segments, font_size, |value| {
        approx_text_width(value, font_size)
    })
}

/// Color a line of text segment by segment using a real [`TextMeasurer`] for advances,
/// so adjacent highlighted and plain segments neither overlap nor leave gaps.
pub fn rich_text_measured(
    frame: &mut Frame,
    x: i32,
    baseline_y: i32,
    segments: &[(&str, Color)],
    font_size: f32,
    measurer: &mut dyn TextMeasurer,
) -> i32 {
    rich_text_with(frame, x, baseline_y, segments, font_size, |value| {
        measurer.measure(value, font_size, None)
    })
}

fn rich_text_with(
    frame: &mut Frame,
    x: i32,
    baseline_y: i32,
    segments: &[(&str, Color)],
    font_size: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> i32 {
    let mut advance: f32 = 0.0;
    for (value, color) in segments {
        text(
            frame,
            x + advance.round() as i32,
            baseline_y,
            *value,
            font_size,
            *color,
        );
        advance += measure(value);
    }
    advance.round() as i32
}

pub fn hline(frame: &mut Frame, x: i32, y: i32, width: i32, color: Color) {
    if width > 0 {
        frame.line(x, y, x + width, y, 1, color);
    }
}

pub fn vline(frame: &mut Frame, x: i32, y: i32, height: i32, color: Color) {
    if height > 0 {
        frame.line(x, y, x, y + height, 1, color);
    }
}

pub fn panel(frame: &mut Frame, rect: RectI, color: Color, radius: i32) {
    frame.round_rect(rect, radius, color);
}

/// Rounded panel with a 1px stroke: draw the outer frame first, then fill the inset area.
pub fn outlined_panel(frame: &mut Frame, rect: RectI, radius: i32, fill: Color, stroke: Color) {
    if rect.width < 2 || rect.height < 2 {
        frame.round_rect(rect, radius, fill);
        return;
    }
    frame.round_rect(rect, radius, stroke);
    frame.round_rect(
        RectI::new(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2),
        (radius - 1).max(0),
        fill,
    );
}

pub fn dot(frame: &mut Frame, x: i32, y: i32, diameter: i32, color: Color) {
    frame.round_rect(RectI::new(x, y, diameter, diameter), diameter / 2, color);
}

/// Static scrollbar: track and thumb at the top.
pub fn scrollbar(
    frame: &mut Frame,
    x: i32,
    y: i32,
    height: i32,
    thumb_y: i32,
    thumb_height: i32,
    track: Color,
    thumb: Color,
) {
    frame.rect(RectI::new(x, y, 4, height), track);
    frame.round_rect(RectI::new(x - 1, thumb_y, 6, thumb_height), 3, thumb);
}

/// Thin scrollbar for lists where the scrollbar should be visually subdued.
pub fn thin_scrollbar(
    frame: &mut Frame,
    x: i32,
    y: i32,
    height: i32,
    thumb_y: i32,
    thumb_height: i32,
    track: Color,
    thumb: Color,
) {
    frame.rect(RectI::new(x, y, 2, height), track);
    frame.round_rect(RectI::new(x - 1, thumb_y, 3, thumb_height), 1, thumb);
}

/// Text insertion caret, drawn as a 1px-wide rect over `[top, bottom)` to match text backgrounds.
pub fn caret(frame: &mut Frame, x: i32, top: i32, bottom: i32, color: Color) {
    frame.rect(RectI::new(x, top, 1, (bottom - top).max(1)), color);
}

/// Baseline that vertically centers a font's line box inside `[y, y + height)`.
pub fn centered_baseline(y: i32, height: i32, font_size: f32) -> i32 {
    y + ((height as f32 + font_size) / 2.0).round() as i32
}

/// Baseline that centers the visible glyph ink around `center_y`.
pub fn ink_baseline(center_y: i32, font_size: f32) -> i32 {
    center_y + (font_size * 0.36).round() as i32
}

/// Left edge that horizontally centers `value` inside `[x, x + width)`.
pub fn centered_text_x(x: i32, width: i32, value: &str, font_size: f32) -> i32 {
    x + (width - approx_text_width(value, font_size) as i32) / 2
}

/// Ellipsize `value` to `max_width` using approximate glyph widths, reserving room for `'…'`.
///
/// Returns `value` unchanged when it already fits; otherwise returns the longest prefix that fits
/// together with `'…'`.
pub fn ellipsize_text(value: &str, max_width: f32, font_size: f32) -> String {
    ellipsize_text_with(value, max_width, |text| approx_text_width(text, font_size))
}

/// Ellipsize `value` using a real [`TextMeasurer`] instead of approximate widths.
pub fn ellipsize_text_measured(
    value: &str,
    max_width: f32,
    font_size: f32,
    measurer: &mut dyn TextMeasurer,
) -> String {
    ellipsize_text_with(value, max_width, |text| {
        measurer.measure(text, font_size, None)
    })
}

fn ellipsize_text_with(
    value: &str,
    max_width: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> String {
    if value.is_empty() {
        return String::new();
    }
    let ellipsis = measure("…");
    if measure(value) <= max_width {
        return value.to_owned();
    }
    let mut fitted = String::new();
    for character in value.chars() {
        let mut candidate = fitted.clone();
        candidate.push(character);
        if measure(&candidate) + ellipsis > max_width {
            break;
        }
        fitted = candidate;
    }
    fitted.push('…');
    fitted
}

/// Vertical band of glyph ink centered on `baseline`, shared by selection highlights and IME anchors.
pub fn text_band_for_baseline(font_size: f32, baseline: i32) -> (i32, i32) {
    let height = (font_size * 1.25).round().max(1.0) as i32;
    let center = baseline - (font_size * 0.35).round() as i32;
    (center - height / 2, height)
}

/// `(top, bottom)` offsets from baseline for a caret whose ascent/descent scale with `font_size`.
///
/// `rr-widget::text_input` uses `(0.85, 0.15)`; other editors can pass their own factors while
/// still sharing [`caret_with_ime`](crate::caret_with_ime).
pub fn caret_bounds(font_size: f32, ascent_factor: f32, descent_factor: f32) -> (i32, i32) {
    let ascent = (font_size * ascent_factor).round().max(1.0) as i32;
    let descent = (font_size * descent_factor).round().max(1.0) as i32;
    (-ascent, descent)
}

/// Horizontal metric of a text span within a visual line, with source byte offsets.
#[derive(Debug, Clone, Copy)]
pub struct HighlightSpan {
    pub x: f32,
    pub width: f32,
    pub start: usize,
    pub end: usize,
}

/// A source range to highlight with `color`.
#[derive(Debug, Clone, Copy)]
pub struct HighlightRange {
    pub start: usize,
    pub end: usize,
    pub color: Color,
}

/// Paint one or more overlapping highlight ranges over measured spans of a visual line.
///
/// `y` and `height` describe the vertical band of the line. Zero-width spans (empty lines or
/// collapsed anchors) are painted with `empty_width` when a range covers them. Adjacent covered
/// spans are coalesced into one rectangle with shared rounded edges, so per-glyph rounding cannot
/// leave hairline gaps inside a contiguous selection or search highlight.
pub fn paint_highlight_spans(
    frame: &mut Frame,
    spans: &[HighlightSpan],
    ranges: &[HighlightRange],
    y: i32,
    height: i32,
    empty_width: f32,
) {
    for range in ranges {
        if range.end <= range.start {
            continue;
        }
        let mut run: Option<(f32, f32)> = None;
        for span in spans {
            let from = span.start.max(range.start);
            let to = span.end.min(range.end);
            if to < from {
                continue;
            }
            let (left, right) = if span.end > span.start && span.width > 0.0 {
                let span_len = (span.end - span.start) as f32;
                let x0 = span.x + span.width * ((from - span.start) as f32 / span_len);
                let x1 = span.x + span.width * ((to - span.start) as f32 / span_len);
                (x0, x1.max(x0 + 1.0))
            } else {
                (span.x, span.x + empty_width.max(1.0))
            };
            match run {
                Some((run_left, run_right)) if left <= run_right + 0.5 => {
                    run = Some((run_left, run_right.max(right)));
                }
                Some((run_left, run_right)) => {
                    paint_highlight_run(frame, run_left, run_right, y, height, range.color);
                    run = Some((left, right));
                }
                None => run = Some((left, right)),
            }
        }
        if let Some((run_left, run_right)) = run {
            paint_highlight_run(frame, run_left, run_right, y, height, range.color);
        }
    }
}

/// Emit one integer-aligned rectangle for a coalesced highlight run.
fn paint_highlight_run(
    frame: &mut Frame,
    left: f32,
    right: f32,
    y: i32,
    height: i32,
    color: Color,
) {
    let x = left.round() as i32;
    let width = ((right.round() as i32) - x).max(1);
    frame.rect(RectI::new(x, y, width, height), color);
}

/// Paint one coalesced highlight rectangle per range intersecting `[line_start, line_end)`.
///
/// `x_at` maps a byte offset to its horizontal pixel position; returning `None` excludes the
/// offset from the line. Zero-width lines use `empty_width` so empty-line selections stay visible.
pub fn paint_line_highlights(
    frame: &mut Frame,
    line_start: usize,
    line_end: usize,
    ranges: &[HighlightRange],
    x_at: impl Fn(usize) -> Option<f32>,
    y: i32,
    height: i32,
    empty_width: f32,
) {
    for range in ranges {
        let from = line_start.max(range.start);
        let to = line_end.min(range.end);
        if to <= from {
            continue;
        }
        let Some(x1) = x_at(from) else {
            continue;
        };
        let x2 = x_at(to).unwrap_or(x1);
        let width = if x2 > x1 {
            (x2 - x1).max(1.0)
        } else {
            empty_width.max(1.0)
        };
        frame.rect(RectI::new(x1 as i32, y, width as i32, height), range.color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipsize_preserves_fitting_text_and_reserves_ellipsis() {
        assert_eq!(ellipsize_text("short", 100.0, 14.0), "short");
        assert_eq!(ellipsize_text("abcdefghij", 40.0, 14.0), "abc…");
        assert_eq!(ellipsize_text("测试文本", 30.0, 14.0), "测…");
        assert_eq!(ellipsize_text("", 10.0, 14.0), "");
    }

    #[test]
    fn ellipsize_measured_uses_real_advances() {
        struct Wide;
        impl TextMeasurer for Wide {
            fn measure(&mut self, text: &str, _: f32, _: Option<rr_core::FontId>) -> f32 {
                text.chars().count() as f32 * 10.0
            }
        }
        assert_eq!(
            ellipsize_text_measured("abcdef", 39.0, 14.0, &mut Wide),
            "ab…"
        );
        assert_eq!(
            ellipsize_text_measured("abcd", 40.0, 14.0, &mut Wide),
            "abcd"
        );
    }

    #[test]
    fn rich_text_measured_positions_segments_by_real_advances() {
        struct Wide;
        impl TextMeasurer for Wide {
            fn measure(&mut self, text: &str, _: f32, _: Option<rr_core::FontId>) -> f32 {
                text.chars().count() as f32 * 10.0
            }
        }
        let mut frame = Frame::new();
        frame.begin();
        let width = rich_text_measured(
            &mut frame,
            10,
            20,
            &[("Markdow", Color::rgb(0, 0, 255)), ("n", Color::WHITE)],
            14.0,
            &mut Wide,
        );
        assert_eq!(width, 80);
        let positions: Vec<i32> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                rr_frame::DrawCommand::Text { x, .. } => Some(*x),
                _ => None,
            })
            .collect();
        assert_eq!(positions, vec![10, 80]);
    }

    #[test]
    fn outlined_panel_draws_outer_then_inset_and_registers_no_hit() {
        let mut frame = Frame::new();
        frame.begin();
        outlined_panel(
            &mut frame,
            RectI::new(5, 6, 20, 10),
            4,
            Color::WHITE,
            Color::BLACK,
        );
        assert!(frame.hits.regions().is_empty());
        assert_eq!(frame.commands.len(), 2);
    }

    #[test]
    fn highlight_spans_map_partial_ranges_and_empty_lines() {
        let mut frame = Frame::new();
        frame.begin();
        let spans = [HighlightSpan {
            x: 10.0,
            width: 40.0,
            start: 0,
            end: 4,
        }];
        paint_highlight_spans(
            &mut frame,
            &spans,
            &[HighlightRange {
                start: 1,
                end: 3,
                color: Color::rgba(0, 0, 255, 90),
            }],
            20,
            10,
            4.0,
        );
        assert_eq!(frame.commands.len(), 1);
        let rr_frame::DrawCommand::FillRect { rect, .. } = frame.commands[0] else {
            panic!("expected highlight rect");
        };
        assert_eq!(rect, RectI::new(20, 20, 20, 10));

        frame.begin();
        paint_highlight_spans(
            &mut frame,
            &[HighlightSpan {
                x: 3.0,
                width: 0.0,
                start: 0,
                end: 0,
            }],
            &[HighlightRange {
                start: 0,
                end: 1,
                color: Color::WHITE,
            }],
            0,
            8,
            4.0,
        );
        assert_eq!(frame.commands.len(), 1);
    }

    #[test]
    fn adjacent_glyph_spans_coalesce_without_hairline_gaps() {
        let mut frame = Frame::new();
        frame.begin();
        let advance = 7.4f32;
        let spans: Vec<HighlightSpan> = (0..5)
            .map(|index| HighlightSpan {
                x: 10.0 + index as f32 * advance,
                width: advance,
                start: index,
                end: index + 1,
            })
            .collect();
        paint_highlight_spans(
            &mut frame,
            &spans,
            &[HighlightRange {
                start: 0,
                end: 5,
                color: Color::rgba(0, 0, 255, 90),
            }],
            20,
            10,
            0.0,
        );
        assert_eq!(frame.commands.len(), 1);
        let rr_frame::DrawCommand::FillRect { rect, .. } = frame.commands[0] else {
            panic!("expected one coalesced highlight rect");
        };
        assert_eq!(rect, RectI::new(10, 20, 37, 10));
    }

    #[test]
    fn caret_and_baseline_helpers_match_centered_layout() {
        assert_eq!(centered_baseline(10, 20, 14.0), 27);
        assert_eq!(ink_baseline(20, 14.0), 25);
        assert_eq!(centered_text_x(10, 40, "ab", 10.0), 24);
        assert_eq!(caret_bounds(20.0, 0.92, 0.16), (-18, 3));
        let mut frame = Frame::new();
        frame.begin();
        caret(&mut frame, 5, 10, 20, Color::WHITE);
        assert!(matches!(
            frame.commands[0],
            rr_frame::DrawCommand::FillRect { .. }
        ));
        assert!(frame.hits.hit_test(5, 15).is_none());
    }
}
