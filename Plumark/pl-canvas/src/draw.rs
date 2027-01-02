//! Self-drawn canvas rendering using `rr_frame::Frame` primitives only.

use rr_core::{Color, RectI};
use rr_frame::Frame;
use rr_text::TextMeasurer;

use crate::geometry::{
    arrow_head_points, dash_segments, element_outline, resize_handle_positions,
    rounded_rect_points, sketch_points,
};
use crate::model::{
    CanvasCamera, CanvasDrag, CanvasElement, CanvasPreview, CanvasScene, ElementKind, Point,
};
use crate::state::{build_element_kind, CanvasState};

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
            let mut outline = match kind {
                ElementKind::Rect { x, y, w, h } if element.style.roundness => {
                    let radius = (w.abs().min(h.abs()) * 0.15).clamp(4.0, 28.0);
                    rounded_rect_points(*x, *y, *w, *h, radius)
                }
                _ => element_outline(kind),
            };
            if element.style.roughness && !matches!(kind, ElementKind::Freedraw { .. }) {
                outline = sketch_points(&outline, element.id, 0.55);
            }
            let screen = transform(&outline, camera);
            if let Some(fill) = element.style.fill_color(dark) {
                if matches!(
                    kind,
                    ElementKind::Rect { .. }
                        | ElementKind::Ellipse { .. }
                        | ElementKind::Diamond { .. }
                ) && screen.len() >= 3
                {
                    frame.fill_polygon(&screen, fill);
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
    match &canvas.drag {
        CanvasDrag::Marquee { start, current, .. } => {
            let rect = canvas.camera.world_rect_to_screen((*start, *current));
            frame.rect(rect, crate::theme::SELECTION_DIM);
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
}
