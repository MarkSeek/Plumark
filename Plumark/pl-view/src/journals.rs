//! pl-view::journals — Day-grouped rendering of the Journals virtual page and hit-to-Markdown edit translation.
//!
//! Each date's body goes through the same WYSIWYG layout as a single file; the active date's editing state is projected into
//! AppState's shared source, so keyboard input, IME, undo, and Markdown shortcuts are all reused directly.

use std::rc::Rc;

use pl_core::{ids, scrollbar_geometry, AppState};
use pl_markdown::MarkdownCache;
use pl_ui::primitives::{approx_text_width, hline, text};
use rr_core::RectI;
use rr_frame::Frame;
use rr_text::TextMeasurer;
use rr_widget::{draw_scrollbar, ScrollbarStyle};

use crate::wysiwyg::{self, LayoutCache};

const HEADER_TOP_PADDING: i32 = 24;
const HEADER_BASELINE_OFFSET: i32 = 18;
/// Distance from the top of the body rectangle to the top of the date heading; WYSIWYG layout itself adds 28px of top padding.
const HEADER_TO_BODY: i32 = 40;
const MIN_BODY_HEIGHT: i32 = 26;
const SECTION_BOTTOM_PADDING: i32 = 12;
const SECTION_GAP: i32 = 18;
const HEADER_INDENT: i32 = 20;
const BODY_INDENT: i32 = 64;
const RIGHT_GUTTER: i32 = 22;
const SCROLLBAR_WIDTH: i32 = 14;

/// Visible layout for one day; `doc_layout` uses the same layout result as single-file WYSIWYG.
#[derive(Debug, Clone)]
pub struct JournalSection {
    pub day_index: usize,
    pub top: i32,
    pub bottom: i32,
    pub header_baseline: i32,
    pub body_rect: RectI,
    pub doc_layout: Rc<wysiwyg::DocLayout>,
}

/// Whole-page layout; coordinates are logical pixels of the content area, with the scroll offset subtracted when drawing.
#[derive(Debug, Clone)]
pub struct JournalLayout {
    pub sections: Vec<JournalSection>,
    pub content_height: i32,
    pub header_x: i32,
    pub body_x: i32,
}

impl JournalLayout {
    pub fn empty(rect: RectI) -> Self {
        let text_rect = super::editor_text_rect(rect);
        Self {
            sections: Vec::new(),
            content_height: rect.height.max(0),
            header_x: text_rect.x + HEADER_INDENT,
            body_x: text_rect.x + BODY_INDENT,
        }
    }
}

/// Journal dates use a dedicated cache namespace, independent of `docs.len()`.
pub fn doc_index(_state: &AppState, day_index: usize) -> usize {
    pl_core::JOURNAL_DOC_KEY_BASE + day_index
}

/// Compute the layout of the current page; return an empty layout when Journals is not loaded.
pub fn layout(
    state: &AppState,
    rect: RectI,
    cache: &MarkdownCache,
    layout_cache: &LayoutCache,
    measurer: &mut dyn TextMeasurer,
) -> JournalLayout {
    let text_rect = super::editor_text_rect(rect);
    let header_x = text_rect.x + HEADER_INDENT;
    let body_x = text_rect.x + BODY_INDENT;
    let body_width = (text_rect.right() - body_x - RIGHT_GUTTER).max(80);
    let Some(journals) = state.journals() else {
        return JournalLayout::empty(rect);
    };
    let revision = journals.revision;

    let mut y = rect.y + HEADER_TOP_PADDING;
    let mut sections = Vec::new();
    let image_dirs = super::image_dirs(state);
    for (day_index, day) in journals.days.iter().enumerate() {
        let header_baseline = y + HEADER_BASELINE_OFFSET;
        let body_top = y + HEADER_TO_BODY;
        // Rectangles are not translated by scrolling, so cache keys stay stable; the whole layout is offset by scroll_y when drawing.
        let body_layout_rect = RectI::new(body_x, body_top, body_width, rect.height);
        let doc_layout = layout_cache.get_or_layout_with_images(
            doc_index(state, day_index),
            revision,
            &day.body.text,
            body_layout_rect,
            cache,
            measurer,
            &image_dirs,
            state.settings.values.show_remote_images,
            None,
        );
        let body_height = doc_layout.height.max(MIN_BODY_HEIGHT);
        let body_rect = RectI::new(body_x, body_top, body_width, body_height);
        let bottom = body_top + body_height + SECTION_BOTTOM_PADDING;
        sections.push(JournalSection {
            day_index,
            top: y,
            bottom,
            header_baseline,
            body_rect,
            doc_layout,
        });
        y = bottom + SECTION_GAP;
    }
    JournalLayout {
        sections,
        content_height: y - rect.y + HEADER_TOP_PADDING,
        header_x,
        body_x,
    }
}

pub fn max_scroll(layout: &JournalLayout, rect: RectI) -> i32 {
    (layout.content_height - rect.height).max(0)
}

