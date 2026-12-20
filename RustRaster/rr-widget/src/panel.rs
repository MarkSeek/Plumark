//! Container panel widget.

use crate::context::WidgetCtx;
use rr_core::{Color, RectI};

pub fn panel(ctx: &mut WidgetCtx<'_>, rect: RectI, color: Color, radius: i32) {
    ctx.frame.round_rect(rect, radius, color);
}
