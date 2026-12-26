//! Button widgets: hover/pressed background, content color selection, and hit registration.

use crate::{centered_baseline, context::WidgetCtx};
use rr_core::{Color, RectI, WidgetId};
use rr_frame::Frame;
use rr_style::Theme;

/// Visual style of a button background and its content.
#[derive(Debug, Clone, Copy)]
pub struct ButtonStyle {
    pub radius: i32,
    pub fill: Color,
    pub hover_fill: Color,
    pub pressed_fill: Color,
    pub text_color: Color,
    pub hover_text_color: Color,
    pub pressed_text_color: Color,
    pub font_size: f32,
}

impl ButtonStyle {
    /// Style defaults derived from an engine theme.
    pub fn from_theme(theme: &Theme) -> Self {
        let tokens = theme.tokens;
        Self {
            radius: tokens.radius,
            fill: tokens.surface,
            hover_fill: tokens.surface_hovered,
            pressed_fill: tokens.accent,
            text_color: tokens.text,
            hover_text_color: tokens.text,
            pressed_text_color: Color::WHITE,
            font_size: tokens.font_size,
        }
    }
}

/// Paint the hover background of an interactive region without registering a hit region.
pub fn paint_hover_background(
    frame: &mut Frame,
    rect: RectI,
    hovered: bool,
    radius: i32,
    hover_fill: Color,
) {
    if hovered {
        frame.round_rect(rect, radius, hover_fill);
    }
}

/// Draw a button and optionally register its hit region after its content.
///
/// `paint_content` receives the button rect and the content color selected for the current
/// hover/pressed state, so text and icons share the same state logic.
pub fn draw_button(
    frame: &mut Frame,
    id: Option<WidgetId>,
    rect: RectI,
    hovered: bool,
    pressed: bool,
    style: &ButtonStyle,
    paint_content: impl FnOnce(&mut Frame, RectI, Color),
) {
    let background = if pressed {
        style.pressed_fill
    } else if hovered {
        style.hover_fill
    } else {
        style.fill
    };
    let content_color = if pressed {
        style.pressed_text_color
    } else if hovered {
        style.hover_text_color
    } else {
        style.text_color
    };
    if style.radius == 0 {
        frame.rect(rect, background);
    } else {
        frame.round_rect(rect, style.radius, background);
    }
    paint_content(frame, rect, content_color);
    if let Some(id) = id {
        frame.hit_rect(id, rect);
    }
}

/// Draw a text button using a [`WidgetCtx`] and return whether it was clicked this frame.
pub fn button(
    ctx: &mut WidgetCtx<'_>,
    id: WidgetId,
    rect: RectI,
    text: &str,
    theme: &Theme,
) -> bool {
    let hovered = ctx.pointer_hits(rect) || ctx.hovered == Some(id);
    let pressed = ctx.clicked == Some(id);
    draw_button(
        ctx.frame,
        Some(id),
        rect,
        hovered,
        pressed,
        &ButtonStyle::from_theme(theme),
        |frame, rect, color| {
            let baseline = centered_baseline(rect.y, rect.height, theme.tokens.font_size);
            frame.text(rect.x, baseline, text, theme.tokens.font_size, color, None);
        },
    );
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style() -> ButtonStyle {
        ButtonStyle {
            radius: 4,
            fill: Color::WHITE,
            hover_fill: Color::rgba(0, 0, 0, 20),
            pressed_fill: Color::rgb(0, 0, 255),
            text_color: Color::BLACK,
            hover_text_color: Color::BLACK,
            pressed_text_color: Color::WHITE,
            font_size: 13.0,
        }
    }

    #[test]
    fn button_registers_hit_after_background_and_content() {
        let mut frame = Frame::new();
        frame.begin();
        draw_button(
            &mut frame,
            Some(WidgetId::new(3)),
            RectI::new(1, 2, 30, 20),
            true,
            false,
            &style(),
            |frame, rect, color| {
                frame.text(rect.x, rect.y + 12, "ok", 13.0, color, None);
            },
        );
        assert_eq!(frame.hits.regions().len(), 1);
        assert_eq!(frame.hits.regions()[0].id, WidgetId::new(3));
        assert_eq!(frame.commands.len(), 2);
    }

    #[test]
    fn hover_background_only_paints_when_hovered() {
        let mut frame = Frame::new();
        frame.begin();
        paint_hover_background(&mut frame, RectI::new(0, 0, 10, 10), false, 4, Color::WHITE);
        assert!(frame.commands.is_empty());
        paint_hover_background(&mut frame, RectI::new(0, 0, 10, 10), true, 4, Color::WHITE);
        assert_eq!(frame.commands.len(), 1);
    }
}
