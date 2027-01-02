//! SVG export for canvas scenes, shared by the clipboard "Copy as PNG/SVG" actions.

use rr_core::Color;

use crate::geometry::{
    arrow_head_points, element_outline_for_scale, hatch_segments, rounded_rect_points_for_scale,
    scene_bounds,
};
use crate::model::{CanvasElement, CanvasScene, ElementKind, FillStyle, Point, Rgba};
use crate::theme;

/// Empty margin around exported content, in world units.
const EXPORT_PADDING: f64 = 16.0;
/// Longest exported pixel side; SVG dimensions are scaled down past this to keep rasterization bounded.
const MAX_PIXEL_SIDE: f64 = 2048.0;
/// Canvas background colors matching the on-screen canvas for both app themes.
const LIGHT_CANVAS_BACKGROUND: Color = Color::rgb(232, 234, 240);

/// Render a scene to a standalone SVG document; returns an empty string when the scene has no elements.
/// Selected elements are filtered by the caller; `dark` selects theme-resolved palette colors and background.
pub fn to_svg(scene: &CanvasScene, dark: bool) -> String {
    let Some((lower, upper)) = scene_bounds(scene) else {
        return String::new();
    };
    let width = ((upper[0] - lower[0]) + EXPORT_PADDING * 2.0).max(1.0);
    let height = ((upper[1] - lower[1]) + EXPORT_PADDING * 2.0).max(1.0);
    let offset = [lower[0] - EXPORT_PADDING, lower[1] - EXPORT_PADDING];
    let scale = (MAX_PIXEL_SIDE / width.max(height)).min(1.0);
    let pixel_width = (width * scale).ceil().max(1.0) as u32;
    let pixel_height = (height * scale).ceil().max(1.0) as u32;
    let background = if dark {
        theme::INPUT
    } else {
        LIGHT_CANVAS_BACKGROUND
    };
    let mut svg = String::new();
    svg.push_str(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{pixel_width}" height="{pixel_height}" viewBox="0 0 {width:.2} {height:.2}">"##
    ));
    svg.push_str(&format!(
        r##"<rect x="0" y="0" width="{width:.2}" height="{height:.2}" fill="#{:02x}{:02x}{:02x}"/>"##,
        background.r, background.g, background.b
    ));
    for element in &scene.elements {
        push_element_svg(&mut svg, element, offset, dark);
    }
    svg.push_str("</svg>");
    svg
}

