//! Pure geometry helpers: outlines, hit tests, dashed lines, resizing, and sketchy jitter.

use crate::model::{CanvasElement, CanvasScene, ElementKind, Point, ResizeHandle};

/// Smallest allowed width/height for a resized box element, in world units.
pub const MIN_ELEMENT_SIZE: f64 = 4.0;

/// Compute the axis-aligned bounding box of an element, including half its stroke width.
pub fn element_aabb(element: &CanvasElement) -> (Point, Point) {
    let pad = element.style.stroke_width.max(1.0) as f64 * 0.5;
    let (mut lower, mut upper) = kind_aabb(&element.kind);
    lower[0] -= pad;
    lower[1] -= pad;
    upper[0] += pad;
    upper[1] += pad;
    (lower, upper)
}

/// Bounding box of the raw element geometry without stroke padding.
pub fn kind_aabb(kind: &ElementKind) -> (Point, Point) {
    match kind {
        ElementKind::Rect { x, y, w, h }
        | ElementKind::Ellipse { x, y, w, h }
        | ElementKind::Diamond { x, y, w, h } => {
            ([x.min(x + w), y.min(y + h)], [x.max(x + w), y.max(y + h)])
        }
        ElementKind::Line { start, end } | ElementKind::Arrow { start, end } => (
            [start[0].min(end[0]), start[1].min(end[1])],
            [start[0].max(end[0]), start[1].max(end[1])],
        ),
        ElementKind::Freedraw { points } => aabb_of_points(points),
        ElementKind::Text {
            x,
            y,
            width,
            height,
            ..
        } => ([*x, *y], [x + width, y + height]),
    }
}

