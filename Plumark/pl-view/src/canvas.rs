//! Excalidraw-style floating tool bar and bottom controls over the infinite canvas.

use pl_canvas::{Tool, FILL_PALETTE, STROKE_PALETTE, WIDTH_PALETTE};
use pl_core::{ids, AppState};
use pl_ui::primitives::{approx_text_width, ink_baseline, outlined_panel, text};
use rr_core::RectI;
use rr_frame::Frame;
use rr_text::TextMeasurer;

use crate::content_rect;

const TOP_TOOLBAR_HEIGHT: i32 = 44;
const TOP_BUTTON_WIDTH: i32 = 46;
const BOTTOM_BAR_HEIGHT: i32 = 30;

/// Drawable viewport of the infinite canvas: the full center content area.
pub fn canvas_viewport(state: &AppState) -> RectI {
    content_rect(state)
}

/// Whether a logical-pixel point falls inside the canvas viewport.
pub fn is_canvas_design_point(state: &AppState, point: (i32, i32)) -> bool {
    canvas_viewport(state).contains(point)
}

/// Draw the canvas and its floating tool bars, registering hit regions for all controls.
pub fn draw_canvas(frame: &mut Frame, state: &AppState, measurer: &mut dyn TextMeasurer) {
    let viewport = canvas_viewport(state);
    if viewport.width <= 0 || viewport.height <= 0 {
        return;
    }
    frame.hit_rect(ids::CANVAS_PANE, viewport);
    pl_canvas::draw_scene(frame, &state.canvas, viewport, measurer);
    draw_top_toolbar(frame, state, viewport);
    draw_bottom_controls(frame, state, viewport);
}

fn short_tool_label(tool: Tool) -> &'static str {
    match tool {
        Tool::Select => "Sel",
        Tool::Hand => "Hand",
        Tool::Rect => "Rect",
        Tool::Ellipse => "Oval",
        Tool::Diamond => "Dia",
        Tool::Arrow => "Arrow",
        Tool::Line => "Line",
        Tool::Freedraw => "Pen",
        Tool::Text => "Text",
    }
}

fn centered_label(frame: &mut Frame, rect: RectI, label: &str, size: f32, color: rr_core::Color) {
    let x = rect.x + ((rect.width as f32 - approx_text_width(label, size)) / 2.0).round() as i32;
    text(
        frame,
        x,
        ink_baseline(rect.y + rect.height / 2, size),
        label,
        size,
        color,
    );
}

fn draw_top_toolbar(frame: &mut Frame, state: &AppState, viewport: RectI) {
    let canvas = &state.canvas;
    let count = Tool::ALL.len() as i32;
    let inner_width = count * TOP_BUTTON_WIDTH + 10;
    if inner_width > viewport.width - 16 {
        return;
    }
    let x = viewport.x + (viewport.width - inner_width) / 2;
    let y = viewport.y + 10;
    let toolbar = RectI::new(x, y, inner_width, TOP_TOOLBAR_HEIGHT);
    outlined_panel(frame, toolbar, 10, pl_theme::ELEVATED, pl_theme::BORDER);

    let mut bx = x + 5;
    for (index, tool) in Tool::ALL.iter().enumerate() {
        let id = ids::canvas_tool(index);
        let active = canvas.tool == *tool;
        let hovered = state.is_hovered(id);
        let rect = RectI::new(bx, y + 5, TOP_BUTTON_WIDTH - 2, TOP_TOOLBAR_HEIGHT - 10);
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
        let color = if active {
            pl_theme::ACCENT
        } else {
            pl_theme::TEXT
        };
        centered_label(
            frame,
            RectI::new(rect.x, rect.y + 1, rect.width, 16),
            short_tool_label(*tool),
            pl_theme::FONT_HINT - 2.0,
            color,
        );
        centered_label(
            frame,
            RectI::new(rect.x, rect.y + 15, rect.width, 12),
            tool.shortcut(),
            pl_theme::FONT_META - 2.0,
            pl_theme::TEXT_MUTED,
        );
        frame.hit_rect(id, rect);
        bx += TOP_BUTTON_WIDTH;
    }
}

fn draw_bottom_controls(frame: &mut Frame, state: &AppState, viewport: RectI) {
    let canvas = &state.canvas;
    let y = viewport.bottom() - BOTTOM_BAR_HEIGHT - 10;
    if y < viewport.y + TOP_TOOLBAR_HEIGHT + 10 {
        return;
    }
    let items: Vec<(Option<rr_core::WidgetId>, String, bool)> = vec![
        (Some(ids::CANVAS_UNDO), "Undo".into(), canvas.can_undo()),
        (Some(ids::CANVAS_REDO), "Redo".into(), canvas.can_redo()),
        (Some(ids::CANVAS_ZOOM_OUT), "-".into(), false),
        (
            None,
            format!("{}%", (canvas.camera.zoom * 100.0).round() as i32),
            false,
        ),
        (Some(ids::CANVAS_ZOOM_IN), "+".into(), false),
        (Some(ids::CANVAS_FIT), "Fit".into(), false),
        (Some(ids::CANVAS_GRID), "Grid".into(), canvas.show_grid),
        (Some(ids::CANVAS_SAVE_JSON), "Save".into(), false),
        (Some(ids::CANVAS_LOAD_JSON), "Load".into(), false),
        (Some(ids::CANVAS_EMBED), "Embed".into(), false),
        (
            Some(ids::canvas_stroke(0)),
            "Stroke".into(),
            canvas.style.stroke == STROKE_PALETTE[0],
        ),
        (
            Some(ids::canvas_fill(0)),
            "Fill".into(),
            canvas.style.fill == FILL_PALETTE[0],
        ),
        (
            Some(ids::canvas_width(1)),
            format!("W{}", canvas.style.stroke_width.round() as i32),
            (canvas.style.stroke_width - WIDTH_PALETTE[1]).abs() < 0.01,
        ),
    ];

    let widths: Vec<i32> = items
        .iter()
        .map(|(_, label, _)| {
            (approx_text_width(label, pl_theme::FONT_META).ceil() as i32 + 12).max(26)
        })
        .collect();
    let total: i32 = widths.iter().sum::<i32>() + (items.len() as i32 - 1) * 3 + 10;
    let x0 = viewport.x + 10;
    let bar = RectI::new(x0, y, total.min(viewport.width - 20), BOTTOM_BAR_HEIGHT);
    outlined_panel(frame, bar, 8, pl_theme::ELEVATED, pl_theme::BORDER);

    let mut bx = x0 + 5;
    for ((id, label, active), width) in items.iter().zip(widths.iter()) {
        if bx + width > bar.right() - 4 {
            break;
        }
        let rect = RectI::new(bx, y + 3, *width, BOTTOM_BAR_HEIGHT - 6);
        let hovered = id.is_some_and(|hit| state.is_hovered(hit));
        frame.round_rect(
            rect,
            pl_theme::RADIUS,
            if *active {
                pl_theme::ACTIVE
            } else if hovered {
                pl_theme::HOVER
            } else {
                pl_theme::ELEVATED
            },
        );
        centered_label(
            frame,
            rect,
            label,
            pl_theme::FONT_META,
            if *active {
                pl_theme::ACCENT
            } else {
                pl_theme::TEXT
            },
        );
        if let Some(hit) = id {
            frame.hit_rect(*hit, rect);
        }
        bx += width + 3;
    }
}
