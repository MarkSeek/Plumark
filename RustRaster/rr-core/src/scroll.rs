//! Pure scrollbar geometry shared by widgets and applications.
//!
//! Drawing and dragging derive their hit regions from the same [`ScrollbarGeometry`], so thumb
//! positions stay consistent between the rendered frame and pointer mapping.

/// Vertical inset of the scrollbar track inside a scrolling viewport.
pub const SCROLL_TRACK_MARGIN: i32 = 8;
/// Minimum height of a scrollbar thumb when content overflows.
pub const SCROLL_MIN_THUMB: i32 = 28;

/// Scrollbar geometry: track, thumb, and maximum scroll offset are all derived from the content height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollbarGeometry {
    /// Logical-pixel y coordinate of the track top.
    pub track_top: i32,
    /// Track height.
    pub track_height: i32,
    /// Logical-pixel y coordinate of the thumb top.
    pub thumb_y: i32,
    /// Thumb height.
    pub thumb_height: i32,
    /// Maximum scroll offset for the current content.
    pub max_scroll: i32,
}

impl ScrollbarGeometry {
    /// Distance the thumb can move, i.e. the denominator for drag mapping.
    pub fn travel(self) -> i32 {
        (self.track_height - self.thumb_height).max(0)
    }
}

/// Derive scrollbar geometry from viewport and content height; drawing and dragging share the same result.
pub fn scrollbar_geometry(
    view_top: i32,
    viewport_height: i32,
    content_height: i32,
    scroll_y: i32,
) -> ScrollbarGeometry {
    let viewport_height = viewport_height.max(0);
    let margin = SCROLL_TRACK_MARGIN.min(viewport_height / 2);
    let track_top = view_top + margin;
    let track_height = (viewport_height - margin * 2).max(0);
    let max_scroll = (content_height - viewport_height).max(0);

    let thumb_height = if max_scroll > 0 && track_height > 0 {
        let proportional =
            (track_height as f32 * viewport_height as f32 / content_height as f32).round() as i32;
        proportional.clamp(SCROLL_MIN_THUMB.min(track_height), track_height)
    } else {
        track_height
    };
    let travel = (track_height - thumb_height).max(0);
    let ratio = if max_scroll > 0 {
        scroll_y.clamp(0, max_scroll) as f32 / max_scroll as f32
    } else {
        0.0
    };
    let thumb_y = track_top + (travel as f32 * ratio).round() as i32;

    ScrollbarGeometry {
        track_top,
        track_height,
        thumb_y,
        thumb_height,
        max_scroll,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_clamps_scroll_and_handles_tiny_viewports() {
        let geometry = scrollbar_geometry(20, 100, 300, 0);
        assert_eq!(geometry.track_top, 28);
        assert_eq!(geometry.track_height, 84);
        assert_eq!(geometry.max_scroll, 200);
        assert_eq!(geometry.thumb_y, 28);
        assert!(geometry.thumb_height >= SCROLL_MIN_THUMB);
        assert_eq!(
            geometry.travel(),
            geometry.track_height - geometry.thumb_height
        );

        let bottom = scrollbar_geometry(20, 100, 300, 500);
        assert_eq!(bottom.thumb_y, bottom.track_top + bottom.travel());

        let fits = scrollbar_geometry(20, 100, 80, 10);
        assert_eq!(fits.max_scroll, 0);
        assert_eq!(fits.thumb_height, fits.track_height);
        assert_eq!(fits.travel(), 0);

        let tiny = scrollbar_geometry(0, 6, 100, 50);
        assert_eq!(tiny.track_top, 3);
        assert_eq!(tiny.track_height, 0);
        assert_eq!(tiny.thumb_y, 3);
    }

    #[test]
    fn ensure_visible_keeps_target_band_in_viewport() {
        assert_eq!(ensure_visible(0, 20, 100, 80), 0);
        assert_eq!(ensure_visible(90, 110, 100, 80), 90);
        assert_eq!(ensure_visible(10, 30, 80, 80), 10);
        assert_eq!(ensure_visible(0, 200, 0, 80), 0);
    }
}

/// Adjust `scroll_y` so the `[top, bottom)` band lies inside a viewport of `viewport_height`.
///
/// When the band is taller than the viewport, its top is kept aligned with the viewport top.
pub fn ensure_visible(top: i32, bottom: i32, scroll_y: i32, viewport_height: i32) -> i32 {
    let viewport_height = viewport_height.max(1);
    let mut scroll = scroll_y.max(0);
    if top < scroll {
        scroll = top;
    } else if bottom > scroll + viewport_height {
        scroll = bottom - viewport_height;
    }
    if bottom - top > viewport_height {
        scroll = top;
    }
    scroll
}
