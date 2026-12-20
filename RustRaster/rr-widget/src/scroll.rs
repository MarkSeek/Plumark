//! Basic scroll container: clips the viewport and offsets the content origin.

use crate::context::WidgetCtx;
use rr_core::RectI;

/// Push a clip region and return the scrolled content origin.
pub fn begin_scroll(ctx: &mut WidgetCtx<'_>, viewport: RectI, offset_y: i32) -> (i32, i32) {
    ctx.frame.push_clip(viewport);
    (viewport.x, viewport.y - offset_y)
}

pub fn end_scroll(ctx: &mut WidgetCtx<'_>) {
    ctx.frame.pop_clip();
}
