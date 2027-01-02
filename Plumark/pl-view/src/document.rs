//! WYSIWYG document rendering: draw by block, including the caret and IME pre-edit text.

use pl_core::{ids, scrollbar_geometry, AppState};
use pl_markdown::MarkdownCache;
use pl_ui::icons::{self, Icon};
use pl_ui::primitives::{ink_baseline, text, STANDARD_SCROLLBAR};
use rr_core::RectI;
use rr_frame::Frame;
use rr_text::TextMeasurer;
use rr_widget::draw_scrollbar;

use crate::wysiwyg::{self, LayoutCache};

/// Side length, hit padding, and distance from the body text of the six-dot drag handle.
const HANDLE_SIZE: i32 = 16;
const HANDLE_HIT_PADDING: i32 = 4;
const HANDLE_GAP: i32 = 6;

/// Baseline and font size of the first visible text span in `block`, used to align the handle with the line's ink.
fn block_first_line(layout: &wysiwyg::DocLayout, block: &wysiwyg::LaidBlock) -> (i32, f32) {
    layout
        .spans
        .iter()
        .find(|span| {
            !span.hidden
                && !span.text.is_empty()
                && span.source.start >= block.source.start
                && span.source.start < block.source.end
        })
        .map(|span| (span.baseline, span.font_size))
        .unwrap_or((
            block.y + pl_theme::wysiwyg_line_height() - wysiwyg::TEXT_BASELINE_INSET,
            pl_theme::body_font_size(),
        ))
}

/// Handle icon and hit region; the icon is vertically centered on the block's first line of text in the margin left of the body text.
fn handle_geometry(text_rect: RectI, first_baseline: i32, font_size: f32) -> (RectI, RectI) {
    let x = text_rect.x - HANDLE_SIZE - HANDLE_GAP;
    let text_center = first_baseline - (font_size * 0.36).round() as i32;
    let icon = RectI::new(x, text_center - HANDLE_SIZE / 2, HANDLE_SIZE, HANDLE_SIZE);
    let hit = RectI::new(
        icon.x - HANDLE_HIT_PADDING,
        icon.y - HANDLE_HIT_PADDING,
        icon.width + HANDLE_HIT_PADDING * 2,
        icon.height + HANDLE_HIT_PADDING * 2,
    );
    (icon, hit)
}

/// Draw the six-dot drag handle to the left of the body text and register its hit region; it is shown only for the hovered block or the block targeted by a menu, and only inside the visible editing area.
fn draw_block_handles(
    frame: &mut Frame,
    pane: RectI,
    text_rect: RectI,
    state: &AppState,
    layout: &wysiwyg::DocLayout,
) {
    let point = state.pointer;
    let menu_start = state.block_menu().map(|menu| menu.block_start);
    let drag_source = state.block_drag_source();
    frame.push_clip(pane);
    for block in &layout.blocks {
        let top = block.y - state.active_editor.wysiwyg_scroll_y;
        let bottom = top + block.height;
        if bottom <= pane.y || top >= pane.bottom() {
            continue;
        }
        let visible_top = top.max(pane.y);
        let visible_bottom = bottom.min(pane.bottom());
        let id = ids::block_handle(block.source.start);
        let hovered = state.is_hovered(id);
        let over_block = point.0 >= pane.x
            && point.0 < pane.right()
            && point.1 >= visible_top
            && point.1 < visible_bottom;
        let active = over_block
            || hovered
            || menu_start == Some(block.source.start)
            || drag_source == Some((block.source.start, block.source.end));
        if !active {
            continue;
        }
        let (baseline, font_size) = block_first_line(layout, block);
        let (icon, hit) = handle_geometry(
            text_rect,
            baseline - state.active_editor.wysiwyg_scroll_y,
            font_size,
        );
        // Never draw a partial handle or register a hit region outside the visible editor pane (e.g. over the tab bar).
        if icon.x < pane.x
            || icon.y < pane.y
            || icon.right() > pane.right()
            || icon.bottom() > pane.bottom()
        {
            continue;
        }
        let Some(hit) = hit.intersection(pane) else {
            continue;
        };
        let color = if hovered || state.has_block_drag() {
            pl_theme::ACCENT
        } else {
            pl_theme::TEXT_MUTED
        };
        icons::draw(frame, Icon::GripVertical, icon.x, icon.y, icon.width, color);
        frame.hit_rect(id, hit);
    }
    frame.pop_clip();
}

