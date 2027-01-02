//! Excalidraw-style canvas properties card shown at the top of the Related panel.

use crate::primitives::{approx_text_width, ink_baseline, outlined_panel, text};
use pl_canvas::{StrokeStyle, FILL_PALETTE, STROKE_PALETTE, WIDTH_PALETTE};
use pl_core::{ids, AppState};
use rr_core::{Color, RectI, WidgetId};
use rr_frame::Frame;

/// Stride of a labelled row (label + control + gap); six such rows precede the opacity slider.
const ROW_STRIDE: i32 = 50;
const SLIDER_STRIDE: i32 = 44;
const CARD_TOP_PAD: i32 = 8;
const CARD_LEFT_PAD: i32 = 12;

/// Slider track rectangle in screen coordinates, shared by drawing and drag handling.
pub fn opacity_slider_rect(list_rect: RectI, related_scroll_y: i32) -> RectI {
    let card_y = list_rect.y - related_scroll_y;
    let slider_y = card_y + CARD_TOP_PAD + ROW_STRIDE * 6 + 18;
    RectI::new(
        list_rect.x + CARD_LEFT_PAD,
        slider_y,
        (list_rect.width - CARD_LEFT_PAD * 2).max(40),
        22,
    )
}

/// Draw the Canvas properties card inside `list_rect` and return the y for the next card.
/// The caller is responsible for clipping to `list_rect`.
pub fn draw_canvas_properties_card(
    frame: &mut Frame,
    list_rect: RectI,
    y: i32,
    state: &AppState,
) -> i32 {
    let height = pl_core::CANVAS_PROPERTIES_CARD_HEIGHT;
    let card = RectI::new(list_rect.x, y, list_rect.width, height);
    if card.bottom() >= list_rect.y && card.y <= list_rect.bottom() {
        outlined_panel(
            frame,
            card,
            pl_theme::RADIUS,
            pl_theme::ELEVATED,
            pl_theme::BORDER,
        );
        let style = state.canvas.style;
        let dark = pl_theme::current_theme() == pl_theme::Theme::Dark;
        let mut row_y = card.y + CARD_TOP_PAD;

        section_label(frame, card, row_y, "STROKE");
        let mut x = card.x + CARD_LEFT_PAD;
        for (index, &color) in STROKE_PALETTE.iter().enumerate() {
            let id = ids::canvas_prop_stroke(index);
            let rect = RectI::new(x, row_y + 18, 24, 24);
            swatch(
                frame,
                rect,
                id,
                Some(pl_canvas::theme::resolve_stroke(color, dark)),
                style.stroke == color,
                state.is_hovered(id),
            );
            x += 32;
        }
        row_y += ROW_STRIDE;

        section_label(frame, card, row_y, "BACKGROUND");
        let mut x = card.x + CARD_LEFT_PAD;
        for (index, &color) in FILL_PALETTE.iter().enumerate() {
            let id = ids::canvas_prop_fill(index);
            let rect = RectI::new(x, row_y + 18, 24, 24);
            swatch(
                frame,
                rect,
                id,
                pl_canvas::theme::resolve_fill(color, dark),
                style.fill == color,
                state.is_hovered(id),
            );
            x += 32;
        }
        row_y += ROW_STRIDE;

        section_label(frame, card, row_y, "STROKE WIDTH");
        let mut x = card.x + CARD_LEFT_PAD;
        for (index, &width) in WIDTH_PALETTE.iter().enumerate() {
            let id = ids::canvas_prop_width(index);
            let rect = RectI::new(x, row_y + 18, 32, 24);
            let label = ["S", "M", "L"][index];
            choice(
                frame,
                rect,
                id,
                label,
                (style.stroke_width - width).abs() < 0.01,
                state.is_hovered(id),
            );
            x += 36;
        }
        row_y += ROW_STRIDE;

        section_label(frame, card, row_y, "STROKE STYLE");
        let mut x = card.x + CARD_LEFT_PAD;
        for (index, dash) in StrokeStyle::ALL.iter().enumerate() {
            let id = ids::canvas_prop_dash(index);
            let rect = RectI::new(x, row_y + 18, 52, 24);
            let label = match dash {
                StrokeStyle::Solid => "Solid",
                StrokeStyle::Dashed => "Dash",
                StrokeStyle::Dotted => "Dot",
            };
            choice(
                frame,
                rect,
                id,
                label,
                style.stroke_style == *dash,
                state.is_hovered(id),
            );
            x += 56;
        }
        row_y += ROW_STRIDE;

        section_label(frame, card, row_y, "STROKE SHARPNESS");
        let mut x = card.x + CARD_LEFT_PAD;
        for (index, (label, rough)) in [("Rough", true), ("Sharp", false)].iter().enumerate() {
            let id = ids::canvas_prop_rough(index);
            let rect = RectI::new(x, row_y + 18, 76, 24);
            choice(
                frame,
                rect,
                id,
                label,
                style.roughness == *rough,
                state.is_hovered(id),
            );
            x += 80;
        }
        row_y += ROW_STRIDE;

        section_label(frame, card, row_y, "CORNERS");
        let mut x = card.x + CARD_LEFT_PAD;
        for (index, (label, round)) in [("Sharp", false), ("Round", true)].iter().enumerate() {
            let id = ids::canvas_prop_corner(index);
            let rect = RectI::new(x, row_y + 18, 76, 24);
            choice(
                frame,
                rect,
                id,
                label,
                style.roundness == *round,
                state.is_hovered(id),
            );
            x += 80;
        }
        row_y += ROW_STRIDE;

        section_label(frame, card, row_y, "OPACITY");
        let label_width =
            approx_text_width(&format!("{}%", style.opacity), pl_theme::FONT_META) as i32;
        text(
            frame,
            card.right() - CARD_LEFT_PAD - label_width,
            ink_baseline(row_y + 10, pl_theme::FONT_META),
            &format!("{}%", style.opacity),
            pl_theme::FONT_META,
            pl_theme::TEXT_SECONDARY,
        );
        let track = RectI::new(
            card.x + CARD_LEFT_PAD,
            row_y + 18,
            (card.width - CARD_LEFT_PAD * 2).max(40),
            22,
        );
        frame.round_rect(track, 4, pl_theme::INPUT);
        let filled =
            ((track.width - 10) as f32 * style.opacity.min(100) as f32 / 100.0).round() as i32;
        if filled > 0 {
            frame.round_rect(
                RectI::new(track.x + 5, track.y + 8, filled, 6),
                3,
                pl_theme::ACCENT,
            );
        }
        let knob_x = track.x + 5 + filled;
        frame.round_rect(
            RectI::new(knob_x - 5, track.y + 3, 12, 16),
            6,
            if state.is_hovered(ids::CANVAS_PROP_OPACITY) || state.canvas.opacity_drag {
                pl_theme::TEXT
            } else {
                pl_theme::TEXT_SECONDARY
            },
        );
        frame.hit_rect(ids::CANVAS_PROP_OPACITY, track);
        row_y += SLIDER_STRIDE;

        section_label(frame, card, row_y, "LAYERS");
        let mut x = card.x + CARD_LEFT_PAD;
        for (id, label) in [
            (ids::CANVAS_PROP_BACK, "Back"),
            (ids::CANVAS_PROP_FRONT, "Front"),
        ] {
            let rect = RectI::new(x, row_y + 18, 76, 24);
            let enabled = !state.canvas.selection.is_empty();
            choice(
                frame,
                rect,
                id,
                label,
                false,
                enabled && state.is_hovered(id),
            );
            x += 80;
        }
    }
    y + height + 8
}

