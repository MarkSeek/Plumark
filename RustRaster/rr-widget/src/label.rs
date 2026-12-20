//! Text label widget.

use crate::context::WidgetCtx;
use rr_core::{Color, RectI};

pub fn label(ctx: &mut WidgetCtx<'_>, rect: RectI, text: &str, font_size: f32, color: Color) {
    let baseline = rect.y + ((rect.height as f32 + font_size) / 2.0).round() as i32;
    ctx.frame
        .text(rect.x, baseline, text, font_size, color, None);
}