/// Draw the language selector and hover-only copy button of each visible code block.
/// The full-block hit region keeps hover repaints local to the code block while clicks
/// still fall through to WYSIWYG text editing through `ids::code_block_hover`.
fn draw_code_controls(
    frame: &mut Frame,
    pane: RectI,
    state: &AppState,
    layout: &wysiwyg::DocLayout,
) {
    let source = state.source_text();
    let menu_block = state.code_language_menu().map(|menu| menu.block_start);
    let mut canvas_slot = 0usize;
    for block in &layout.blocks {
        if block.visual != wysiwyg::BlockVisual::Code
            && block.visual != wysiwyg::BlockVisual::Canvas
        {
            continue;
        }
        let embedded_id = if block.visual == wysiwyg::BlockVisual::Canvas {
            let id = ids::canvas_embedded(canvas_slot);
            canvas_slot += 1;
            Some(id)
        } else {
            None
        };
        let top = block.y - state.active_editor.wysiwyg_scroll_y;
        let bottom = top + block.height;
        if bottom < pane.y || top > pane.bottom() {
            continue;
        }
        let start = block.source.start;
        let language =
            wysiwyg::code_block_language(&source, start).unwrap_or_else(|| "text".into());
        let text_width = pl_ui::primitives::approx_text_width(&language, pl_theme::FONT_HINT)
            .round()
            .max(1.0) as i32;
        let language_rect = RectI::new(
            block.x + 4,
            top + 2,
            (text_width + 30).min(block.width.saturating_sub(8)).max(24),
            24,
        );
        let copy_rect = RectI::new(block.x + block.width - 30, top + 4, 24, 20);
        let language_id = ids::code_language_toggle(start);
        let copy_id = ids::code_copy(start);
        let hovered = state.is_hovered(ids::code_block_hover(start))
            || state.is_hovered(language_id)
            || state.is_hovered(copy_id)
            || embedded_id.is_some_and(|id| state.is_hovered(id));

        // Skip the header controls when the block top is scrolled above the pane:
        // they would be drawn over the tab bar / title bar, and clipping here is off.
        if top < pane.y {
            continue;
        }

        let hover_rect = RectI::new(block.x, top, block.width, block.height).intersection(pane);
        if let Some(hover_rect) = hover_rect {
            frame.hit_rect(ids::code_block_hover(start), hover_rect);
        }
        pl_ui::draw_language_button(
            frame,
            language_rect,
            &language,
            state.is_hovered(language_id),
            menu_block == Some(start),
        );
        frame.hit_rect(language_id, language_rect);
        if hovered {
            if let Some(id) = embedded_id {
                let open_rect = RectI::new(block.x + block.width - 104, top + 4, 68, 20);
                frame.round_rect(
                    open_rect,
                    4,
                    if state.is_hovered(id) {
                        pl_theme::HOVER
                    } else {
                        pl_theme::ELEVATED
                    },
                );
                text(
                    frame,
                    open_rect.x + 12,
                    ink_baseline(open_rect.y + open_rect.height / 2, pl_theme::FONT_HINT),
                    "Open",
                    pl_theme::FONT_HINT,
                    pl_theme::ACCENT,
                );
                frame.hit_rect(id, open_rect);
            }
            pl_ui::draw_copy_button(frame, copy_rect, state.is_hovered(copy_id));
            frame.hit_rect(copy_id, copy_rect);
        }
    }
}

