//! Reusable modal dialog shell and popup placement geometry.
//!
//! The application supplies colors, canvas bounds, and the optional background hit ID; the engine
//! owns the scrim/shadow/outline drawing order and canvas-edge flipping rules.

use rr_core::{Color, RectI, WidgetId};
use rr_frame::Frame;

use crate::primitives::outlined_panel;

/// Visual style of a modal dialog shell.
#[derive(Debug, Clone, Copy)]
pub struct DialogStyle {
    pub scrim: Color,
    pub shadow: Color,
    /// Offset of the drop shadow relative to the dialog's top-left corner.
    pub shadow_offset: (i32, i32),
    pub radius: i32,
    pub fill: Color,
    pub border: Color,
    /// Optional hit region registered for the dialog body before its child controls.
    pub shell_hit: Option<WidgetId>,
}

/// Draw the scrim, drop shadow, outlined panel, and optional shell hit region of a modal dialog.
pub fn draw_dialog_shell(frame: &mut Frame, canvas: RectI, rect: RectI, style: &DialogStyle) {
    frame.rect(canvas, style.scrim);
    frame.round_rect(
        RectI::new(
            rect.x + style.shadow_offset.0,
            rect.y + style.shadow_offset.1,
            rect.width,
            rect.height,
        ),
        style.radius,
        style.shadow,
    );
    outlined_panel(frame, rect, style.radius, style.fill, style.border);
    if let Some(id) = style.shell_hit {
        frame.hit_rect(id, rect);
    }
}

/// Place a dialog of `size` centered horizontally and at `1 / vertical_divisor` of `canvas` height.
pub fn place_dialog(canvas: RectI, size: (i32, i32), vertical_divisor: i32) -> RectI {
    let width = size.0.clamp(0, canvas.width);
    let height = size.1.clamp(0, canvas.height);
    RectI::new(
        canvas.x + (canvas.width - width) / 2,
        canvas.y + (canvas.height - height) / vertical_divisor.max(1),
        width,
        height,
    )
}

/// Canvas-edge placement strategy for a popup anchored to a point or rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupPlacement {
    /// Default at the anchor; flip left and/or up when overflowing, then clamp.
    FlipXY,
    /// To the right of `anchor.x + gap`; flip to `anchor.x - gap - width` when overflowing.
    FlipX { gap: i32 },
    /// Centered above the anchor by `above_gap`, flipping below by `below_gap` when out of bounds.
    AboveOrBelow { above_gap: i32, below_gap: i32 },
    /// Below the anchor by `below_gap` with `x_offset`; flip above by `above_gap` when overflowing.
    BelowOrAbove {
        x_offset: i32,
        below_gap: i32,
        above_gap: i32,
    },
}