fn today_badge_width() -> i32 {
    (approx_text_width("Today", pl_theme::FONT_META) + 18.0).ceil() as i32
}

/// A smaller font sharing a baseline with the date heading appears too low; shift the baseline up by the font-size difference to align the visual centers.
fn centered_header_baseline(header_baseline: i32, font_size: f32) -> i32 {
    let shift = (pl_theme::FONT_SUBTITLE - font_size) * 0.38;
    header_baseline - shift.round().max(0.0) as i32
}

/// Draw the journal aggregation page separated by day; bodies match the single-file WYSIWYG editor.
pub fn draw(
    frame: &mut Frame,
    state: &AppState,
    rect: RectI,
    focused: bool,
    layout: &JournalLayout,
    measurer: &mut dyn TextMeasurer,
) {
    let Some(journals) = state.journals() else {
        return;
    };
    let scroll_y = journals.scroll_y;
    frame.push_clip(rect);

    for (index, section) in layout.sections.iter().enumerate() {
        let top = section.top - scroll_y;
        let bottom = section.bottom - scroll_y;
        if bottom < rect.y || top > rect.bottom() {
            continue;
        }
        if index > 0 {
            hline(
                frame,
                layout.header_x,
                section.top - SECTION_GAP / 2 - scroll_y,
                (text_right(rect) - layout.header_x).max(0),
                pl_theme::BORDER,
            );
        }

        let Some(day) = journals.days.get(section.day_index) else {
            continue;
        };
        let is_today = day.date.is_today();
        let header_color = if is_today {
            pl_theme::ACCENT
        } else {
            pl_theme::TEXT_SECONDARY
        };
        text(
            frame,
            layout.header_x,
            section.header_baseline - scroll_y,
            day.date.label(),
            pl_theme::FONT_SUBTITLE,
            header_color,
        );
        let title_width = approx_text_width(&day.date.label(), pl_theme::FONT_SUBTITLE);
        let weekday_x = layout.header_x + title_width.ceil() as i32 + 10;
        text(
            frame,
            weekday_x,
            centered_header_baseline(section.header_baseline, pl_theme::FONT_HINT) - scroll_y,
            day.date.weekday(),
            pl_theme::FONT_HINT,
            pl_theme::TEXT_MUTED,
        );
        if is_today {
            let badge_x = weekday_x
                + approx_text_width(day.date.weekday(), pl_theme::FONT_HINT).ceil() as i32
                + 10;
            let badge_width = today_badge_width();
            frame.round_rect(
                RectI::new(
                    badge_x,
                    section.header_baseline - 18 - scroll_y,
                    badge_width,
                    22,
                ),
                8,
                pl_theme::SELECTION,
            );
            text(
                frame,
                badge_x + 9,
                centered_header_baseline(section.header_baseline, pl_theme::FONT_META) - scroll_y,
                "Today",
                pl_theme::FONT_META,
                pl_theme::SELECTION_TEXT,
            );
        }

        let body_rect = RectI::new(
            section.body_rect.x,
            section.body_rect.y - scroll_y,
            section.body_rect.width,
            section.body_rect.height,
        );
        frame.push_clip(body_rect);
        let active = section.day_index == journals.active && focused;
        let cursor = active.then_some(state.active_editor.wysiwyg_cursor);
        if let Some(point) = cursor
            .filter(|_| day.body.text.is_empty())
            .and_then(|offset| wysiwyg::offset_to_point(&section.doc_layout, offset))
        {
            text(
                frame,
                point.x,
                point.baseline - scroll_y,
                "Please enter ...",
                point.font_size,
                pl_theme::TEXT_MUTED,
            );
        }
        wysiwyg::draw(
            frame,
            &section.doc_layout,
            body_rect,
            -scroll_y,
            cursor,
            if active {
                &state.active_editor.wysiwyg_preedit
            } else {
                ""
            },
            if active {
                state.selection_range()
            } else {
                None
            },
            &[],
            measurer,
        );
        frame.pop_clip();
    }
    frame.pop_clip();

    // The checkbox hit region is registered after the whole page, so clicks take precedence over JOURNALS_PANE.
    for section in &layout.sections {
        let top = section.top - scroll_y;
        let bottom = section.bottom - scroll_y;
        if bottom < rect.y || top > rect.bottom() {
            continue;
        }
        for checkbox in &section.doc_layout.checkboxes {
            let rect = RectI::new(
                checkbox.rect.x,
                checkbox.rect.y - scroll_y,
                checkbox.rect.width,
                checkbox.rect.height,
            );
            frame.hit_rect(ids::task_checkbox(checkbox.source), rect);
        }
    }

    let max = max_scroll(layout, rect);
    if max > 0 {
        let geometry = scrollbar_geometry(rect.y, rect.height, layout.content_height, scroll_y);
        draw_scrollbar(
            frame,
            rect.right() - SCROLLBAR_WIDTH / 2,
            geometry,
            &ScrollbarStyle {
                track: pl_theme::BORDER,
                thumb: pl_theme::TEXT_FAINT,
                thin: false,
            },
        );
    }
}

