//! Immediate-style Frame API.

use crate::{
    commands::{DrawCommand, BOLD_WEIGHT},
    hit::{HitMap, HitRegion},
};
use rr_core::{Color, FontId, RectI, WidgetId};
use rr_image::RgbaImage;
use std::sync::Arc;

/// Command buffer and hit-region table for one frame; memory is reused and cleared at the start of each frame.
#[derive(Debug, Default)]
pub struct Frame {
    pub commands: Vec<DrawCommand>,
    pub hits: HitMap,
    /// IME candidate box anchor (logical coordinates); set by the app layer when drawing the caret.
    pub ime_cursor: Option<RectI>,
}

impl Frame {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin(&mut self) {
        self.commands.clear();
        self.hits.clear();
        self.ime_cursor = None;
    }

    /// Record the current caret position (logical coordinates) so the shell can anchor the IME candidate box to it.
    pub fn set_ime_cursor(&mut self, rect: RectI) {
        self.ime_cursor = Some(rect);
    }

    pub fn rect(&mut self, rect: RectI, color: Color) {
        self.commands.push(DrawCommand::FillRect { rect, color });
    }

    pub fn round_rect(&mut self, rect: RectI, radius: i32, color: Color) {
        self.commands.push(DrawCommand::RoundRect {
            rect,
            radius,
            color,
        });
    }

    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, thickness: i32, color: Color) {
        self.commands.push(DrawCommand::Line {
            x0,
            y0,
            x1,
            y1,
            thickness,
            color,
        });
    }

    pub fn image(&mut self, x: i32, y: i32, image: Arc<RgbaImage>) {
        self.image_scaled(x, y, image.width as i32, image.height as i32, image);
    }

    /// Draw an image at a specified target size; the source bitmap may be a high-resolution version.
    pub fn image_scaled(&mut self, x: i32, y: i32, width: i32, height: i32, image: Arc<RgbaImage>) {
        self.commands.push(DrawCommand::Image {
            x,
            y,
            width,
            height,
            image,
        });
    }

    pub fn text(
        &mut self,
        x: i32,
        baseline_y: i32,
        text: impl Into<String>,
        font_size: f32,
        color: Color,
        font_id: Option<FontId>,
    ) {
        self.text_bold(x, baseline_y, text, font_size, color, font_id, false);
    }

    /// Same as `text`, but glyphs are rasterized as synthetic bold when `bold` is true.
    pub fn text_bold(
        &mut self,
        x: i32,
        baseline_y: i32,
        text: impl Into<String>,
        font_size: f32,
        color: Color,
        font_id: Option<FontId>,
        bold: bool,
    ) {
        self.text_styled(
            x,
            baseline_y,
            text,
            font_size,
            color,
            font_id,
            if bold { BOLD_WEIGHT } else { 0 },
            false,
        );
    }

    /// Same as `text`, but glyphs may be drawn with a synthetic weight (0..=9) and synthetic italic.
    pub fn text_styled(
        &mut self,
        x: i32,
        baseline_y: i32,
        text: impl Into<String>,
        font_size: f32,
        color: Color,
        font_id: Option<FontId>,
        weight: u8,
        italic: bool,
    ) {
        self.commands.push(DrawCommand::Text {
            x,
            baseline_y,
            text: text.into(),
            font_size,
            color,
            font_id,
            weight: weight.min(crate::commands::MAX_TEXT_WEIGHT),
            italic,
            math: false,
        });
    }

    /// Draw a filled polygon (simple, non-self-intersecting) with antialiased edges, used for diagram shapes.
    pub fn fill_polygon(&mut self, points: &[(f32, f32)], color: Color) {
        self.commands.push(DrawCommand::FillPolygon {
            points: points.to_vec(),
            color,
        });
    }

    /// Draw an antialiased subpixel line segment, without rounding endpoints or line width to integers.
    pub fn smooth_line(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
        color: Color,
    ) {
        self.commands.push(DrawCommand::SmoothLine {
            x0,
            y0,
            x1,
            y1,
            thickness,
            color,
        });
    }

    /// Draw math formula glyphs: the render stage selects a serif upright or serif italic face based on `italic`.
    pub fn math_text(
        &mut self,
        x: i32,
        baseline_y: i32,
        text: impl Into<String>,
        font_size: f32,
        color: Color,
        italic: bool,
    ) {
        self.commands.push(DrawCommand::Text {
            x,
            baseline_y,
            text: text.into(),
            font_size,
            color,
            font_id: None,
            weight: 0,
            italic,
            math: true,
        });
    }

    pub fn push_clip(&mut self, rect: RectI) {
        self.commands.push(DrawCommand::ClipPush(rect));
    }

    pub fn pop_clip(&mut self) {
        self.commands.push(DrawCommand::ClipPop);
    }

    pub fn hit_rect(&mut self, id: WidgetId, rect: RectI) {
        let layer = self.hits.regions().len() as u32;
        self.hit_rect_at(id, rect, layer);
    }

    /// Register a hit region with an explicit layer, for system-level handles that need to override regular widgets.
    pub fn hit_rect_at(&mut self, id: WidgetId, rect: RectI, layer: u32) {
        self.hits.push(HitRegion { id, rect, layer });
    }
}

#[cfg(test)]
mod tests {
    use super::Frame;
    use rr_core::RectI;

    #[test]
    fn ime_cursor_is_recorded_and_cleared_each_frame() {
        let mut frame = Frame::new();
        assert!(frame.ime_cursor.is_none());

        frame.set_ime_cursor(RectI::new(42, 100, 1, 20));
        let anchor = frame.ime_cursor.expect("ime anchor");
        assert_eq!(
            (anchor.x, anchor.y, anchor.width, anchor.height),
            (42, 100, 1, 20)
        );

        frame.begin();
        assert!(frame.ime_cursor.is_none());
    }
}