/// Draw a horizontal indicator line at the drop position while dragging.
fn draw_drop_indicator(
    frame: &mut Frame,
    pane: RectI,
    text_rect: RectI,
    scroll_y: i32,
    point: (i32, i32),
    layout: &wysiwyg::DocLayout,
) {
    let mut line_y = None;
    for block in &layout.blocks {
        let top = block.y - scroll_y;
        let bottom = top + block.height;
        if point.1 < top {
            line_y = Some(top);
            break;
        }
        if point.1 < bottom {
            line_y = Some(if point.1 < top + block.height / 2 {
                top
            } else {
                bottom
            });
            break;
        }
    }
    if let Some(y) = line_y {
        let y = y.clamp(pane.y, pane.bottom() - 1);
        frame.line(text_rect.x, y, text_rect.right(), y, 2, pl_theme::ACCENT);
    }
}

/// Draw a WYSIWYG document inside the given content rectangle.
pub fn draw_document(
    frame: &mut Frame,
    rect: RectI,
    state: &AppState,
    cache: &MarkdownCache,
    layout_cache: &LayoutCache,
    focused: bool,
    measurer: &mut dyn TextMeasurer,
) {
    let source = state.source_text();
    let text_rect = crate::editor_text_rect(rect);
    let layout = layout_cache.get_or_layout_with_images_and_details(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &source,
        text_rect,
        cache,
        measurer,
        &crate::image_dirs(state),
        state.settings.values.show_remote_images,
        &state.active_editor.collapsed_details,
        state.active_editor.details_revision,
        state.active_editor.pending_hard_break,
    );

    frame.push_clip(text_rect);
    wysiwyg::draw(
        frame,
        &layout,
        text_rect,
        -state.active_editor.wysiwyg_scroll_y,
        if focused {
            Some(state.active_editor.wysiwyg_cursor)
        } else {
            None
        },
        &state.active_editor.wysiwyg_preedit,
        state.selection_range(),
        &state.search_matches_in_active_doc(),
        measurer,
    );
    frame.pop_clip();

    draw_code_controls(frame, text_rect, state, &layout);

    // The handle is clipped to the visible editor pane, and its hit region is registered after WYSIWYG_PANE so it takes precedence over whole-block clicks.
    draw_block_handles(frame, rect, text_rect, state, &layout);
    if state.has_block_drag() {
        if let Some(point) = state.block_drag_point() {
            draw_drop_indicator(
                frame,
                rect,
                text_rect,
                state.active_editor.wysiwyg_scroll_y,
                point,
                &layout,
            );
        }
    }

    // The checkbox hit region is registered after the editing area, so clicks take precedence over the whole-block WYSIWYG_PANE.
    for checkbox in &layout.checkboxes {
        let rect = RectI::new(
            checkbox.rect.x,
            checkbox.rect.y - state.active_editor.wysiwyg_scroll_y,
            checkbox.rect.width,
            checkbox.rect.height,
        );
        frame.hit_rect(ids::task_checkbox(checkbox.source), rect);
    }

    // Footnote reference/label jumps take precedence over placing the caret in the WYSIWYG pane.
    for footnote in &layout.footnote_hits {
        let rect = RectI::new(
            footnote.rect.x,
            footnote.rect.y - state.active_editor.wysiwyg_scroll_y,
            footnote.rect.width,
            footnote.rect.height,
        );
        frame.hit_rect(ids::footnote_jump(footnote.target), rect);
    }

    // The fold toggle for a `<details>` summary line is registered after the body text, so clicks take precedence over placing the caret in the whole block.
    for block in &layout.blocks {
        if !block.details_summary {
            continue;
        }
        let Some(start) = block.details_start else {
            continue;
        };
        let rect = RectI::new(
            text_rect.x,
            block.y - state.active_editor.wysiwyg_scroll_y,
            block.x - text_rect.x + block.width.max(1),
            block.height,
        );
        frame.hit_rect(ids::details_toggle(start), rect);
    }

    let content_height = content_height(state, cache, layout_cache, text_rect, measurer);
    let geometry = scrollbar_geometry(
        rect.y,
        rect.height,
        content_height,
        state.active_editor.wysiwyg_scroll_y,
    );
    if geometry.max_scroll <= 0 {
        return;
    }
    draw_scrollbar(frame, rect.right() - 6, geometry, &STANDARD_SCROLLBAR);
}

