//! Self-drawn infinite-canvas toolbar and viewport layout.

use pl_canvas::{CanvasState, Tool, FILL_PALETTE, STROKE_PALETTE, WIDTH_PALETTE};
use pl_core::{ids, AppState};
use pl_ui::primitives::{approx_text_width, ink_baseline, text};
use rr_core::{Color, RectI};
use rr_frame::Frame;
use rr_text::TextMeasurer;

use crate::content_rect;

/// Height of the three compact toolbar rows above the canvas viewport.
const TOOLBAR_HEIGHT: i32 = 92;
const ROW_HEIGHT: i32 = 28;
const ROW_GAP: i32 = 3;

/// Drawable viewport of the infinite canvas in logical pixels.
pub fn canvas_viewport(state: &AppState) -> RectI {
    let content = content_rect(state);
    RectI::new(
        content.x,
        content.y + TOOLBAR_HEIGHT,
        content.width,
        (content.height - TOOLBAR_HEIGHT).max(0),
    )
}

/// Whether a logical-pixel point falls inside the canvas viewport (excluding the toolbar).
pub fn is_canvas_design_point(state: &AppState, point: (i32, i32)) -> bool {
    canvas_viewport(state).contains(point)
}

/// Draw the canvas and its toolbar, registering hit regions for the pane and controls.
pub fn draw_canvas(frame: &mut Frame, state: &AppState, measurer: &mut dyn TextMeasurer) {
    let content = content_rect(state);
    let toolbar = RectI::new(content.x, content.y, content.width, TOOLBAR_HEIGHT);
    let viewport = canvas_viewport(state);
    if viewport.width <= 0 || viewport.height <= 0 {
        return;
    }
    frame.hit_rect(ids::CANVAS_PANE, viewport);
    pl_canvas::draw_scene(frame, &state.canvas, viewport, measurer);
    draw_toolbar(frame, state, toolbar);
}

fn draw_toolbar(frame: &mut Frame, state: &AppState, toolbar: RectI) {
    let canvas: &CanvasState = &state.canvas;
    frame.rect(toolbar, pl_theme::PANEL);
    frame.smooth_line(
        toolbar.x as f32,
        (toolbar.y + toolbar.height - 1) as f32,
        (toolbar.x + toolbar.width) as f32,
        (toolbar.y + toolbar.height - 1) as f32,
        1.0,
        pl_theme::BORDER,
    );

    let button =
        |frame: &mut Frame, rect: RectI, id: rr_core::WidgetId, label: &str, active: bool| {
            let hovered = state.is_hovered(id);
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
            text(
                frame,
                rect.x
                    + ((rect.width as f32 - approx_text_width(label, pl_theme::FONT_META)) / 2.0)
                        .round() as i32,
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
        };

    let swatch = |frame: &mut Frame,
                  rect: RectI,
                  id: rr_core::WidgetId,
                  color: Option<u32>,
                  active: bool| {
        let hovered = state.is_hovered(id);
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
    };

    let x0 = toolbar.x + 8;
    let y0 = toolbar.y + 4;

    // Row 0: drawing tools and zoom indicator.
    let mut x = x0;
    for (index, tool) in Tool::ALL.iter().enumerate() {
        button(
            frame,
            RectI::new(x, y0, 44, ROW_HEIGHT),
            ids::canvas_tool(index),
            tool.label(),
            canvas.tool == *tool,
        );
        x += 46;
    }
    let zoom_text = format!("{}%", (canvas.camera.zoom * 100.0).round() as i32);
    text(
        frame,
        x + 8,
        ink_baseline(y0 + ROW_HEIGHT / 2, pl_theme::FONT_META),
        &zoom_text,
        pl_theme::FONT_META,
        pl_theme::TEXT_SECONDARY,
    );

    // Row 1: stroke colors, fill colors, widths, and edit actions.
    let y1 = y0 + ROW_HEIGHT + ROW_GAP;
    let mut x = x0;
    for (index, &color) in STROKE_PALETTE.iter().enumerate() {
        swatch(
            frame,
            RectI::new(x, y1, 20, ROW_HEIGHT),
            ids::canvas_stroke(index),
            Some(color),
            canvas.style.stroke == color,
        );
        x += 22;
    }
    x += 6;
    for (index, &color) in FILL_PALETTE.iter().enumerate() {
        swatch(
            frame,
            RectI::new(x, y1, 20, ROW_HEIGHT),
            ids::canvas_fill(index),
            color,
            canvas.style.fill == color,
        );
        x += 22;
    }
    x += 6;
    for (index, &width) in WIDTH_PALETTE.iter().enumerate() {
        button(
            frame,
            RectI::new(x, y1, 26, ROW_HEIGHT),
            ids::canvas_width(index),
            &format!("{}", index + 1),
            (canvas.style.stroke_width - width).abs() < 0.01,
        );
        x += 28;
    }
    x += 8;
    let edit_actions: [(rr_core::WidgetId, &str, bool); 4] = [
        (ids::CANVAS_UNDO, "Undo", canvas.can_undo()),
        (ids::CANVAS_REDO, "Redo", canvas.can_redo()),
        (ids::CANVAS_DELETE, "Del", !canvas.selection.is_empty()),
        (ids::CANVAS_DUPLICATE, "Dup", !canvas.selection.is_empty()),
    ];
    for (id, label, enabled) in edit_actions {
        let rect = RectI::new(x, y1, 40, ROW_HEIGHT);
        if enabled {
            button(frame, rect, id, label, false);
        } else {
            frame.round_rect(rect, pl_theme::RADIUS, pl_theme::ELEVATED);
            text(
                frame,
                rect.x + 6,
                ink_baseline(y1 + ROW_HEIGHT / 2, pl_theme::FONT_META),
                label,
                pl_theme::FONT_META,
                pl_theme::TEXT_FAINT,
            );
        }
        x += 42;
    }

    // Row 2: view and file actions.
    let y2 = y1 + ROW_HEIGHT + ROW_GAP;
    let mut x = x0;
    let actions: [(rr_core::WidgetId, &str, bool); 7] = [
        (ids::CANVAS_ZOOM_OUT, "-", false),
        (ids::CANVAS_ZOOM_IN, "+", false),
        (ids::CANVAS_FIT, "Fit", false),
        (ids::CANVAS_GRID, "Grid", canvas.show_grid),
        (ids::CANVAS_SAVE_JSON, "Save JSON", false),
        (ids::CANVAS_LOAD_JSON, "Load JSON", false),
        (ids::CANVAS_EMBED, "Embed in MD", false),
    ];
    for (id, label, active) in actions {
        let width = 32 + (label.len() as i32) * 6;
        button(
            frame,
            RectI::new(x, y2, width, ROW_HEIGHT),
            id,
            label,
            active,
        );
        x += width + 4;
    }
}