fn text_right(rect: RectI) -> i32 {
    rect.right() - SCROLLBAR_WIDTH
}

/// A click on the journals page yields `(date index, body source byte offset)`; `clamped` is used for drag selection.
pub fn hit_to_offset(
    state: &AppState,
    layout: &JournalLayout,
    rect: RectI,
    point: (i32, i32),
    clamped: bool,
) -> Option<(usize, usize)> {
    if point.0 < rect.x || point.0 >= rect.right() || point.1 < rect.y || point.1 >= rect.bottom() {
        return None;
    }
    let journals = state.journals()?;
    let scroll_y = journals.scroll_y;
    let y = point.1 + scroll_y;
    let section = layout
        .sections
        .iter()
        .find(|section| y >= section.top && y <= section.bottom)?;
    let day = journals.days.get(section.day_index)?;
    if y < section.body_rect.y.saturating_sub(8) {
        return Some((section.day_index, day.body.text.len()));
    }

    let body_rect = section.body_rect;
    let point = if clamped {
        (
            point.0.clamp(body_rect.x, body_rect.right() - 1),
            point
                .1
                .clamp(body_rect.y - scroll_y, body_rect.bottom() - scroll_y - 1),
        )
    } else {
        point
    };
    let layout_point = (point.0, point.1 + scroll_y);
    let offset = wysiwyg::hit_to_offset(&section.doc_layout, &day.body.text, layout_point)?;
    Some((section.day_index, offset.min(day.body.text.len())))
}

/// The date segment containing the click coordinates; used to translate a journal checkbox hit to the corresponding date.
pub fn section_at_point(
    state: &AppState,
    layout: &JournalLayout,
    rect: RectI,
    point: (i32, i32),
) -> Option<usize> {
    if point.0 < rect.x || point.0 >= rect.right() || point.1 < rect.y || point.1 >= rect.bottom() {
        return None;
    }
    let journals = state.journals()?;
    let y = point.1 + journals.scroll_y;
    layout
        .sections
        .iter()
        .find(|section| y >= section.top && y <= section.bottom)
        .map(|section| section.day_index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pl_core::journals::JournalState;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn layout_with_body(body: &str) -> (AppState, JournalLayout, RectI) {
        let mut state = AppState::default();
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "plumark_journal_view_{}_{}_{}",
            std::process::id(),
            body.len(),
            unique
        ));
        let _ = fs::remove_dir_all(&root);
        let (mut journals, _) = JournalState::load(&root).unwrap();
        journals.days[0].body.set_text(body.to_owned());
        state.journals = Some(journals);
        let rect = RectI::new(0, 0, 620, 500);
        let cache = MarkdownCache::new();
        let layout_cache = LayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let layout = layout(&state, rect, &cache, &layout_cache, &mut measurer);
        (state, layout, rect)
    }

    #[test]
    fn markdown_layout_renders_heading() {
        let (_, layout, _) = layout_with_body("# Title\nbody");
        let section = &layout.sections[0];
        assert!(section
            .doc_layout
            .spans
            .iter()
            .any(|span| span.font_size > pl_theme::body_font_size()));
    }

    #[test]
    fn hit_to_offset_selects_day_and_offset() {
        let (state, layout, rect) = layout_with_body("abcdef");
        let section = &layout.sections[0];
        let hit = hit_to_offset(
            &state,
            &layout,
            rect,
            (section.body_rect.x + 8, section.body_rect.y + 43),
            false,
        );
        assert_eq!(hit, Some((0, 1)));
    }

    #[test]
    fn empty_journal_placeholder_shares_caret_position() {
        let (mut state, layout, rect) = layout_with_body("");
        state.journals.as_mut().unwrap().active = 0;
        state.active_editor.wysiwyg_cursor = 0;
        let caret = wysiwyg::offset_to_point(&layout.sections[0].doc_layout, 0)
            .expect("empty journal caret anchor");
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &state,
            rect,
            true,
            &layout,
            &mut rr_text::ApproxMeasurer,
        );

        let placeholder = frame.commands.iter().find_map(|command| match command {
            rr_frame::DrawCommand::Text {
                x,
                baseline_y,
                text,
                ..
            } if text == "Please enter ..." => Some((*x, *baseline_y)),
            _ => None,
        });
        assert_eq!(placeholder, Some((caret.x, caret.baseline)));
    }

    #[test]
    fn task_checkbox_registers_hit_region() {
        let (state, layout, rect) = layout_with_body("- [ ] task");
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &state,
            rect,
            false,
            &layout,
            &mut rr_text::ApproxMeasurer,
        );
        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| ids::task_checkbox_offset(region.id) == Some(0)));
    }
}
