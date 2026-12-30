//! Basic scroll container: clips the viewport, offsets the content origin, and paints scrollbars.

use crate::context::WidgetCtx;
use crate::primitives::{scrollbar, thin_scrollbar};
use rr_core::{Color, RectI, WidgetId};
use rr_frame::Frame;

pub use rr_core::scroll::{
    ensure_visible, scrollbar_click_scroll_y, scrollbar_drag_scroll_y, scrollbar_geometry,
    ScrollbarGeometry,
};

/// Visual style of a vertical scrollbar.
#[derive(Debug, Clone, Copy)]
pub struct ScrollbarStyle {
    pub track: Color,
    pub thumb: Color,
    /// Draw the subdued 2px variant used by the file tree.
    pub thin: bool,
}

/// Push a clip region and return the scrolled content origin.
pub fn begin_scroll(ctx: &mut WidgetCtx<'_>, viewport: RectI, offset_y: i32) -> (i32, i32) {
    ctx.frame.push_clip(viewport);
    (viewport.x, viewport.y - offset_y)
}

pub fn end_scroll(ctx: &mut WidgetCtx<'_>) {
    ctx.frame.pop_clip();
}

/// Draw a scrollbar from previously computed geometry (so drawing and dragging share it).
pub fn draw_scrollbar(
    frame: &mut Frame,
    x: i32,
    geometry: ScrollbarGeometry,
    style: &ScrollbarStyle,
) {
    if style.thin {
        thin_scrollbar(
            frame,
            x,
            geometry.track_top,
            geometry.track_height,
            geometry.thumb_y,
            geometry.thumb_height,
            style.track,
            style.thumb,
        );
    } else {
        scrollbar(
            frame,
            x,
            geometry.track_top,
            geometry.track_height,
            geometry.thumb_y,
            geometry.thumb_height,
            style.track,
            style.thumb,
        );
    }
}

/// Compute scrollbar geometry for `viewport`/`content_height` and draw it at `x`.
pub fn draw_scrollbar_for_viewport(
    frame: &mut Frame,
    viewport: RectI,
    content_height: i32,
    scroll_y: i32,
    x: i32,
    style: &ScrollbarStyle,
) -> ScrollbarGeometry {
    let geometry = scrollbar_geometry(viewport.y, viewport.height, content_height, scroll_y);
    draw_scrollbar(frame, x, geometry, style);
    geometry
}

/// Inclusive-exclusive row range of a uniform-height list that intersects `viewport`.
pub fn visible_row_range(
    first_y: i32,
    row_height: i32,
    viewport: RectI,
    row_count: usize,
) -> (usize, usize) {
    if row_height <= 0 || row_count == 0 {
        return (0, 0);
    }
    let first = ((viewport.y - first_y) / row_height).max(0) as usize;
    let last = ((viewport.bottom() - first_y + row_height - 1) / row_height).max(0) as usize;
    (first.min(row_count), last.min(row_count))
}

/// Register a scrollbar hit region, preserving explicit caller-controlled width and placement.
pub fn scrollbar_hit(frame: &mut Frame, id: WidgetId, rect: RectI) {
    frame.hit_rect(id, rect);
}

/// Draw a scrollbar and register its hit region in one call, keeping the scrollbar above the
/// content rows it overlaps.
pub fn draw_scrollbar_with_hit(
    frame: &mut Frame,
    x: i32,
    geometry: ScrollbarGeometry,
    style: &ScrollbarStyle,
    hit_id: WidgetId,
    hit_rect: RectI,
) {
    draw_scrollbar(frame, x, geometry, style);
    scrollbar_hit(frame, hit_id, hit_rect);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_row_range_clips_to_viewport_and_count() {
        let viewport = RectI::new(0, 30, 100, 50);
        assert_eq!(visible_row_range(10, 20, viewport, 10), (1, 4));
        assert_eq!(visible_row_range(10, 20, viewport, 3), (1, 3));
        assert_eq!(visible_row_range(10, 0, viewport, 3), (0, 0));
    }

    #[test]
    fn draw_scrollbar_for_viewport_emits_track_and_thumb() {
        let mut frame = Frame::new();
        frame.begin();
        let geometry = draw_scrollbar_for_viewport(
            &mut frame,
            RectI::new(0, 0, 100, 100),
            300,
            0,
            96,
            &ScrollbarStyle {
                track: Color::WHITE,
                thumb: Color::BLACK,
                thin: false,
            },
        );
        assert_eq!(geometry.max_scroll, 200);
        assert_eq!(frame.commands.len(), 2);
        assert!(frame.hits.regions().is_empty());
    }

    #[test]
    fn draw_scrollbar_with_hit_registers_scrollbar_region() {
        let mut frame = Frame::new();
        frame.begin();
        let geometry = scrollbar_geometry(0, 100, 300, 0);
        draw_scrollbar_with_hit(
            &mut frame,
            96,
            geometry,
            &ScrollbarStyle {
                track: Color::WHITE,
                thumb: Color::BLACK,
                thin: false,
            },
            WidgetId::new(9),
            RectI::new(90, 0, 12, 100),
        );
        assert_eq!(frame.commands.len(), 2);
        assert_eq!(frame.hits.regions().len(), 1);
        assert_eq!(frame.hits.regions()[0].id, WidgetId::new(9));
    }
}
