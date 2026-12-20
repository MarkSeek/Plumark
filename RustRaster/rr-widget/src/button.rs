//! Button widget.

use crate::{context::WidgetCtx, label::label};
use rr_core::{Color, RectI, WidgetId};
use rr_style::Theme;

/// Draw a button and return whether it was clicked this frame.
pub fn button(
    ctx: &mut WidgetCtx<'_>,
    id: WidgetId,
    rect: RectI,
    text: &str,
    theme: &Theme,
) -> bool {
    let hovered = ctx.pointer_hits(rect);
    let pressed = ctx.clicked == Some(id);
    let background = if pressed {
        theme.tokens.accent
    } else if hovered {
        theme.tokens.surface_hovered
    } else {
        theme.tokens.surface
    };
    ctx.frame.round_rect(rect, theme.tokens.radius, background);
    label(
        ctx,
        rect,
        text,
        theme.tokens.font_size,
        if pressed {
            Color::WHITE
        } else {
            theme.tokens.text
        },
    );
    ctx.frame.hit_rect(id, rect);
    pressed
}