fn section_label(frame: &mut Frame, card: RectI, y: i32, label: &str) {
    text(
        frame,
        card.x + CARD_LEFT_PAD,
        ink_baseline(y + 10, pl_theme::FONT_META - 1.0),
        label,
        pl_theme::FONT_META - 1.0,
        pl_theme::TEXT_MUTED,
    );
}

fn choice(frame: &mut Frame, rect: RectI, id: WidgetId, label: &str, active: bool, hovered: bool) {
    frame.round_rect(
        rect,
        pl_theme::RADIUS,
        if active {
            pl_theme::ACTIVE
        } else if hovered {
            pl_theme::HOVER
        } else {
            pl_theme::ELEVATED
        },
    );
    let x = rect.x
        + ((rect.width as f32 - approx_text_width(label, pl_theme::FONT_META)) / 2.0).round()
            as i32;
    text(
        frame,
        x,
        ink_baseline(rect.y + rect.height / 2, pl_theme::FONT_META),
        label,
        pl_theme::FONT_META,
        if active {
            pl_theme::ACCENT
        } else {
            pl_theme::TEXT
        },
    );
    frame.hit_rect(id, rect);
}

fn swatch(
    frame: &mut Frame,
    rect: RectI,
    id: WidgetId,
    color: Option<u32>,
    active: bool,
    hovered: bool,
) {
    frame.round_rect(
        rect,
        4,
        if active || hovered {
            pl_theme::ACTIVE
        } else {
            pl_theme::ELEVATED
        },
    );
    let inner = RectI::new(rect.x + 3, rect.y + 3, rect.width - 6, rect.height - 6);
    match color {
        Some(rgba) => frame.round_rect(inner, 2, Color::from_rgba_u32(rgba)),
        None => {
            frame.round_rect(inner, 2, pl_theme::PANEL);
            frame.smooth_line(
                inner.x as f32,
                inner.bottom() as f32,
                inner.right() as f32,
                inner.y as f32,
                1.0,
                pl_theme::TEXT_MUTED,
            );
        }
    }
    if active {
        frame.round_rect(rect, 4, pl_theme::ACCENT.with_alpha(50));
    }
    frame.hit_rect(id, rect);
}
