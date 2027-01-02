//! Excalidraw-style canvas properties card shown at the top of the Related panel.

use crate::icons::{self, Icon};
use crate::primitives::{approx_text_width, ink_baseline, outlined_panel, text};
use pl_canvas::{FillStyle, StrokeStyle, FILL_PALETTE, STROKE_PALETTE, WIDTH_PALETTE};
use pl_core::{ids, AppState};
use rr_core::{Color, RectI, WidgetId};
use rr_frame::Frame;

/// Stride of a labelled row (label + control + gap).
const ROW_STRIDE: i32 = 50;
/// Height of the opacity slider row: track plus the 0/100 scale labels beneath it.
const SLIDER_STRIDE: i32 = 56;
const CARD_TOP_PAD: i32 = 8;
const CARD_LEFT_PAD: i32 = 12;
/// Vertical offset of the control inside a row, below the section label.
const CONTROL_Y_OFFSET: i32 = 18;
const ICON_BUTTON: i32 = 28;
const ICON_GAP: i32 = 6;
const ICON_SIZE: i32 = 18;
/// Row index of the opacity slider within the card.
const OPACITY_ROW: i32 = 6;

/// Slider track rectangle in screen coordinates, shared by drawing and drag handling.
pub fn opacity_slider_rect(list_rect: RectI, related_scroll_y: i32) -> RectI {
    let card_y = list_rect.y - related_scroll_y;
    let slider_y = card_y + CARD_TOP_PAD + ROW_STRIDE * OPACITY_ROW + CONTROL_Y_OFFSET;
    RectI::new(
        list_rect.x + CARD_LEFT_PAD,
        slider_y,
        (list_rect.width - CARD_LEFT_PAD * 2).max(40),
        20,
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
        let has_selection = !state.canvas.selection.is_empty();
        let single_selection = state.canvas.selection.len() == 1;
        let mut row_y = card.y + CARD_TOP_PAD;

        section_label(frame, card, row_y, "STROKE");
        let mut x = card.x + CARD_LEFT_PAD;
        for (index, &color) in STROKE_PALETTE.iter().enumerate() {
            let id = ids::canvas_prop_stroke(index);
            let rect = RectI::new(x, row_y + CONTROL_Y_OFFSET, 24, 24);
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
            let rect = RectI::new(x, row_y + CONTROL_Y_OFFSET, 24, 24);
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

        section_label(frame, card, row_y, "FILL STYLE");
        let mut x = card.x + CARD_LEFT_PAD;
        for (index, fill_style) in FillStyle::ALL.iter().enumerate() {
            let id = ids::canvas_prop_fill_style(index);
            let rect = RectI::new(x, row_y + CONTROL_Y_OFFSET, ICON_BUTTON, ICON_BUTTON);
            let icon = match fill_style {
                FillStyle::Hachure => Icon::CanvasFillHachure,
                FillStyle::CrossHatch => Icon::CanvasFillCross,
                FillStyle::Solid => Icon::CanvasFillSolid,
            };
            icon_button(
                frame,
                rect,
                id,
                icon,
                style.fill_style == *fill_style,
                true,
                state.is_hovered(id),
            );
            x += ICON_BUTTON + ICON_GAP;
        }
        row_y += ROW_STRIDE;

        section_label(frame, card, row_y, "STROKE WIDTH");
        let mut x = card.x + CARD_LEFT_PAD;
        for (index, &width) in WIDTH_PALETTE.iter().enumerate() {
            let id = ids::canvas_prop_width(index);
            let rect = RectI::new(x, row_y + CONTROL_Y_OFFSET, ICON_BUTTON, ICON_BUTTON);
            let icon = match index {
                0 => Icon::CanvasWidthSmall,
                1 => Icon::CanvasWidthMedium,
                _ => Icon::CanvasWidthLarge,
            };
            icon_button(
                frame,
                rect,
                id,
                icon,
                (style.stroke_width - width).abs() < 0.01,
                true,
                state.is_hovered(id),
            );
            x += ICON_BUTTON + ICON_GAP;
        }
        row_y += ROW_STRIDE;

        section_label(frame, card, row_y, "STROKE STYLE");
        let mut x = card.x + CARD_LEFT_PAD;
        for (index, dash) in StrokeStyle::ALL.iter().enumerate() {
            let id = ids::canvas_prop_dash(index);
            let rect = RectI::new(x, row_y + CONTROL_Y_OFFSET, ICON_BUTTON, ICON_BUTTON);
            let icon = match dash {
                StrokeStyle::Solid => Icon::CanvasDashSolid,
                StrokeStyle::Dashed => Icon::CanvasDashDashed,
                StrokeStyle::Dotted => Icon::CanvasDashDotted,
            };
            icon_button(
                frame,
                rect,
                id,
                icon,
                style.stroke_style == *dash,
                true,
                state.is_hovered(id),
            );
            x += ICON_BUTTON + ICON_GAP;
        }
        row_y += ROW_STRIDE;

        section_label(frame, card, row_y, "CORNERS");
        let mut x = card.x + CARD_LEFT_PAD;
        for (index, (icon, round)) in [
            (Icon::CanvasCornerSharp, false),
            (Icon::CanvasCornerRound, true),
        ]
        .into_iter()
        .enumerate()
        {
            let id = ids::canvas_prop_corner(index);
            let rect = RectI::new(x, row_y + CONTROL_Y_OFFSET, ICON_BUTTON, ICON_BUTTON);
            icon_button(
                frame,
                rect,
                id,
                icon,
                style.roundness == round,
                true,
                state.is_hovered(id),
            );
            x += ICON_BUTTON + ICON_GAP;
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
            row_y + CONTROL_Y_OFFSET,
            (card.width - CARD_LEFT_PAD * 2).max(40),
            20,
        );
        frame.round_rect(track, 4, pl_theme::INPUT);
        let filled =
            ((track.width - 10) as f32 * style.opacity.min(100) as f32 / 100.0).round() as i32;
        if filled > 0 {
            frame.round_rect(
                RectI::new(track.x + 5, track.y + 7, filled, 6),
                3,
                pl_theme::ACCENT,
            );
        }
        let knob_x = track.x + 5 + filled;
        frame.round_rect(
            RectI::new(knob_x - 5, track.y + 2, 12, 16),
            6,
            if state.is_hovered(ids::CANVAS_PROP_OPACITY) || state.canvas.opacity_drag {
                pl_theme::TEXT
            } else {
                pl_theme::TEXT_SECONDARY
            },
        );
        frame.hit_rect(ids::CANVAS_PROP_OPACITY, track);
        let tick_font = pl_theme::FONT_META - 3.0;
        let tick_y = track.bottom() + 8;
        text(
            frame,
            track.x,
            ink_baseline(tick_y, tick_font),
            "0",
            tick_font,
            pl_theme::TEXT_MUTED,
        );
        let max_label = "100";
        let max_width = approx_text_width(max_label, tick_font) as i32;
        text(
            frame,
            track.right() - max_width,
            ink_baseline(tick_y, tick_font),
            max_label,
            tick_font,
            pl_theme::TEXT_MUTED,
        );
        row_y += SLIDER_STRIDE;

        section_label(frame, card, row_y, "LAYERS");
        let mut x = card.x + CARD_LEFT_PAD;
        for (id, icon) in [
            (ids::CANVAS_PROP_BACK, Icon::CanvasLayerBack),
            (ids::CANVAS_PROP_BACKWARD, Icon::CanvasLayerBackward),
            (ids::CANVAS_PROP_FORWARD, Icon::CanvasLayerForward),
            (ids::CANVAS_PROP_FRONT, Icon::CanvasLayerFront),
        ] {
            let rect = RectI::new(x, row_y + CONTROL_Y_OFFSET, ICON_BUTTON, ICON_BUTTON);
            icon_button(
                frame,
                rect,
                id,
                icon,
                false,
                has_selection,
                has_selection && state.is_hovered(id),
            );
            x += ICON_BUTTON + ICON_GAP;
        }
        row_y += ROW_STRIDE;

        section_label(frame, card, row_y, "ACTIONS");
        let link_active = single_selection
            && state
                .canvas
                .scene
                .get(state.canvas.selection[0])
                .is_some_and(|element| element.link.is_some());
        let mut x = card.x + CARD_LEFT_PAD;
        for (id, icon, active, enabled) in [
            (
                ids::CANVAS_PROP_ACTION_DUPLICATE,
                Icon::Copy,
                false,
                has_selection,
            ),
            (
                ids::CANVAS_PROP_ACTION_DELETE,
                Icon::CanvasDelete,
                false,
                has_selection,
            ),
            (
                ids::CANVAS_PROP_ACTION_LINK,
                Icon::Link,
                link_active,
                single_selection,
            ),
        ] {
            let rect = RectI::new(x, row_y + CONTROL_Y_OFFSET, ICON_BUTTON, ICON_BUTTON);
            icon_button(
                frame,
                rect,
                id,
                icon,
                active,
                enabled,
                enabled && state.is_hovered(id),
            );
            x += ICON_BUTTON + ICON_GAP;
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

fn icon_button(
    frame: &mut Frame,
    rect: RectI,
    id: WidgetId,
    icon: Icon,
    active: bool,
    enabled: bool,
    hovered: bool,
) {
    let background = if active && enabled {
        pl_theme::ACTIVE
    } else if enabled && hovered {
        pl_theme::HOVER
    } else {
        pl_theme::ELEVATED
    };
    frame.round_rect(rect, pl_theme::RADIUS, background);
    let color = if !enabled {
        pl_theme::TEXT_MUTED
    } else if active {
        pl_theme::ACCENT
    } else {
        pl_theme::TEXT
    };
    icons::draw_centered(frame, icon, rect, ICON_SIZE, color);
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
        None => draw_checkerboard(frame, inner),
    }
    if active {
        frame.round_rect(rect, 4, pl_theme::ACCENT.with_alpha(50));
    }
    frame.hit_rect(id, rect);
}

/// Draw a checkerboard pattern to represent a transparent fill.
fn draw_checkerboard(frame: &mut Frame, inner: RectI) {
    const CELL: i32 = 6;
    frame.round_rect(inner, 2, pl_theme::PANEL);
    frame.push_clip(inner);
    let mut row = 0;
    let mut y = inner.y;
    while y < inner.bottom() {
        let mut col = 0;
        let mut x = inner.x;
        while x < inner.right() {
            if (row + col) % 2 == 1 {
                let width = CELL.min(inner.right() - x);
                let height = CELL.min(inner.bottom() - y);
                frame.rect(RectI::new(x, y, width, height), pl_theme::INPUT);
            }
            x += CELL;
            col += 1;
        }
        y += CELL;
        row += 1;
    }
    frame.pop_clip();
}