/// Axis-aligned bounding box of a non-empty point slice.
pub fn aabb_of_points(points: &[Point]) -> (Point, Point) {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for p in points {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    if !points.is_empty() {
        ([min_x, min_y], [max_x, max_y])
    } else {
        ([0.0, 0.0], [0.0, 0.0])
    }
}

/// Union bounding box of every element in `scene`, or `None` when empty.
pub fn scene_bounds(scene: &CanvasScene) -> Option<(Point, Point)> {
    let mut result: Option<(Point, Point)> = None;
    for element in &scene.elements {
        let (lower, upper) = element_aabb(element);
        result = Some(match result {
            None => (lower, upper),
            Some((old_lower, old_upper)) => (
                [old_lower[0].min(lower[0]), old_lower[1].min(lower[1])],
                [old_upper[0].max(upper[0]), old_upper[1].max(upper[1])],
            ),
        });
    }
    result
}

/// Sample a closed or open polyline approximating `kind`.
pub fn element_outline(kind: &ElementKind) -> Vec<Point> {
    match kind {
        ElementKind::Rect { x, y, w, h } => {
            vec![[*x, *y], [x + w, *y], [x + w, y + h], [*x, y + h], [*x, *y]]
        }
        ElementKind::Ellipse { x, y, w, h } => ellipse_points(*x, *y, *w, *h, 40),
        ElementKind::Diamond { x, y, w, h } => {
            let cx = x + w * 0.5;
            let cy = y + h * 0.5;
            vec![[cx, *y], [x + w, cy], [cx, y + h], [*x, cy], [cx, *y]]
        }
        ElementKind::Line { start, end } | ElementKind::Arrow { start, end } => {
            vec![*start, *end]
        }
        ElementKind::Freedraw { points } => points.clone(),
        ElementKind::Text { .. } => Vec::new(),
    }
}

/// Closed polygon approximating a rectangle with rounded corners.
pub fn rounded_rect_points(x: f64, y: f64, w: f64, h: f64, radius: f64) -> Vec<Point> {
    rounded_rect_points_for_scale(x, y, w, h, radius, 1.0)
}

/// Closed polygon approximating a rectangle with rounded corners, refining corner arcs
/// so their chords stay a couple of pixels long at the given screen scale.
pub fn rounded_rect_points_for_scale(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
    scale: f64,
) -> Vec<Point> {
    let (left, top) = (x.min(x + w), y.min(y + h));
    let (right, bottom) = (x.max(x + w), y.max(y + h));
    let r = radius.clamp(0.0, (right - left).min(bottom - top) * 0.5);
    if r < 0.5 {
        return vec![
            [left, top],
            [right, top],
            [right, bottom],
            [left, bottom],
            [left, top],
        ];
    }
    let corners = [
        ([right - r, top + r], -std::f64::consts::FRAC_PI_2, 0.0),
        ([right - r, bottom - r], 0.0, std::f64::consts::FRAC_PI_2),
        (
            [left + r, bottom - r],
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
        ),
        (
            [left + r, top + r],
            std::f64::consts::PI,
            3.0 * std::f64::consts::FRAC_PI_2,
        ),
    ];
    let scale = scale.max(0.01);
    let arc_length = std::f64::consts::FRAC_PI_2 * r * scale;
    let segments = ((arc_length / 2.5).ceil() as usize).clamp(6, 96);
    let mut points = Vec::with_capacity((segments + 1) * 4 + 1);
    for (center, start, end) in corners {
        for i in 0..=segments {
            let a = start + (end - start) * i as f64 / segments as f64;
            points.push([center[0] + r * a.cos(), center[1] + r * a.sin()]);
        }
    }
    if let Some(first) = points.first().copied() {
        points.push(first);
    }
    points
}

/// Outline for drawing at a given screen scale: curved shapes get dense enough sampling
/// for their chords to stay under a few screen pixels, so ellipses look round at any zoom.
pub fn element_outline_for_scale(kind: &ElementKind, scale: f64) -> Vec<Point> {
    match kind {
        ElementKind::Ellipse { x, y, w, h } => {
            let scale = scale.max(0.01);
            let rx = w.abs() * 0.5 * scale;
            let ry = h.abs() * 0.5 * scale;
            // Ramanujan's ellipse perimeter approximation in screen pixels.
            let perimeter = std::f64::consts::PI
                * (3.0 * (rx + ry) - ((3.0 * rx + ry) * (rx + 3.0 * ry)).max(0.0).sqrt());
            let segments = ((perimeter / 2.5).ceil() as usize).clamp(64, 720);
            ellipse_points(*x, *y, *w, *h, segments)
        }
        _ => element_outline(kind),
    }
}

/// Closed polygon points for an ellipse.
pub fn ellipse_points(x: f64, y: f64, w: f64, h: f64, segments: usize) -> Vec<Point> {
    let segments = segments.max(8);
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let rx = w.abs() * 0.5;
    let ry = h.abs() * 0.5;
    let mut points = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let angle = std::f64::consts::TAU * i as f64 / segments as f64;
        points.push([cx + rx * angle.cos(), cy + ry * angle.sin()]);
    }
    points
}

/// Closed polygon points for an arrow head at `end` pointing away from `start`.
pub fn arrow_head_points(start: Point, end: Point, size: f64) -> Vec<Point> {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let len = dx.hypot(dy);
    if len < 1e-6 {
        return Vec::new();
    }
    let ux = dx / len;
    let uy = dy / len;
    let size = size.min(len * 0.5).max(4.0);
    let wing = size * 0.45;
    let bx = end[0] - ux * size;
    let by = end[1] - uy * size;
    vec![
        end,
        [bx - uy * wing, by + ux * wing],
        [bx + uy * wing, by - ux * wing],
        end,
    ]
}

/// Shortest distance from `p` to the segment `a`-`b`.
pub fn distance_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-12 {
        return (p[0] - a[0]).hypot(p[1] - a[1]);
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len_sq).clamp(0.0, 1.0);
    (p[0] - (a[0] + t * dx)).hypot(p[1] - (a[1] + t * dy))
}

