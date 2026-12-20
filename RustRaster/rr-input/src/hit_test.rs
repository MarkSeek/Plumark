//! Rectangle scan based on the previous frame's hit regions.

use rr_core::WidgetId;
use rr_frame::HitMap;

/// Find the hit widget using topmost-first priority.
pub fn hit_test(hits: &HitMap, x: i32, y: i32) -> Option<WidgetId> {
    hits.hit_test(x, y)
}
