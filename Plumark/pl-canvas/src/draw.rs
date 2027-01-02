//! Self-drawn canvas rendering using `rr_frame::Frame` primitives only.

use rr_core::{Color, RectI};
use rr_frame::Frame;
use rr_text::TextMeasurer;

use crate::geometry::{
    arrow_head_points, dash_segments, element_outline_for_scale, hatch_segments, kind_aabb,
    resize_handle_positions, rounded_rect_points_for_scale,
};
use crate::model::{
    CanvasCamera, CanvasDrag, CanvasElement, CanvasPreview, CanvasScene, ElementKind, FillStyle,
    Point, SnapAxis,
};
use crate::state::{build_element_kind, CanvasLinkEditor, CanvasState};

/// Draw the interactive infinite canvas into `viewport` (logical pixels).
pub fn draw_scene(
    frame: &mut Frame,
    canvas: &CanvasState,
    viewport: RectI,
    measurer: &mut dyn TextMeasurer,
    dark: bool,
) {
    draw_with_camera(
        frame,
        &canvas.scene,
        &canvas.camera,
        viewport,
        Some(canvas),
        false,
        measurer,
        dark,
    );
}

/// Draw a static, fitted preview of an embedded canvas scene.
pub fn draw_preview(
    frame: &mut Frame,
    preview: &CanvasPreview,
    rect: RectI,
    measurer: &mut dyn TextMeasurer,
    dark: bool,
) {
    draw_with_camera(
        frame,
        &preview.scene,
        &preview.camera,
        rect,
        None,
        true,
        measurer,
        dark,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_with_camera(
    frame: &mut Frame,
    scene: &CanvasScene,
    camera: &CanvasCamera,
    viewport: RectI,
    interactive: Option<&CanvasState>,
    preview: bool,
    measurer: &mut dyn TextMeasurer,
    dark: bool,
) {
    if viewport.width <= 0 || viewport.height <= 0 {
        return;
    }
    frame.push_clip(viewport);
    frame.rect(
        viewport,
        if preview {
            crate::theme::CODE_BLOCK_BG
        } else {
            crate::theme::INPUT
        },
    );
    if let Some(canvas) = interactive {
        if canvas.show_grid {
            draw_grid(frame, camera, viewport);
        }
    }

    // Visible indices come from the rstar R-tree, keeping CPU rasterization proportional to the viewport.
    let visible: Vec<usize> = match interactive {
        Some(canvas) => canvas.visible_indices(viewport),
        None => (0..scene.elements.len()).collect(),
    };
    for index in visible {
        if let Some(element) = scene.elements.get(index) {
            draw_element(
                frame,
                element,
                camera,
                measurer,
                interactive,
                viewport,
                dark,
            );
        }
    }

    if let Some(canvas) = interactive {
        draw_overlays(frame, canvas, viewport, measurer, dark);
    }
    frame.pop_clip();
}

fn draw_grid(frame: &mut Frame, camera: &CanvasCamera, viewport: RectI) {
    let mut step = 24.0_f64;
    while step * camera.zoom < 16.0 {
        step *= 2.0;
    }
    while step * camera.zoom > 48.0 {
        step *= 0.5;
    }
    let (lower, upper) = camera.world_viewport(viewport);
    let start_x = (lower[0] / step).floor() * step;
    let start_y = (lower[1] / step).floor() * step;
    let dot_color = crate::theme::BORDER;
    let mut x = start_x;
    let mut columns = 0;
    while x <= upper[0] && columns < 160 {
        let mut y = start_y;
        let mut rows = 0;
        while y <= upper[1] && rows < 120 {
            let p = camera.world_to_screen([x, y]);
            let sx = p[0].round() as i32;
            let sy = p[1].round() as i32;
            if viewport.contains((sx, sy)) {
                frame.rect(RectI::new(sx, sy, 2, 2), dot_color);
            }
            y += step;
            rows += 1;
        }
        x += step;
        columns += 1;
    }
}

fn transform(points: &[Point], camera: &CanvasCamera) -> Vec<(f32, f32)> {
    points
        .iter()
        .map(|p| {
            let s = camera.world_to_screen(*p);
            (s[0] as f32, s[1] as f32)
        })
        .collect()
}

fn draw_element(
    frame: &mut Frame,
    element: &CanvasElement,
    camera: &CanvasCamera,
    measurer: &mut dyn TextMeasurer,
    interactive: Option<&CanvasState>,
    viewport: RectI,
    dark: bool,
) {
    let zoom = camera.zoom as f32;
    let stroke = element.style.stroke_color(dark);
    let thickness = (element.style.stroke_width * zoom).clamp(0.75, 24.0);
    match &element.kind {
        ElementKind::Text {
            x,
            y,
            font_size,
            text,
            ..
        } => {
            let screen = camera.world_to_screen([*x, *y]);
            let size = (*font_size * zoom).clamp(6.0, 160.0);
            let mut display = text.clone();
            let mut preedit = String::new();
            let mut caret_offset = 0.0_f32;
            if let Some(canvas) = interactive {
                if let Some(editor) = canvas.text_editor() {
                    if editor.element_id == element.id {
                        display = editor.text.clone();
                        caret_offset = measurer.measure(
                            &display[..editor.cursor.min(display.len())],
                            size,
                            None,
                        );
                        preedit = canvas.preedit.clone();
                    }
                }
            }
            let baseline = screen[1].round() as i32 + (size * 0.95).round() as i32;
            if !display.is_empty() {
                frame.text_styled(
                    screen[0].round() as i32,
                    baseline,
                    display,
                    size,
                    stroke,
                    None,
                    5,
                    false,
                );
            }
            if !preedit.is_empty() {
                frame.text_styled(
                    (screen[0] + caret_offset as f64).round() as i32,
                    baseline,
                    &preedit,
                    size,
                    stroke,
                    None,
                    5,
                    false,
                );
            }
            if let Some(canvas) = interactive {
                if let Some(editor) = canvas.text_editor() {
                    if editor.element_id == element.id {
                        let cx = (screen[0]
                            + caret_offset as f64
                            + measurer.measure(&preedit, size, None) as f64)
                            as f32;
                        let top = screen[1] as f32;
                        let bottom = top + size * 1.15;
                        if viewport
                            .contains((cx.round() as i32, ((top + bottom) * 0.5).round() as i32))
                        {
                            frame.smooth_line(cx, top, cx, bottom, 1.5, crate::theme::ACCENT);
                        }
                    }
                }
            }
        }
        kind => {
            let outline = match kind {
                ElementKind::Rect { x, y, w, h } if element.style.roundness => {
                    let radius = (w.abs().min(h.abs()) * 0.15).clamp(4.0, 28.0);
                    rounded_rect_points_for_scale(*x, *y, *w, *h, radius, camera.zoom)
                }
                _ => element_outline_for_scale(kind, camera.zoom),
            };
            let screen = transform(&outline, camera);
            if let Some(fill) = element.style.fill_color(dark) {
                if matches!(
                    kind,
                    ElementKind::Rect { .. }
                        | ElementKind::Ellipse { .. }
                        | ElementKind::Diamond { .. }
                ) && screen.len() >= 3
                {
                    match element.style.fill_style {
                        FillStyle::Solid => frame.fill_polygon(&screen, fill),
                        FillStyle::Hachure => draw_hatch_fill(
                            frame,
                            &outline,
                            camera,
                            fill,
                            false,
                            element.style.stroke_width,
                        ),
                        FillStyle::CrossHatch => draw_hatch_fill(
                            frame,
                            &outline,
                            camera,
                            fill,
                            true,
                            element.style.stroke_width,
                        ),
                    }
                }
            }
            let dash = element.style.stroke_style.dash().map(|(d, g)| {
                let scale = (element.style.stroke_width / 2.0).max(1.0);
                (d * scale, g * scale)
            });
            for (a, b) in dash_segments(&outline, dash) {
                let sa = camera.world_to_screen(a);
                let sb = camera.world_to_screen(b);
                frame.smooth_line(
                    sa[0] as f32,
                    sa[1] as f32,
                    sb[0] as f32,
                    sb[1] as f32,
                    thickness,
                    stroke,
                );
            }
            if let ElementKind::Arrow { start, end } = kind {
                let size = (14.0 / camera.zoom.max(0.25)).max(8.0);
                let head = transform(&arrow_head_points(*start, *end, size), camera);
                if head.len() >= 3 {
                    frame.fill_polygon(&head[0..3], stroke);
                }
            }
        }
    }
    if element.link.is_some() {
        let (_, upper) = kind_aabb(&element.kind);
        let corner = camera.world_to_screen(upper);
        let x = corner[0].round() as i32 + 5;
        let y = corner[1].round() as i32 + 5;
        if viewport.contains((x, y)) {
            frame.round_rect(RectI::new(x - 4, y - 4, 8, 8), 4, crate::theme::ACCENT);
        }
    }
}

fn draw_hatch_fill(
    frame: &mut Frame,
    outline: &[Point],
    camera: &CanvasCamera,
    color: Color,
    cross: bool,
    stroke_width: f32,
) {
    let spacing = 8.0 + stroke_width as f64 * 2.0;
    let thickness = (stroke_width * camera.zoom as f32 * 0.55).clamp(0.75, 8.0);
    let mut angles = vec![std::f64::consts::FRAC_PI_4];
    if cross {
        angles.push(3.0 * std::f64::consts::FRAC_PI_4);
    }
    for angle in angles {
        for (a, b) in hatch_segments(outline, spacing, angle) {
            let sa = camera.world_to_screen(a);
            let sb = camera.world_to_screen(b);
            frame.smooth_line(
                sa[0] as f32,
                sa[1] as f32,
                sb[0] as f32,
                sb[1] as f32,
                thickness,
                color,
            );
        }
    }
}

fn draw_overlays(
    frame: &mut Frame,
    canvas: &CanvasState,
    viewport: RectI,
    measurer: &mut dyn TextMeasurer,
    dark: bool,
) {
    let accent = crate::theme::ACCENT;
    if let Some(bounds) = canvas.selection_bounds() {
        let screen = canvas.camera.world_rect_to_screen(bounds);
        let dash: Vec<Point> = vec![
            [screen.x as f64, screen.y as f64],
            [(screen.x + screen.width) as f64, screen.y as f64],
            [
                (screen.x + screen.width) as f64,
                (screen.y + screen.height) as f64,
            ],
            [screen.x as f64, (screen.y + screen.height) as f64],
            [screen.x as f64, screen.y as f64],
        ];
        for (a, b) in dash_segments(&dash, Some((6.0, 4.0))) {
            frame.smooth_line(
                a[0] as f32,
                a[1] as f32,
                b[0] as f32,
                b[1] as f32,
                1.25,
                accent,
            );
        }
        if canvas.selection.len() == 1 {
            if let Some(element) = canvas.scene.get(canvas.selection[0]) {
                for (_, world) in resize_handle_positions(&element.kind) {
                    let p = canvas.camera.world_to_screen(world);
                    let x = p[0].round() as i32;
                    let y = p[1].round() as i32;
                    if viewport.contains((x, y)) {
                        frame.round_rect(RectI::new(x - 4, y - 4, 8, 8), 2, accent);
                        frame.round_rect(RectI::new(x - 2, y - 2, 4, 4), 1, Color::WHITE);
                    }
                }
            }
        }
    }
    draw_snap_guides(frame, canvas);
    match &canvas.drag {
        CanvasDrag::Marquee { start, current, .. } => {
            let rect = canvas.camera.world_rect_to_screen((*start, *current));
            frame.rect(rect, crate::theme::MARQUEE_FILL);
            let dash: Vec<Point> = vec![
                [rect.x as f64, rect.y as f64],
                [(rect.x + rect.width) as f64, rect.y as f64],
                [(rect.x + rect.width) as f64, (rect.y + rect.height) as f64],
                [rect.x as f64, (rect.y + rect.height) as f64],
                [rect.x as f64, rect.y as f64],
            ];
            for (a, b) in dash_segments(&dash, Some((5.0, 4.0))) {
                frame.smooth_line(
                    a[0] as f32,
                    a[1] as f32,
                    b[0] as f32,
                    b[1] as f32,
                    1.25,
                    accent,
                );
            }
        }
        CanvasDrag::Draw {
            tool,
            start,
            current,
            points,
        } => {
            if let Some(kind) = build_element_kind(*tool, *start, *current, points) {
                let preview = CanvasElement::new(0, kind, canvas.style.element_style());
                draw_element(
                    frame,
                    &preview,
                    &canvas.camera,
                    measurer,
                    None,
                    viewport,
                    dark,
                );
            }
        }
        _ => {}
    }
    if let Some(editor) = &canvas.link_editor {
        draw_link_editor(frame, editor, viewport, measurer);
    }
}

/// Draw Excalidraw-style alignment guides and snap-point crosses for the active drag.
fn draw_snap_guides(frame: &mut Frame, canvas: &CanvasState) {
    if canvas.snap_guides.is_empty() {
        return;
    }
    let moving = match &canvas.drag {
        CanvasDrag::Move { .. } => canvas.selection_bounds(),
        CanvasDrag::Resize { element_id, .. } => canvas
            .scene
            .get(*element_id)
            .map(|element| kind_aabb(&element.kind)),
        _ => None,
    };
    let color = crate::theme::SNAP_GUIDE;
    for guide in &canvas.snap_guides {
        let mut min = match guide.axis {
            SnapAxis::Vertical => guide.reference.0[1],
            SnapAxis::Horizontal => guide.reference.0[0],
        };
        let mut max = match guide.axis {
            SnapAxis::Vertical => guide.reference.1[1],
            SnapAxis::Horizontal => guide.reference.1[0],
        };
        if let Some((lower, upper)) = moving {
            let (move_min, move_max) = match guide.axis {
                SnapAxis::Vertical => (lower[1], upper[1]),
                SnapAxis::Horizontal => (lower[0], upper[0]),
            };
            min = min.min(move_min);
            max = max.max(move_max);
        }
        match guide.axis {
            SnapAxis::Vertical => {
                let start = canvas.camera.world_to_screen([guide.position, min]);
                let end = canvas.camera.world_to_screen([guide.position, max]);
                frame.smooth_line(
                    start[0] as f32,
                    start[1] as f32,
                    end[0] as f32,
                    end[1] as f32,
                    1.0,
                    color,
                );
                for y in snap_anchor_coords(moving, guide.reference, SnapAxis::Vertical) {
                    let point = canvas.camera.world_to_screen([guide.position, y]);
                    draw_snap_cross(frame, point[0], point[1], color);
                }
            }
            SnapAxis::Horizontal => {
                let start = canvas.camera.world_to_screen([min, guide.position]);
                let end = canvas.camera.world_to_screen([max, guide.position]);
                frame.smooth_line(
                    start[0] as f32,
                    start[1] as f32,
                    end[0] as f32,
                    end[1] as f32,
                    1.0,
                    color,
                );
                for x in snap_anchor_coords(moving, guide.reference, SnapAxis::Horizontal) {
                    let point = canvas.camera.world_to_screen([x, guide.position]);
                    draw_snap_cross(frame, point[0], point[1], color);
                }
            }
        }
    }
}

/// World coordinates along the perpendicular axis where both elements have edges and centers.
fn snap_anchor_coords(
    moving: Option<(Point, Point)>,
    reference: (Point, Point),
    axis: SnapAxis,
) -> Vec<f64> {
    let mut values = Vec::new();
    let mut push = |value: f64| {
        if !values
            .iter()
            .any(|existing: &f64| (existing - value).abs() < 0.01)
        {
            values.push(value);
        }
    };
    for (lower, upper) in moving.into_iter().chain(std::iter::once(reference)) {
        let (min, max) = match axis {
            SnapAxis::Vertical => (lower[1], upper[1]),
            SnapAxis::Horizontal => (lower[0], upper[0]),
        };
        push(min);
        push((min + max) * 0.5);
        push(max);
    }
    values
}

fn draw_snap_cross(frame: &mut Frame, x: f64, y: f64, color: Color) {
    let size = 3.0_f64;
    frame.smooth_line(
        (x - size) as f32,
        (y - size) as f32,
        (x + size) as f32,
        (y + size) as f32,
        1.0,
        color,
    );
    frame.smooth_line(
        (x - size) as f32,
        (y + size) as f32,
        (x + size) as f32,
        (y - size) as f32,
        1.0,
        color,
    );
}

fn draw_link_editor(
    frame: &mut Frame,
    editor: &CanvasLinkEditor,
    viewport: RectI,
    measurer: &mut dyn TextMeasurer,
) {
    let width = (viewport.width - 40).clamp(160, 380);
    let panel = RectI::new(
        viewport.x + (viewport.width - width) / 2,
        viewport.bottom() - 86,
        width,
        34,
    );
    frame.round_rect(
        RectI::new(panel.x - 1, panel.y - 1, panel.width + 2, panel.height + 2),
        9,
        crate::theme::BORDER,
    );
    frame.round_rect(panel, 8, crate::theme::ELEVATED);
    let text_x = panel.x + 12;
    let baseline = panel.y + 22;
    if editor.text.is_empty() {
        frame.text(
            text_x,
            baseline,
            "Paste link, Enter to save, Esc to cancel",
            13.0,
            crate::theme::TEXT_MUTED,
            None,
        );
    } else {
        frame.text(
            text_x,
            baseline,
            editor.text.clone(),
            13.0,
            crate::theme::TEXT,
            None,
        );
    }
    let caret_x = text_x
        + if editor.text.is_empty() {
            0
        } else {
            measurer.measure(&editor.text, 13.0, None) as i32
        };
    frame.smooth_line(
        caret_x as f32,
        panel.y as f32 + 8.0,
        caret_x as f32,
        panel.y as f32 + 27.0,
        1.4,
        crate::theme::ACCENT,
    );
}