/// Query the rendered height of the current document, used as the scroll-wheel limit.
pub fn content_height(
    state: &AppState,
    cache: &MarkdownCache,
    layout_cache: &LayoutCache,
    rect: RectI,
    measurer: &mut dyn TextMeasurer,
) -> i32 {
    let source = state.source_text();
    layout_cache
        .get_or_layout_with_images_and_details(
            state.active_doc_key,
            state.active_editor.doc_revision,
            &source,
            rect,
            cache,
            measurer,
            &crate::image_dirs(state),
            state.settings.values.show_remote_images,
            &state.active_editor.collapsed_details,
            state.active_editor.details_revision,
            state.active_editor.pending_hard_break,
        )
        .height
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_checkbox_registers_hit_region() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["- [ ] task".to_owned()].into();
        state.active_editor.doc_revision += 1;
        let rect = RectI::new(0, 0, 600, 400);
        let cache = MarkdownCache::new();
        let layout_cache = LayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let mut frame = Frame::new();

        draw_document(
            &mut frame,
            rect,
            &state,
            &cache,
            &layout_cache,
            false,
            &mut measurer,
        );

        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| ids::task_checkbox_offset(region.id) == Some(0)));
    }

    #[test]
    fn code_block_controls_register_hits_only_when_hovered() {
        let source = "```rust\nfn main() {}\n```\n";
        let mut state = AppState::default();
        state.active_editor.lines = source.lines().map(str::to_owned).collect::<Vec<_>>().into();
        state.active_editor.doc_revision += 1;
        let rect = RectI::new(0, 0, 600, 400);
        let cache = MarkdownCache::new();
        let layout_cache = LayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;

        let mut frame = Frame::new();
        draw_document(
            &mut frame,
            rect,
            &state,
            &cache,
            &layout_cache,
            false,
            &mut measurer,
        );
        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| ids::code_language_toggle_offset(region.id) == Some(0)));
        assert!(frame
            .hits
            .regions()
            .iter()
            .all(|region| ids::code_copy_offset(region.id).is_none()));

        state.set_hovered(Some(ids::code_block_hover(0)));
        let mut frame = Frame::new();
        draw_document(
            &mut frame,
            rect,
            &state,
            &cache,
            &layout_cache,
            false,
            &mut measurer,
        );
        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| ids::code_copy_offset(region.id) == Some(0)));
    }

    #[test]
    fn details_summary_registers_toggle_hit_region() {
        let source = concat!(
            "<details>\n",
            "  <summary>Click to expand details</summary>\n",
            "  content one\n",
            "</details>\n",
        );
        let mut state = AppState::default();
        state.active_editor.lines = source.lines().map(str::to_owned).collect::<Vec<_>>().into();
        state.active_editor.doc_revision += 1;
        let rect = RectI::new(0, 0, 600, 400);
        let cache = MarkdownCache::new();
        let layout_cache = LayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let mut frame = Frame::new();

        draw_document(
            &mut frame,
            rect,
            &state,
            &cache,
            &layout_cache,
            false,
            &mut measurer,
        );

        let start = state.source_text().find("<details>").unwrap();
        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| ids::details_toggle_offset(region.id) == Some(start)));
    }

    #[test]
    fn star_task_checkbox_registers_hit_region() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["* [ ] task".to_owned()].into();
        state.active_editor.doc_revision += 1;
        let rect = RectI::new(0, 0, 600, 400);
        let cache = MarkdownCache::new();
        let layout_cache = LayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let mut frame = Frame::new();

        draw_document(
            &mut frame,
            rect,
            &state,
            &cache,
            &layout_cache,
            false,
            &mut measurer,
        );

        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| ids::task_checkbox_offset(region.id) == Some(0)));
    }

    #[test]
    fn footnote_references_and_labels_register_jump_hits() {
        let source = "A footnote[^1].\n\n[^1]: Footnote body.\n";
        let mut state = AppState::default();
        state.active_editor.lines = source.lines().map(str::to_owned).collect::<Vec<_>>().into();
        state.active_editor.doc_revision += 1;
        let rect = RectI::new(0, 0, 600, 400);
        let cache = MarkdownCache::new();
        let layout_cache = LayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let mut frame = Frame::new();

        draw_document(
            &mut frame,
            rect,
            &state,
            &cache,
            &layout_cache,
            false,
            &mut measurer,
        );

        let definition = source.find("[^1]:").unwrap();
        let reference = source.find("[^1]").unwrap();
        let targets: Vec<usize> = frame
            .hits
            .regions()
            .iter()
            .filter_map(|region| ids::footnote_jump_offset(region.id))
            .collect();
        assert!(targets.contains(&definition));
        assert!(targets.contains(&reference));
    }

    #[test]
    fn block_handle_centers_on_first_line_text() {
        let source = "Bold, *italic*, and `code`.\nSecond line.\n";
        let mut state = AppState::default();
        state.active_editor.lines = source.lines().map(str::to_owned).collect::<Vec<_>>().into();
        state.active_editor.doc_revision += 1;
        state.pointer = (10, 40);
        let rect = RectI::new(0, 0, 600, 400);
        let cache = MarkdownCache::new();
        let layout_cache = LayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let text_rect = crate::editor_text_rect(rect);
        let layout = layout_cache.get_or_layout_with_images_and_details(
            state.active_doc_key,
            state.active_editor.doc_revision,
            &source,
            text_rect,
            &cache,
            &mut measurer,
            &crate::image_dirs(&state),
            state.settings.values.show_remote_images,
            &state.active_editor.collapsed_details,
            state.active_editor.details_revision,
            state.active_editor.pending_hard_break,
        );
        let block = &layout.blocks[0];
        let span = layout
            .spans
            .iter()
            .find(|span| {
                !span.hidden
                    && !span.text.is_empty()
                    && span.source.start >= block.source.start
                    && span.source.start < block.source.end
            })
            .unwrap();
        let expected_center = span.baseline - (span.font_size * 0.36).round() as i32;

        let mut frame = Frame::new();
        draw_document(
            &mut frame,
            rect,
            &state,
            &cache,
            &layout_cache,
            false,
            &mut measurer,
        );
        let handle = frame
            .hits
            .regions()
            .iter()
            .find(|region| ids::block_handle_offset(region.id) == Some(0))
            .expect("block handle hit region");
        assert_eq!(handle.rect.y + handle.rect.height / 2, expected_center);
        assert!(expected_center > block.y + HANDLE_SIZE / 2 + 2);

        state.active_editor.wysiwyg_scroll_y = 10;
        state.pointer = (10, 30);
        let mut frame = Frame::new();
        draw_document(
            &mut frame,
            rect,
            &state,
            &cache,
            &layout_cache,
            false,
            &mut measurer,
        );
        let scrolled = frame
            .hits
            .regions()
            .iter()
            .find(|region| ids::block_handle_offset(region.id) == Some(0))
            .expect("scrolled block handle hit region");
        assert_eq!(
            scrolled.rect.y + scrolled.rect.height / 2,
            expected_center - 10
        );
    }

    #[test]
    fn block_handle_follows_heading_font_size() {
        let source = "# Heading\n\nBody\n";
        let mut state = AppState::default();
        state.active_editor.lines = source.lines().map(str::to_owned).collect::<Vec<_>>().into();
        state.active_editor.doc_revision += 1;
        state.pointer = (10, 40);
        let rect = RectI::new(0, 0, 600, 400);
        let cache = MarkdownCache::new();
        let layout_cache = LayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let text_rect = crate::editor_text_rect(rect);
        let layout = layout_cache.get_or_layout_with_images_and_details(
            state.active_doc_key,
            state.active_editor.doc_revision,
            &source,
            text_rect,
            &cache,
            &mut measurer,
            &crate::image_dirs(&state),
            state.settings.values.show_remote_images,
            &state.active_editor.collapsed_details,
            state.active_editor.details_revision,
            state.active_editor.pending_hard_break,
        );
        let heading_block = &layout.blocks[0];
        let heading_span = layout
            .spans
            .iter()
            .find(|span| {
                !span.hidden
                    && !span.text.is_empty()
                    && span.source.start >= heading_block.source.start
                    && span.source.start < heading_block.source.end
            })
            .unwrap();
        let body_block = &layout.blocks[1];
        let body_span = layout
            .spans
            .iter()
            .find(|span| {
                !span.hidden
                    && !span.text.is_empty()
                    && span.source.start >= body_block.source.start
                    && span.source.start < body_block.source.end
            })
            .unwrap();
        assert!(heading_span.font_size > body_span.font_size);

        let mut frame = Frame::new();
        draw_document(
            &mut frame,
            rect,
            &state,
            &cache,
            &layout_cache,
            false,
            &mut measurer,
        );
        let heading_center = heading_span.baseline - (heading_span.font_size * 0.36).round() as i32;
        let body_center = body_span.baseline - (body_span.font_size * 0.36).round() as i32;
        let handle = frame
            .hits
            .regions()
            .iter()
            .find(|region| ids::block_handle_offset(region.id) == Some(0))
            .expect("heading handle hit region");
        assert_eq!(handle.rect.y + handle.rect.height / 2, heading_center);
        assert!(heading_center != body_center);
    }

    #[test]
    fn block_handle_stays_inside_visible_editor_pane() {
        let source = "# Heading\n\nBody paragraph\n";
        let mut state = AppState::default();
        state.active_editor.lines = source.lines().map(str::to_owned).collect::<Vec<_>>().into();
        state.active_editor.doc_revision += 1;
        let pane = RectI::new(0, pl_theme::TAB_BAR_HEIGHT, 600, 400);
        let cache = MarkdownCache::new();
        let layout_cache = LayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let text_rect = crate::editor_text_rect(pane);
        let layout = layout_cache.get_or_layout_with_images_and_details(
            state.active_doc_key,
            state.active_editor.doc_revision,
            &source,
            text_rect,
            &cache,
            &mut measurer,
            &crate::image_dirs(&state),
            state.settings.values.show_remote_images,
            &state.active_editor.collapsed_details,
            state.active_editor.details_revision,
            state.active_editor.pending_hard_break,
        );
        let (baseline, font_size) = block_first_line(&layout, &layout.blocks[0]);
        let first_center = baseline - (font_size * 0.36).round() as i32;

        // The first block is still partly visible, but its handle would land above the pane, in the tab bar.
        state.active_editor.wysiwyg_scroll_y = first_center - pane.y + 8;
        state.pointer = (text_rect.x, pane.y - 6);
        let mut frame = Frame::new();
        draw_document(
            &mut frame,
            pane,
            &state,
            &cache,
            &layout_cache,
            false,
            &mut measurer,
        );
        assert!(frame
            .hits
            .regions()
            .iter()
            .all(|region| ids::block_handle_offset(region.id).is_none()));
        assert!(!frame.commands.iter().any(|command| matches!(
            command,
            rr_frame::DrawCommand::Image { x, y, width, height, .. }
                if *x + *width <= text_rect.x && (*y < pane.y || *y + *height > pane.bottom())
        )));

        // Once the handle belongs to the visible pane, its hit region must stay clipped inside it.
        for scroll_delta in 0..HANDLE_SIZE + HANDLE_HIT_PADDING * 2 {
            state.active_editor.wysiwyg_scroll_y =
                first_center - pane.y + HANDLE_SIZE / 2 + scroll_delta;
            state.pointer = (text_rect.x, pane.y + 4);
            let mut frame = Frame::new();
            draw_document(
                &mut frame,
                pane,
                &state,
                &cache,
                &layout_cache,
                false,
                &mut measurer,
            );
            for region in frame.hits.regions() {
                if ids::block_handle_offset(region.id).is_some() {
                    assert!(
                        region.rect.x >= pane.x
                            && region.rect.y >= pane.y
                            && region.rect.right() <= pane.right()
                            && region.rect.bottom() <= pane.bottom()
                    );
                }
            }
        }
    }
}