/// Even-odd point-in-polygon test.
pub fn point_in_polygon(p: Point, polygon: &[Point]) -> bool {
    let mut inside = false;
    for pair in polygon.windows(2) {
        let a = pair[0];
        let b = pair[1];
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if p[0] < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// True when `p` lies on the outline of `polygon` within `tolerance`.
pub fn point_near_polyline(p: Point, polygon: &[Point], tolerance: f64) -> bool {
    polygon
        .windows(2)
        .any(|pair| distance_to_segment(p, pair[0], pair[1]) <= tolerance)
}

/// Exact hit test of an element in world coordinates; `tolerance` is in world units.
pub fn hit_element(element: &CanvasElement, p: Point, tolerance: f64) -> bool {
    let tol = tolerance.max(element.style.stroke_width as f64 * 0.5);
    match &element.kind {
        ElementKind::Rect { x, y, w, h } => {
            let poly = element_outline(&element.kind);
            let (lower, upper) = ([x.min(x + w), y.min(y + h)], [x.max(x + w), y.max(y + h)]);
            let expanded = [
                [lower[0] - tol, lower[1] - tol],
                [upper[0] + tol, upper[1] + tol],
                [upper[0] + tol, lower[1] - tol],
                [lower[0] - tol, upper[1] + tol],
                [lower[0] - tol, lower[1] - tol],
            ];
            if element.style.fill.is_some() && point_in_polygon(p, &expanded) {
                return true;
            }
            point_near_polyline(p, &poly, tol)
        }
        ElementKind::Ellipse { x, y, w, h } => {
            let rx = (w.abs() * 0.5 + tol).max(1.0);
            let ry = (h.abs() * 0.5 + tol).max(1.0);
            let cx = x + w * 0.5;
            let cy = y + h * 0.5;
            let nx = (p[0] - cx) / rx;
            let ny = (p[1] - cy) / ry;
            let norm = nx * nx + ny * ny;
            let outer = ((rx + tol) / rx).max((ry + tol) / ry);
            if element.style.fill.is_some() {
                norm <= outer * outer
            } else {
                let inner = ((rx - tol).max(1.0) / rx).min((ry - tol).max(1.0) / ry);
                norm <= outer * outer && norm >= inner * inner
            }
        }
        ElementKind::Diamond { .. } => {
            let poly = element_outline(&element.kind);
            (element.style.fill.is_some() && point_in_polygon(p, &poly))
                || point_near_polyline(p, &poly, tol)
        }
        ElementKind::Line { start, end } | ElementKind::Arrow { start, end } => {
            distance_to_segment(p, *start, *end) <= tol
        }
        ElementKind::Freedraw { points } => {
            if points.len() == 1 {
                (p[0] - points[0][0]).hypot(p[1] - points[0][1]) <= tol
            } else {
                point_near_polyline(p, points, tol)
            }
        }
        ElementKind::Text {
            x,
            y,
            width,
            height,
            ..
        } => {
            p[0] >= x - tol
                && p[0] <= x + width + tol
                && p[1] >= y - tol
                && p[1] <= y + height + tol
        }
    }
}

/// Split `points` into dash/gap segments when `dash` is `Some((dash_len, gap_len))`.
/// The dash phase carries across consecutive polyline edges so dashed and dotted
/// curved outlines stay continuous instead of restarting at every sample point.
pub fn dash_segments(points: &[Point], dash: Option<(f32, f32)>) -> Vec<(Point, Point)> {
    let Some((dash_len, gap_len)) = dash else {
        return points.windows(2).map(|w| (w[0], w[1])).collect();
    };
    let dash_len = dash_len.max(0.5) as f64;
    let gap_len = gap_len.max(0.5) as f64;
    let period = dash_len + gap_len;
    let mut result = Vec::new();
    let mut phase = 0.0_f64;
    for pair in points.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = dx.hypot(dy);
        if len < 1e-6 {
            continue;
        }
        let ux = dx / len;
        let uy = dy / len;
        let mut dist = 0.0;
        while dist < len {
            let cycle = phase % period;
            if cycle < dash_len {
                let step = (dash_len - cycle).min(len - dist);
                if step > 1e-9 {
                    let end = dist + step;
                    result.push((
                        [a[0] + ux * dist, a[1] + uy * dist],
                        [a[0] + ux * end, a[1] + uy * end],
                    ));
                    dist = end;
                    phase += step;
                } else {
                    phase += 1e-9;
                }
            } else {
                let step = (period - cycle).min(len - dist);
                if step > 1e-9 {
                    dist += step;
                    phase += step;
                } else {
                    phase += 1e-9;
                }
            }
        }
    }
    result
}

/// Parallel hatch segments clipped to the interior of `polygon` using the even-odd rule.
/// `angle` is the hatch direction in radians; `spacing` is the gap between lines.
pub fn hatch_segments(polygon: &[Point], spacing: f64, angle: f64) -> Vec<(Point, Point)> {
    if polygon.len() < 3 || spacing <= 0.0 {
        return Vec::new();
    }
    let (sin, cos) = angle.sin_cos();
    let rotated: Vec<Point> = polygon
        .iter()
        .map(|p| [p[0] * cos + p[1] * sin, -p[0] * sin + p[1] * cos])
        .collect();
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for p in &rotated {
        min_y = min_y.min(p[1]);
        max_y = max_y.max(p[1]);
    }
    let mut result = Vec::new();
    let count = rotated.len();
    let mut y = (min_y / spacing).ceil() * spacing;
    while y <= max_y {
        let mut xs = Vec::new();
        for i in 0..count {
            let a = rotated[i];
            let b = rotated[(i + 1) % count];
            if (a[1] <= y) != (b[1] <= y) {
                let t = (y - a[1]) / (b[1] - a[1]);
                xs.push(a[0] + t * (b[0] - a[0]));
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for pair in xs.chunks_exact(2) {
            let (x0, x1) = (pair[0], pair[1]);
            if x1 - x0 <= 1e-6 {
                continue;
            }
            result.push((
                [x0 * cos - y * sin, x0 * sin + y * cos],
                [x1 * cos - y * sin, x1 * sin + y * cos],
            ));
        }
        y += spacing;
    }
    result
}

/// Positions of resize handles for an element.
pub fn resize_handle_positions(kind: &ElementKind) -> Vec<(ResizeHandle, Point)> {
    match kind {
        ElementKind::Line { start, end } | ElementKind::Arrow { start, end } => {
            vec![(ResizeHandle::Start, *start), (ResizeHandle::End, *end)]
        }
        _ => {
            let (lower, upper) = kind_aabb(kind);
            let (x0, y0) = (lower[0], lower[1]);
            let (x1, y1) = (upper[0], upper[1]);
            let cx = (x0 + x1) * 0.5;
            let cy = (y0 + y1) * 0.5;
            vec![
                (ResizeHandle::Nw, [x0, y0]),
                (ResizeHandle::N, [cx, y0]),
                (ResizeHandle::Ne, [x1, y0]),
                (ResizeHandle::E, [x1, cy]),
                (ResizeHandle::Se, [x1, y1]),
                (ResizeHandle::S, [cx, y1]),
                (ResizeHandle::Sw, [x0, y1]),
                (ResizeHandle::W, [x0, cy]),
            ]
        }
    }
}

/// Hit-test resize handles in screen space around a single selected element.
pub fn hit_resize_handle(
    element: &CanvasElement,
    camera: &crate::model::CanvasCamera,
    screen_point: Point,
) -> Option<ResizeHandle> {
    let radius = 7.0;
    for (handle, world) in resize_handle_positions(&element.kind) {
        let screen = camera.world_to_screen(world);
        if (screen[0] - screen_point[0]).abs() <= radius
            && (screen[1] - screen_point[1]).abs() <= radius
        {
            return Some(handle);
        }
    }
    None
}

/// Translate element geometry by `(dx, dy)`.
pub fn translate_kind(kind: &mut ElementKind, dx: f64, dy: f64) {
    match kind {
        ElementKind::Rect { x, y, .. }
        | ElementKind::Ellipse { x, y, .. }
        | ElementKind::Diamond { x, y, .. }
        | ElementKind::Text { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
        ElementKind::Line { start, end } | ElementKind::Arrow { start, end } => {
            start[0] += dx;
            start[1] += dy;
            end[0] += dx;
            end[1] += dy;
        }
        ElementKind::Freedraw { points } => {
            for p in points {
                p[0] += dx;
                p[1] += dy;
            }
        }
    }
}

/// Resize an element by dragging `handle` toward `target` in world coordinates.
pub fn apply_resize(kind: &ElementKind, handle: ResizeHandle, target: Point) -> ElementKind {
    match kind {
        ElementKind::Line { start, end } => ElementKind::Line {
            start: if handle == ResizeHandle::Start {
                target
            } else {
                *start
            },
            end: if handle == ResizeHandle::End {
                target
            } else {
                *end
            },
        },
        ElementKind::Arrow { start, end } => ElementKind::Arrow {
            start: if handle == ResizeHandle::Start {
                target
            } else {
                *start
            },
            end: if handle == ResizeHandle::End {
                target
            } else {
                *end
            },
        },
        ElementKind::Freedraw { points } => {
            let (lower, upper) = kind_aabb(kind);
            let anchor = match handle {
                ResizeHandle::Nw => upper,
                ResizeHandle::Ne => [lower[0], upper[1]],
                ResizeHandle::Se => lower,
                ResizeHandle::Sw => [upper[0], lower[1]],
                _ => lower,
            };
            let sx = ((target[0] - anchor[0]) / (upper[0] - lower[0]).abs().max(1.0))
                .clamp(0.05, 20.0)
                .abs();
            let sy = ((target[1] - anchor[1]) / (upper[1] - lower[1]).abs().max(1.0))
                .clamp(0.05, 20.0)
                .abs();
            let scaled: Vec<Point> = points
                .iter()
                .map(|p| {
                    [
                        anchor[0] + (p[0] - anchor[0]) * sx,
                        anchor[1] + (p[1] - anchor[1]) * sy,
                    ]
                })
                .collect();
            ElementKind::Freedraw { points: scaled }
        }
        _ => {
            let (lower, upper) = kind_aabb(kind);
            let (mut x0, mut y0, mut x1, mut y1) = (lower[0], lower[1], upper[0], upper[1]);
            match handle {
                ResizeHandle::Nw | ResizeHandle::W | ResizeHandle::Sw => {
                    x0 = target[0].min(x1 - MIN_ELEMENT_SIZE)
                }
                ResizeHandle::Ne | ResizeHandle::E | ResizeHandle::Se => {
                    x1 = target[0].max(x0 + MIN_ELEMENT_SIZE)
                }
                _ => {}
            }
            match handle {
                ResizeHandle::Nw | ResizeHandle::N | ResizeHandle::Ne => {
                    y0 = target[1].min(y1 - MIN_ELEMENT_SIZE)
                }
                ResizeHandle::Sw | ResizeHandle::S | ResizeHandle::Se => {
                    y1 = target[1].max(y0 + MIN_ELEMENT_SIZE)
                }
                _ => {}
            }
            let x = x0.min(x1);
            let y = y0.min(y1);
            let w = (x1 - x0).abs().max(MIN_ELEMENT_SIZE);
            let h = (y1 - y0).abs().max(MIN_ELEMENT_SIZE);
            match kind {
                ElementKind::Rect { .. } => ElementKind::Rect { x, y, w, h },
                ElementKind::Ellipse { .. } => ElementKind::Ellipse { x, y, w, h },
                ElementKind::Diamond { .. } => ElementKind::Diamond { x, y, w, h },
                ElementKind::Text {
                    font_size, text, ..
                } => ElementKind::Text {
                    x,
                    y,
                    width: w,
                    height: h,
                    font_size: *font_size,
                    text: text.clone(),
                },
                _ => kind.clone(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ElementStyle;

    fn rect_element(id: u64, x: f64, y: f64, w: f64, h: f64, fill: Option<u32>) -> CanvasElement {
        CanvasElement::new(
            id,
            ElementKind::Rect { x, y, w, h },
            ElementStyle {
                fill,
                ..ElementStyle::default()
            },
        )
    }

    #[test]
    fn distance_and_polygon_hit() {
        assert!((distance_to_segment([5.0, 3.0], [0.0, 0.0], [10.0, 0.0]) - 3.0).abs() < 1e-6);
        let poly = element_outline(&ElementKind::Rect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
        });
        assert!(point_in_polygon([5.0, 5.0], &poly));
        assert!(!point_in_polygon([11.0, 5.0], &poly));
    }

    #[test]
    fn hit_respects_fill() {
        let hollow = rect_element(1, 0.0, 0.0, 20.0, 20.0, None);
        assert!(!hit_element(&hollow, [10.0, 10.0], 1.0));
        assert!(hit_element(&hollow, [0.0, 10.0], 1.0));
        let filled = rect_element(2, 0.0, 0.0, 20.0, 20.0, Some(0xffa5d8ff));
        assert!(hit_element(&filled, [10.0, 10.0], 1.0));
    }

    #[test]
    fn dash_segments_alternate() {
        let segs = dash_segments(&[[0.0, 0.0], [10.0, 0.0]], Some((2.0, 2.0)));
        assert_eq!(segs.len(), 3);
        assert!((segs[0].1[0] - 2.0).abs() < 1e-6);
        assert!((segs[1].0[0] - 4.0).abs() < 1e-6);
    }

    #[test]
    fn dash_phase_continues_across_polyline_edges() {
        let segs = dash_segments(&[[0.0, 0.0], [1.0, 0.0], [3.0, 0.0]], Some((2.0, 2.0)));
        let total: f64 = segs
            .iter()
            .map(|(a, b)| (b[0] - a[0]).hypot(b[1] - a[1]))
            .sum();
        assert!((total - 2.0).abs() < 1e-6, "dash length was {total}");
        let max_x = segs
            .iter()
            .map(|(_, b)| b[0])
            .fold(f64::NEG_INFINITY, f64::max);
        assert!((max_x - 2.0).abs() < 1e-6, "dash extended to {max_x}");
    }

    #[test]
    fn resize_and_translate() {
        let kind = ElementKind::Rect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
        };
        let resized = apply_resize(&kind, ResizeHandle::Se, [20.0, 30.0]);
        assert_eq!(kind_aabb(&resized), ([0.0, 0.0], [20.0, 30.0]));
        let mut moved = resized;
        translate_kind(&mut moved, 5.0, -5.0);
        assert_eq!(kind_aabb(&moved), ([5.0, -5.0], [25.0, 25.0]));
    }

    #[test]
    fn ellipse_sampling_refines_for_screen_size() {
        let kind = ElementKind::Ellipse {
            x: 0.0,
            y: 0.0,
            w: 200.0,
            h: 200.0,
        };
        let outline = element_outline_for_scale(&kind, 1.0);
        assert!(outline.len() >= 200, "outline has {} points", outline.len());
        let max_chord = outline
            .windows(2)
            .map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]))
            .fold(0.0, f64::max);
        assert!(max_chord <= 2.6, "chord {max_chord}");
        for p in &outline {
            let nx = (p[0] - 100.0) / 100.0;
            let ny = (p[1] - 100.0) / 100.0;
            assert!((nx * nx + ny * ny - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn hatch_segments_stay_inside_polygon() {
        let square = vec![
            [0.0, 0.0],
            [100.0, 0.0],
            [100.0, 100.0],
            [0.0, 100.0],
            [0.0, 0.0],
        ];
        let segments = hatch_segments(&square, 10.0, std::f64::consts::FRAC_PI_4);
        assert!(!segments.is_empty());
        for (a, b) in &segments {
            for p in [a, b] {
                assert!(
                    p[0] >= -1e-6 && p[0] <= 100.0 + 1e-6,
                    "x out of bounds: {p:?}"
                );
                assert!(
                    p[1] >= -1e-6 && p[1] <= 100.0 + 1e-6,
                    "y out of bounds: {p:?}"
                );
            }
        }
    }
}