fn push_element_svg(svg: &mut String, element: &CanvasElement, offset: Point, dark: bool) {
    let style = element.style;
    let stroke = theme::resolve_stroke(style.stroke, dark);
    let fill = theme::resolve_fill(style.fill, dark);
    match &element.kind {
        ElementKind::Text {
            x,
            y,
            font_size,
            text,
            ..
        } => {
            let (color, opacity) = color_parts(stroke, style.opacity);
            svg.push_str(&format!(
                r##"<text x="{:.2}" y="{:.2}" font-family="Segoe UI, Arial, sans-serif" font-size="{:.2}" fill="#{color}" fill-opacity="{opacity:.3}" xml:space="preserve">{}</text>"##,
                x - offset[0],
                y + *font_size as f64 * 0.95 - offset[1],
                font_size,
                escape_xml(text),
            ));
            return;
        }
        kind => {
            let outline = if let ElementKind::Rect { x, y, w, h } = kind {
                if style.roundness {
                    let radius = (w.abs().min(h.abs()) * 0.15).clamp(4.0, 28.0);
                    rounded_rect_points_for_scale(*x, *y, *w, *h, radius, 1.0)
                } else {
                    element_outline_for_scale(kind, 1.0)
                }
            } else {
                element_outline_for_scale(kind, 1.0)
            };
            let closed = matches!(
                kind,
                ElementKind::Rect { .. }
                    | ElementKind::Ellipse { .. }
                    | ElementKind::Diamond { .. }
            );
            if let Some(fill_color) = fill {
                if closed && outline.len() >= 3 {
                    let (color, opacity) = color_parts(fill_color, style.opacity);
                    match style.fill_style {
                        FillStyle::Solid => {
                            let points = polygon_points(&outline, offset);
                            svg.push_str(&format!(
                                r##"<polygon points="{points}" fill="#{color}" fill-opacity="{opacity:.3}"/>"##
                            ));
                        }
                        FillStyle::Hachure | FillStyle::CrossHatch => {
                            let spacing = 8.0 + style.stroke_width as f64 * 2.0;
                            let thickness = (style.stroke_width as f64 * 0.55).max(0.75);
                            let mut angles = vec![std::f64::consts::FRAC_PI_4];
                            if style.fill_style == FillStyle::CrossHatch {
                                angles.push(3.0 * std::f64::consts::FRAC_PI_4);
                            }
                            for angle in angles {
                                for (a, b) in hatch_segments(&outline, spacing, angle) {
                                    svg.push_str(&format!(
                                        r##"<path d="M {:.2} {:.2} L {:.2} {:.2}" fill="none" stroke="#{color}" stroke-opacity="{opacity:.3}" stroke-width="{thickness:.2}" stroke-linecap="round"/>"##,
                                        a[0] - offset[0],
                                        a[1] - offset[1],
                                        b[0] - offset[0],
                                        b[1] - offset[1],
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            let (color, opacity) = color_parts(stroke, style.opacity);
            let mut d = String::new();
            push_path_data(&mut d, &outline, offset, closed);
            let dash = style.stroke_style.dash().map(|(dash, gap)| {
                let scale = (style.stroke_width / 2.0).max(1.0) as f64;
                format!(
                    r##" stroke-dasharray="{:.2} {:.2}""##,
                    dash as f64 * scale,
                    gap as f64 * scale
                )
            });
            svg.push_str(&format!(
                r##"<path d="{d}" fill="none" stroke="#{color}" stroke-opacity="{opacity:.3}" stroke-width="{:.2}" stroke-linecap="round" stroke-linejoin="round"{}/>"##,
                style.stroke_width,
                dash.unwrap_or_default(),
            ));
            if let ElementKind::Arrow { start, end } = kind {
                let head = arrow_head_points(*start, *end, 14.0);
                if head.len() >= 3 {
                    let points = polygon_points(&head, offset);
                    svg.push_str(&format!(
                        r##"<polygon points="{points}" fill="#{color}" fill-opacity="{opacity:.3}"/>"##
                    ));
                }
            }
        }
    }
}

fn color_parts(color: Rgba, opacity: u8) -> (String, f64) {
    let red = (color >> 16) as u8;
    let green = (color >> 8) as u8;
    let blue = color as u8;
    let alpha = (color >> 24) as f64 / 255.0;
    let effective = alpha * opacity.min(100) as f64 / 100.0;
    (format!("{red:02x}{green:02x}{blue:02x}"), effective)
}

fn polygon_points(points: &[Point], offset: Point) -> String {
    let points = without_closing_duplicate(points);
    points
        .iter()
        .map(|point| format!("{:.2},{:.2}", point[0] - offset[0], point[1] - offset[1]))
        .collect::<Vec<_>>()
        .join(" ")
}

fn push_path_data(d: &mut String, points: &[Point], offset: Point, closed: bool) {
    let points = if closed {
        without_closing_duplicate(points)
    } else {
        points
    };
    for (index, point) in points.iter().enumerate() {
        let x = point[0] - offset[0];
        let y = point[1] - offset[1];
        if index == 0 {
            d.push_str(&format!("M {x:.2} {y:.2}"));
        } else {
            d.push_str(&format!(" L {x:.2} {y:.2}"));
        }
    }
    if closed && !points.is_empty() {
        d.push_str(" Z");
    }
}

fn without_closing_duplicate(points: &[Point]) -> &[Point] {
    if points.len() > 1 && points.first() == points.last() {
        &points[..points.len() - 1]
    } else {
        points
    }
}

fn escape_xml(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            _ => output.push(character),
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CanvasElement, ElementKind, ElementStyle};

    #[test]
    fn empty_scene_exports_nothing() {
        assert!(to_svg(&CanvasScene::new(), false).is_empty());
    }

    #[test]
    fn svg_contains_shapes_text_and_escaped_content() {
        let mut scene = CanvasScene::new();
        let mut style = ElementStyle::default();
        style.fill = Some(0xffffc9c9);
        style.fill_style = FillStyle::Hachure;
        scene.push(CanvasElement::new(
            1,
            ElementKind::Rect {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 60.0,
            },
            style,
        ));
        scene.push(CanvasElement::new(
            2,
            ElementKind::Text {
                x: 10.0,
                y: 10.0,
                width: 80.0,
                height: 24.0,
                font_size: 20.0,
                text: "a < b & c".to_owned(),
            },
            ElementStyle::default(),
        ));
        let svg = to_svg(&scene, false);
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("<rect"));
        assert!(svg.contains("<path"));
        assert!(svg.contains("a &lt; b &amp; c"));
        assert!(svg.contains("viewBox="));
        let dark = to_svg(&scene, true);
        assert_ne!(svg, dark);
    }

    #[test]
    fn svg_includes_arrow_heads_and_supports_hachure() {
        let mut scene = CanvasScene::new();
        let mut style = ElementStyle::default();
        style.fill = Some(0xffa5d8ff);
        style.fill_style = FillStyle::CrossHatch;
        scene.push(CanvasElement::new(
            1,
            ElementKind::Ellipse {
                x: 0.0,
                y: 0.0,
                w: 80.0,
                h: 50.0,
            },
            style,
        ));
        scene.push(CanvasElement::new(
            2,
            ElementKind::Arrow {
                start: [0.0, 100.0],
                end: [80.0, 100.0],
            },
            ElementStyle::default(),
        ));
        let svg = to_svg(&scene, false);
        assert!(svg.matches("<path").count() > 2);
        assert!(svg.contains("<polygon"));
        assert!(!svg.contains("stroke-dasharray"));
    }
}