/// Place a popup of `size` near `anchor` inside `canvas`, applying `placement` and clamping.
pub fn place_popup(
    canvas: RectI,
    anchor: (i32, i32),
    size: (i32, i32),
    placement: PopupPlacement,
) -> RectI {
    let width = size.0.min(canvas.width).max(0);
    let height = size.1.min(canvas.height).max(0);
    let max_x = (canvas.width - width).max(0);
    let max_y = (canvas.height - height).max(0);
    let clamp = |x: i32, y: i32| {
        RectI::new(
            canvas.x + x.clamp(0, max_x),
            canvas.y + y.clamp(0, max_y),
            width,
            height,
        )
    };
    let right_edge = canvas.width;
    let bottom_edge = canvas.height;
    let anchor_x = anchor.0 - canvas.x;
    let anchor_y = anchor.1 - canvas.y;

    match placement {
        PopupPlacement::FlipXY => {
            let x = if anchor_x + width <= right_edge {
                anchor_x
            } else {
                anchor_x - width
            };
            let y = if anchor_y + height <= bottom_edge {
                anchor_y
            } else {
                anchor_y - height
            };
            clamp(x, y)
        }
        PopupPlacement::FlipX { gap } => {
            let right = anchor_x + gap;
            let x = if right + width <= right_edge {
                right
            } else {
                anchor_x - gap - width
            };
            clamp(x, anchor_y)
        }
        PopupPlacement::AboveOrBelow {
            above_gap,
            below_gap,
        } => {
            let x = anchor_x - width / 2;
            let above = anchor_y - height - above_gap;
            let y = if above >= 0 {
                above
            } else {
                anchor_y + below_gap
            };
            clamp(x, y)
        }
        PopupPlacement::BelowOrAbove {
            x_offset,
            below_gap,
            above_gap,
        } => {
            let mut x = anchor_x + x_offset;
            if x + width > right_edge {
                x = right_edge - width;
            }
            let mut y = anchor_y + below_gap;
            if y + height > bottom_edge {
                let above = anchor_y - height - above_gap;
                y = if above >= 0 {
                    above
                } else {
                    bottom_edge - height
                };
            }
            clamp(x, y)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas() -> RectI {
        RectI::new(0, 0, 1112, 647)
    }

    #[test]
    fn flip_xy_flips_and_clamps_inside_canvas() {
        let rect = place_popup(canvas(), (1100, 630), (188, 309), PopupPlacement::FlipXY);
        assert_eq!(rect.x, 1100 - 188);
        assert_eq!(rect.y, 630 - 309);
        assert!(rect.right() <= 1112 && rect.bottom() <= 647);
        assert!(rect.x >= 0 && rect.y >= 0);
    }

    #[test]
    fn flip_x_prefers_right_then_flips_left() {
        let right = place_popup(
            canvas(),
            (100, 40),
            (152, 260),
            PopupPlacement::FlipX { gap: 6 },
        );
        assert_eq!(right.x, 106);
        let left = place_popup(
            canvas(),
            (980, 40),
            (152, 260),
            PopupPlacement::FlipX { gap: 6 },
        );
        assert_eq!(left.x, 980 - 6 - 152);
        assert_eq!(left.y, 40);
    }

    #[test]
    fn above_or_below_and_below_or_above_flip_vertically() {
        let above = place_popup(
            canvas(),
            (400, 200),
            (140, 36),
            PopupPlacement::AboveOrBelow {
                above_gap: 10,
                below_gap: 14,
            },
        );
        assert_eq!(above.y, 154);
        assert_eq!(above.x, 330);
        let below = place_popup(
            canvas(),
            (400, 20),
            (140, 36),
            PopupPlacement::AboveOrBelow {
                above_gap: 10,
                below_gap: 14,
            },
        );
        assert_eq!(below.y, 34);

        let slash = place_popup(
            canvas(),
            (300, 600),
            (300, 344),
            PopupPlacement::BelowOrAbove {
                x_offset: -12,
                below_gap: 10,
                above_gap: 24,
            },
        );
        assert_eq!(slash.y, 600 - 344 - 24);
        assert_eq!(slash.x, 288);
        assert!(slash.bottom() <= 647);
    }

    #[test]
    fn place_dialog_centers_horizontally_and_scales_vertical_anchor() {
        let canvas = RectI::new(0, 0, 1112, 647);
        assert_eq!(
            place_dialog(canvas, (660, 448), 4),
            RectI::new(226, 49, 660, 448)
        );
        assert_eq!(
            place_dialog(canvas, (420, 208), 3),
            RectI::new(346, 146, 420, 208)
        );
        let clamped = place_dialog(canvas, (2000, 2000), 2);
        assert_eq!(clamped.width, 1112);
        assert_eq!(clamped.height, 647);
    }

    #[test]
    fn place_popup_respects_canvas_origin() {
        let canvas = RectI::new(100, 50, 400, 300);
        let anchored = place_popup(canvas, (120, 70), (100, 40), PopupPlacement::FlipXY);
        assert_eq!(anchored, RectI::new(120, 70, 100, 40));
        let flipped = place_popup(canvas, (480, 330), (100, 40), PopupPlacement::FlipXY);
        assert_eq!(flipped, RectI::new(380, 290, 100, 40));
        let clamped = place_popup(canvas, (500, 340), (100, 40), PopupPlacement::FlipXY);
        assert!(clamped.right() <= canvas.right() && clamped.bottom() <= canvas.bottom());
    }

    #[test]
    fn dialog_shell_registers_optional_hit_after_body() {
        let mut frame = Frame::new();
        frame.begin();
        draw_dialog_shell(
            &mut frame,
            RectI::new(0, 0, 400, 300),
            RectI::new(100, 50, 200, 100),
            &DialogStyle {
                scrim: Color::rgba(0, 0, 0, 100),
                shadow: Color::rgba(0, 0, 0, 110),
                shadow_offset: (3, 4),
                radius: 10,
                fill: Color::WHITE,
                border: Color::BLACK,
                shell_hit: Some(WidgetId::new(7)),
            },
        );
        assert_eq!(frame.hits.regions().len(), 1);
        assert_eq!(frame.hits.regions()[0].id, WidgetId::new(7));
        assert_eq!(frame.commands.len(), 4);
    }
}
