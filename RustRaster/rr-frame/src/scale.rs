//! Uniform scaling of draw commands and hit regions.
//!
//! The UI is described in logical pixels; the same conversion can be reused at different stages (window fitting, DPI, viewport scaling).

use crate::{DrawCommand, HitRegion};
use rr_core::RectI;

pub fn scale_value(value: i32, scale: f32) -> i32 {
    (value as f32 * scale).round() as i32
}

pub fn scale_rect(rect: RectI, scale: f32) -> RectI {
    let x = scale_value(rect.x, scale);
    let y = scale_value(rect.y, scale);
    RectI::new(
        x,
        y,
        (scale_value(rect.right(), scale) - x).max(0),
        (scale_value(rect.bottom(), scale) - y).max(0),
    )
}

/// Uniformly scale draw commands, scaling font sizes, line widths, and image target sizes accordingly.
pub fn scale_commands(commands: &[DrawCommand], scale: f32) -> Vec<DrawCommand> {
    if (scale - 1.0).abs() < f32::EPSILON {
        return commands.to_vec();
    }
    commands
        .iter()
        .map(|command| match command {
            DrawCommand::FillRect { rect, color } => DrawCommand::FillRect {
                rect: scale_rect(*rect, scale),
                color: *color,
            },
            DrawCommand::RoundRect {
                rect,
                radius,
                color,
            } => DrawCommand::RoundRect {
                rect: scale_rect(*rect, scale),
                radius: scale_value(*radius, scale).max(1),
                color: *color,
            },
            DrawCommand::Line {
                x0,
                y0,
                x1,
                y1,
                thickness,
                color,
            } => DrawCommand::Line {
                x0: scale_value(*x0, scale),
                y0: scale_value(*y0, scale),
                x1: scale_value(*x1, scale),
                y1: scale_value(*y1, scale),
                thickness: scale_value(*thickness, scale).max(1),
                color: *color,
            },
            DrawCommand::SmoothLine {
                x0,
                y0,
                x1,
                y1,
                thickness,
                color,
            } => DrawCommand::SmoothLine {
                x0: x0 * scale,
                y0: y0 * scale,
                x1: x1 * scale,
                y1: y1 * scale,
                thickness: thickness * scale,
                color: *color,
            },
            DrawCommand::FillPolygon { points, color } => DrawCommand::FillPolygon {
                points: points.iter().map(|(x, y)| (x * scale, y * scale)).collect(),
                color: *color,
            },
            DrawCommand::Image {
                x,
                y,
                width,
                height,
                image,
            } => DrawCommand::Image {
                x: scale_value(*x, scale),
                y: scale_value(*y, scale),
                width: scale_value(*width, scale).max(1),
                height: scale_value(*height, scale).max(1),
                image: image.clone(),
            },
            DrawCommand::Text {
                x,
                baseline_y,
                text,
                font_size,
                color,
                font_id,
                weight,
                italic,
                math,
            } => DrawCommand::Text {
                x: scale_value(*x, scale),
                baseline_y: scale_value(*baseline_y, scale),
                text: text.clone(),
                font_size: font_size * scale,
                color: *color,
                font_id: *font_id,
                weight: *weight,
                italic: *italic,
                math: *math,
            },
            DrawCommand::ClipPush(rect) => DrawCommand::ClipPush(scale_rect(*rect, scale)),
            DrawCommand::ClipPop => DrawCommand::ClipPop,
        })
        .collect()
}

/// Uniformly scale hit regions, keeping them consistent with the original draw commands.
pub fn scale_hit_regions(regions: &[HitRegion], scale: f32) -> Vec<HitRegion> {
    if (scale - 1.0).abs() < f32::EPSILON {
        return regions.to_vec();
    }
    regions
        .iter()
        .map(|region| HitRegion {
            id: region.id,
            rect: scale_rect(region.rect, scale),
            layer: region.layer,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rr_core::Color;

    #[test]
    fn scales_rect_and_command() {
        let rect = RectI::new(10, 20, 30, 40);
        assert_eq!(scale_rect(rect, 2.0), RectI::new(20, 40, 60, 80));
        let commands = vec![DrawCommand::Text {
            x: 8,
            baseline_y: 16,
            text: "hi".to_owned(),
            font_size: 13.0,
            color: Color::WHITE,
            font_id: None,
            weight: 6,
            italic: true,
            math: false,
        }];
        let scaled = scale_commands(&commands, 2.0);
        match &scaled[0] {
            DrawCommand::Text {
                x,
                baseline_y,
                font_size,
                weight,
                italic,
                ..
            } => {
                assert_eq!(*x, 16);
                assert_eq!(*baseline_y, 32);
                assert_eq!(*font_size, 26.0);
                assert_eq!(*weight, 6, "scaling should preserve the synthetic weight");
                assert!(*italic, "scaling should preserve the italic flag");
            }
            _ => panic!("expected text"),
        }
    }
}
