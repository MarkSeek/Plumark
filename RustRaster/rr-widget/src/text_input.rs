//! Basic text input box: background, text, and focus caret.

use crate::context::WidgetCtx;
use rr_core::{RectI, WidgetId};
use rr_style::Theme;

pub fn text_input(ctx: &mut WidgetCtx<'_>, id: WidgetId, rect: RectI, value: &str, theme: &Theme) {
    let focused = ctx.focus.is_focused(id);
    let background = if focused {
        theme.tokens.surface_hovered
    } else {
        theme.tokens.surface
    };
    ctx.frame.round_rect(rect, theme.tokens.radius, background);
    let padding = theme.tokens.padding.round() as i32;
    let font_size = theme.tokens.font_size;
    let baseline = rect.y + ((rect.height as f32 + font_size) / 2.0).round() as i32;
    ctx.frame.text(
        rect.x + padding,
        baseline,
        value,
        font_size,
        theme.tokens.text,
        None,
    );
    if focused {
        let caret_x = rect.x + padding + estimate_text_width(value, font_size);
        ctx.frame.line(
            caret_x,
            rect.y + padding,
            caret_x,
            rect.bottom() - padding,
            1,
            theme.tokens.accent,
        );
    }
    ctx.frame.hit_rect(id, rect);
}

/// Approximate text width: ASCII at 0.6 em, full-width characters such as CJK at 1 em.
fn estimate_text_width(text: &str, font_size: f32) -> i32 {
    let ems: f32 = text
        .chars()
        .map(|character| if character.is_ascii() { 0.6 } else { 1.0 })
        .sum();
    (ems * font_size).round() as i32
}
