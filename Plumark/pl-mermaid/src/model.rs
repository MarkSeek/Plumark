//! Backend-independent layout result: shapes, polylines, and text labels.
//!
//! Coordinates are logical pixels with the origin at the top-left of the diagram box;
//! y increases downward. pl-view converts these into immediate-mode draw commands.

use rr_core::Color;

/// One fillable or stroked shape in the diagram.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// Axis-aligned rectangle with optional corner radius.
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        fill: Option<Color>,
        stroke: Option<Color>,
        thickness: f32,
    },
    /// Ellipse; a circle when `rx == ry`. Filled as a polygon approximation and stroked as a polyline.
    Ellipse {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        fill: Option<Color>,
        stroke: Option<Color>,
        thickness: f32,
    },
    /// Diamond (rhombus) centered at `(cx, cy)`.
    Diamond {
        cx: f32,
        cy: f32,
        half_width: f32,
        half_height: f32,
        fill: Option<Color>,
        stroke: Option<Color>,
        thickness: f32,
    },
    /// Explicit polygon, filled with the even-odd rule and stroked along its path.
    /// Used for pie slices and any shape not covered by the named variants.
    Polygon {
        points: Vec<(f32, f32)>,
        fill: Option<Color>,
        stroke: Option<Color>,
        thickness: f32,
        /// Stroked paths include the closing segment when true.
        closed: bool,
    },
    /// Polyline path, optionally dashed and optionally ending in an arrow head.
    Polyline {
        points: Vec<(f32, f32)>,
        thickness: f32,
        /// Dash and gap lengths; `None` draws a solid line.
        dash: Option<(f32, f32)>,
        color: Color,
        arrow: ArrowHead,
    },
}

impl Shape {
    /// Polygon points for `Frame::fill_polygon`; `None` for shapes with no dedicated fill geometry.
    pub fn fill_points(&self) -> Option<Vec<(f32, f32)>> {
        match self {
            Shape::Rect { .. } => None,
            Shape::Ellipse { cx, cy, rx, ry, .. } => {
                Some(ellipse_points(*cx, *cy, *rx, *ry, ELLIPSE_SEGMENTS))
            }
            Shape::Diamond {
                cx,
                cy,
                half_width,
                half_height,
                ..
            } => Some(vec![
                (*cx, *cy - *half_height),
                (*cx + *half_width, *cy),
                (*cx, *cy + *half_height),
                (*cx - *half_width, *cy),
            ]),
            Shape::Polygon {
                points,
                fill,
                closed,
                ..
            } => {
                if fill.is_some() && *closed {
                    Some(points.clone())
                } else {
                    None
                }
            }
            Shape::Polyline { .. } => None,
        }
    }

    /// Stroke path segments for shapes drawn with lines.
    pub fn stroke_segments(&self) -> Vec<((f32, f32), (f32, f32))> {
        match self {
            Shape::Rect { .. } => Vec::new(),
            Shape::Ellipse { cx, cy, rx, ry, .. } => {
                let points = ellipse_points(*cx, *cy, *rx, *ry, ELLIPSE_SEGMENTS);
                closed_segments(&points)
            }
            Shape::Diamond {
                cx,
                cy,
                half_width,
                half_height,
                ..
            } => {
                let points = vec![
                    (*cx, *cy - *half_height),
                    (*cx + *half_width, *cy),
                    (*cx, *cy + *half_height),
                    (*cx - *half_width, *cy),
                ];
                closed_segments(&points)
            }
            Shape::Polygon { points, closed, .. } => {
                let mut segments: Vec<((f32, f32), (f32, f32))> = points
                    .windows(2)
                    .map(|window| (window[0], window[1]))
                    .collect();
                if *closed {
                    if let (Some(first), Some(last)) = (points.first(), points.last()) {
                        segments.push((*last, *first));
                    }
                }
                segments
            }
            Shape::Polyline { points, .. } => points
                .windows(2)
                .map(|window| (window[0], window[1]))
                .collect(),
        }
    }
}

/// Segment count used to approximate an ellipse with a polygon.
pub const ELLIPSE_SEGMENTS: usize = 40;

/// Approximate an ellipse with a polygon.
pub fn ellipse_points(cx: f32, cy: f32, rx: f32, ry: f32, segments: usize) -> Vec<(f32, f32)> {
    let segments = segments.max(8);
    (0..segments)
        .map(|index| {
            let angle = std::f32::consts::TAU * index as f32 / segments as f32;
            (cx + rx * angle.cos(), cy + ry * angle.sin())
        })
        .collect()
}

/// Pair the points of a closed polygon into consecutive stroke segments, including the wrap-around.
pub fn closed_segments(points: &[(f32, f32)]) -> Vec<((f32, f32), (f32, f32))> {
    let mut segments: Vec<((f32, f32), (f32, f32))> = points
        .windows(2)
        .map(|window| (window[0], window[1]))
        .collect();
    if let (Some(first), Some(last)) = (points.first(), points.last()) {
        segments.push((*last, *first));
    }
    segments
}

/// Arrow head drawn at the end point of a polyline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArrowHead {
    #[default]
    None,
    /// Solid triangle.
    Normal,
    /// Open V shape.
    Open,
    /// Cross (X), used by sequence `A-xB`.
    Cross,
    /// Small circle, used by async `A--)B`.
    Circle,
}

/// A text label centered horizontally at `x` with the given baseline `y`.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLabel {
    pub x: f32,
    pub baseline: f32,
    pub text: String,
    pub font_size: f32,
    pub color: Color,
    pub bold: bool,
}

/// The complete layout of one diagram.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MermaidLayout {
    pub width: f32,
    pub height: f32,
    pub shapes: Vec<Shape>,
    pub texts: Vec<TextLabel>,
}
