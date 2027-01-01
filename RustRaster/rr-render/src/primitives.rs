//! Basic primitive rasterization: rectangles, rounded rectangles, lines, and image blitting.

use crate::{
    blend::over_u32,
    buffer::PixelTarget,
    clip::{ClipStack, Damage},
};
use rr_core::{Color, RectI};
use rr_image::RgbaImage;

/// CPU rasterizer: holds the pixel target, clip stack, and dirty rectangle.
#[derive(Debug)]
pub struct Rasterizer<'a> {
    pub(crate) target: PixelTarget<'a>,
    pub(crate) clip: ClipStack,
    pub(crate) damage: Damage,
}

impl<'a> Rasterizer<'a> {
    pub fn new(target: PixelTarget<'a>) -> Self {
        let bounds = RectI::new(0, 0, target.width as i32, target.height as i32);
        Self {
            target,
            clip: ClipStack::new(bounds),
            damage: Damage::none(),
        }
    }

    pub fn damage(&self) -> Damage {
        self.damage
    }

    pub fn push_clip(&mut self, rect: RectI) {
        self.clip.push(rect);
    }

    pub fn pop_clip(&mut self) {
        self.clip.pop();
    }

    pub fn fill_rect(&mut self, rect: RectI, color: Color) {
        let Some(clipped) = self.clip.current().intersection(rect) else {
            return;
        };
        if color.a == 255 {
            let value = color.to_xrgb_u32();
            for row in clipped.y..clipped.bottom() {
                let start = row as usize * self.target.width as usize;
                for column in clipped.x..clipped.right() {
                    let index = start + column as usize;
                    if let Some(slot) = self.target.pixels.get_mut(index) {
                        *slot = value;
                    }
                }
            }
        } else {
            for row in clipped.y..clipped.bottom() {
                let start = row as usize * self.target.width as usize;
                for column in clipped.x..clipped.right() {
                    let index = start + column as usize;
                    if let Some(&dst) = self.target.pixels.get(index) {
                        let blended = over_u32(dst, color);
                        if let Some(slot) = self.target.pixels.get_mut(index) {
                            *slot = blended;
                        }
                    }
                }
            }
        }
        self.damage.add(clipped);
    }

    /// Draw a rounded rectangle using per-pixel coverage, with antialiased blending at the edges.
    pub fn fill_round_rect(&mut self, rect: RectI, radius: i32, color: Color) {
        if rect.width <= 0 || rect.height <= 0 || color.a == 0 {
            return;
        }
        let radius = radius.max(0).min(rect.width.min(rect.height) / 2);
        if radius == 0 {
            self.fill_rect(rect, color);
            return;
        }
        let Some(clipped) = self.clip.current().intersection(rect) else {
            return;
        };
        let r = radius as f32;
        let left_center = rect.x as f32 + r;
        let right_center = rect.right() as f32 - r;
        let top_center = rect.y as f32 + r;
        let bottom_center = rect.bottom() as f32 - r;

        for row in clipped.y..clipped.bottom() {
            let py = row as f32 + 0.5;
            let corner_y = if py < top_center {
                Some(top_center)
            } else if py >= bottom_center {
                Some(bottom_center)
            } else {
                None
            };
            // On rounded rows only the area near the arc needs per-pixel blending; the solid middle span is filled directly.
            let (solid_left, solid_right) = match corner_y {
                Some(cy) => {
                    let dy = py - cy;
                    let inner = ((r - 0.5).powi(2) - dy * dy).max(0.0).sqrt();
                    (left_center - inner, right_center + inner)
                }
                None => (rect.x as f32 + 0.5, rect.right() as f32 - 0.5),
            };
            let solid_start = (solid_left - 0.5).ceil() as i32;
            let solid_end = (solid_right - 0.5).floor() as i32;
            let span_start = solid_start.max(clipped.x).min(clipped.right());
            let span_end = (solid_end + 1).max(span_start).min(clipped.right());
            if span_start < span_end {
                self.fill_rect(RectI::new(span_start, row, span_end - span_start, 1), color);
            }
            for column in clipped.x..span_start {
                let coverage = round_rect_coverage(column as f32 + 0.5, py, rect, r);
                self.blend_covered(column, row, color, coverage);
            }
            for column in span_end..clipped.right() {
                let coverage = round_rect_coverage(column as f32 + 0.5, py, rect, r);
                self.blend_covered(column, row, color, coverage);
            }
        }
        self.damage.add(clipped);
    }

    fn blend_covered(&mut self, x: i32, y: i32, color: Color, coverage: u8) {
        if coverage == 0 {
            return;
        }
        let index = y as usize * self.target.width as usize + x as usize;
        if let Some(&dst) = self.target.pixels.get(index) {
            let blended = over_u32(dst, color.modulate_alpha(coverage));
            if let Some(slot) = self.target.pixels.get_mut(index) {
                *slot = blended;
            }
        }
    }

    /// Bresenham line segment, approximating line width with a square pen tip.
    pub fn stroke_line(
        &mut self,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        thickness: i32,
        color: Color,
    ) {
        let thickness = thickness.max(1);
        let half = thickness / 2;
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let step_x = if x0 < x1 { 1 } else { -1 };
        let step_y = if y0 < y1 { 1 } else { -1 };
        let mut error = dx + dy;
        let (mut x, mut y) = (x0, y0);
        loop {
            self.fill_rect(RectI::new(x - half, y - half, thickness, thickness), color);
            if x == x1 && y == y1 {
                break;
            }
            let doubled = 2 * error;
            if doubled >= dy {
                error += dy;
                x += step_x;
            }
            if doubled <= dx {
                error += dx;
                y += step_y;
            }
        }
    }

    /// Antialiased stroke with coverage computed from each pixel's distance to the line segment, with round caps.
    ///
    /// Unlike the square pen tip of `stroke_line`, this preserves subpixel coordinates and thickness,
    /// so diagonal lines have no stair-step aliasing and line widths can be less than one pixel.
    pub fn stroke_line_smooth(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
        color: Color,
    ) {
        let half = thickness.max(0.25) * 0.5;
        let pad = (half + 1.5).ceil() as i32;
        let left = (x0.min(x1) - pad as f32).floor() as i32;
        let top = (y0.min(y1) - pad as f32).floor() as i32;
        let right = (x0.max(x1) + pad as f32).ceil() as i32 + 1;
        let bottom = (y0.max(y1) + pad as f32).ceil() as i32 + 1;
        let bounds = RectI::new(left, top, right - left, bottom - top);
        let Some(clipped) = self.clip.current().intersection(bounds) else {
            return;
        };
        let vx = x1 - x0;
        let vy = y1 - y0;
        let length_squared = vx * vx + vy * vy;
        for row in clipped.y..clipped.bottom() {
            let py = row as f32 + 0.5;
            for column in clipped.x..clipped.right() {
                let px = column as f32 + 0.5;
                let t = if length_squared > 0.0 {
                    (((px - x0) * vx + (py - y0) * vy) / length_squared).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let dx = px - (x0 + t * vx);
                let dy = py - (y0 + t * vy);
                let distance = (dx * dx + dy * dy).sqrt();
                let coverage = ((half + 0.5 - distance).clamp(0.0, 1.0) * 255.0) as u8;
                self.blend_covered(column, row, color, coverage);
            }
        }
        self.damage.add(clipped);
    }

    /// Fill a simple polygon with the even-odd rule: solid interior spans are filled directly,
    /// and boundary pixels get 4x supersampled coverage for antialiased edges. Used by diagram shapes.
    pub fn fill_polygon(&mut self, points: &[(f32, f32)], color: Color) {
        if points.len() < 3 || color.a == 0 {
            return;
        }
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for &(x, y) in points {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        let bounds = RectI::new(
            min_x.floor() as i32,
            min_y.floor() as i32,
            (max_x.ceil() - min_x.floor()) as i32,
            (max_y.ceil() - min_y.floor()) as i32,
        );
        let Some(clipped) = self.clip.current().intersection(bounds) else {
            return;
        };
        for row in clipped.y..clipped.bottom() {
            let py = row as f32 + 0.5;
            let mut crossings: Vec<f32> = Vec::with_capacity(points.len());
            for index in 0..points.len() {
                let (x0, y0) = points[index];
                let (x1, y1) = points[(index + 1) % points.len()];
                if (y0 <= py) != (y1 <= py) {
                    let t = (py - y0) / (y1 - y0);
                    crossings.push(x0 + t * (x1 - x0));
                }
            }
            crossings.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            for pair in crossings.chunks(2) {
                if pair.len() < 2 {
                    break;
                }
                let (entry, exit) = (pair[0], pair[1]);
                let solid_start = (entry - 0.5).ceil() as i32;
                let solid_end = (exit - 0.5).floor() as i32;
                let span_start = solid_start.max(clipped.x).min(clipped.right());
                let span_end = solid_end.max(span_start).min(clipped.right());
                if span_start < span_end {
                    self.fill_rect(RectI::new(span_start, row, span_end - span_start, 1), color);
                }
                for column in [entry.floor() as i32, exit.floor() as i32] {
                    if column >= span_start && column < span_end {
                        continue;
                    }
                    if column < clipped.x || column >= clipped.right() {
                        continue;
                    }
                    let coverage = polygon_coverage(column as f32 + 0.5, py, points);
                    self.blend_covered(column, row, color, coverage);
                }
            }
        }
        self.damage.add(clipped);
    }

    pub fn blit_image(&mut self, x: i32, y: i32, image: &RgbaImage) {
        self.blit_image_scaled(x, y, image.width as i32, image.height as i32, image);
    }

    /// Resample a high-resolution source bitmap to the target size when drawing.
    pub fn blit_image_scaled(
        &mut self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        image: &RgbaImage,
    ) {
        if width <= 0 || height <= 0 || image.width == 0 || image.height == 0 {
            return;
        }
        let rect = RectI::new(x, y, width, height);
        let Some(clipped) = self.clip.current().intersection(rect) else {
            return;
        };
        let scale_x = image.width as f32 / width as f32;
        let scale_y = image.height as f32 / height as f32;
        let shrink_x = scale_x > 1.0;
        let shrink_y = scale_y > 1.0;
        for row in clipped.y..clipped.bottom() {
            let source_y = if shrink_y {
                (row - y) as f32 * scale_y
            } else {
                ((row - y) as f32 + 0.5) * scale_y - 0.5
            };
            let source_y_end = if shrink_y {
                (row + 1 - y) as f32 * scale_y
            } else {
                source_y + 1.0
            };
            for column in clipped.x..clipped.right() {
                let source_x = if shrink_x {
                    (column - x) as f32 * scale_x
                } else {
                    ((column - x) as f32 + 0.5) * scale_x - 0.5
                };
                let source_x_end = if shrink_x {
                    (column + 1 - x) as f32 * scale_x
                } else {
                    source_x + 1.0
                };
                let color = if shrink_x || shrink_y {
                    sample_area(image, source_x, source_x_end, source_y, source_y_end)
                } else {
                    sample_bilinear(image, source_x, source_y)
                };
                let index = row as usize * self.target.width as usize + column as usize;
                if let Some(&dst) = self.target.pixels.get(index) {
                    let blended = over_u32(dst, color);
                    if let Some(slot) = self.target.pixels.get_mut(index) {
                        *slot = blended;
                    }
                }
            }
        }
        self.damage.add(clipped);
    }
}

/// Coverage of a polygon at a pixel center via 2x2 supersampling with the even-odd rule.
fn polygon_coverage(px: f32, py: f32, points: &[(f32, f32)]) -> u8 {
    let mut hits = 0u8;
    for (dx, dy) in [(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)] {
        if point_in_polygon(px + dx, py + dy, points) {
            hits += 1;
        }
    }
    hits * 64
}

/// Even-odd point-in-polygon test for a simple polygon.
fn point_in_polygon(px: f32, py: f32, points: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let count = points.len();
    let mut j = count - 1;
    for i in 0..count {
        let (xi, yi) = points[i];
        let (xj, yj) = points[j];
        if (yi > py) != (yj > py) {
            let t = (py - yi) / (yj - yi);
            let x_cross = xi + t * (xj - xi);
            if px < x_cross {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Coverage of a rounded rectangle at a pixel center: approximates area coverage using signed distance.
fn round_rect_coverage(px: f32, py: f32, rect: RectI, radius: f32) -> u8 {
    let half_width = rect.width as f32 * 0.5;
    let half_height = rect.height as f32 * 0.5;
    let center_x = rect.x as f32 + half_width;
    let center_y = rect.y as f32 + half_height;
    let qx = (px - center_x).abs() - (half_width - radius);
    let qy = (py - center_y).abs() - (half_height - radius);
    let outside_x = qx.max(0.0);
    let outside_y = qy.max(0.0);
    let outside = (outside_x * outside_x + outside_y * outside_y).sqrt();
    let inside = qx.max(qy).min(0.0);
    let distance = outside + inside - radius;
    ((0.5 - distance).clamp(0.0, 1.0) * 255.0).round() as u8
}

fn sample_bilinear(image: &RgbaImage, x: f32, y: f32) -> Color {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let mut red = 0.0;
    let mut green = 0.0;
    let mut blue = 0.0;
    let mut alpha = 0.0;
    let mut accumulate = |color: Color, weight: f32| {
        let a = color.a as f32;
        red += color.r as f32 * a * weight / 255.0;
        green += color.g as f32 * a * weight / 255.0;
        blue += color.b as f32 * a * weight / 255.0;
        alpha += a * weight;
    };
    accumulate(pixel_clamped(image, x0, y0), (1.0 - fx) * (1.0 - fy));
    accumulate(pixel_clamped(image, x0 + 1, y0), fx * (1.0 - fy));
    accumulate(pixel_clamped(image, x0, y0 + 1), (1.0 - fx) * fy);
    accumulate(pixel_clamped(image, x0 + 1, y0 + 1), fx * fy);
    unpremultiplied(red, green, blue, alpha, 1.0)
}

/// When shrinking, apply box filtering based on each source pixel's covered area to avoid aliasing on curved edges from point sampling.
fn sample_area(image: &RgbaImage, x0: f32, x1: f32, y0: f32, y1: f32) -> Color {
    let x0 = x0.max(0.0);
    let y0 = y0.max(0.0);
    let x1 = x1.min(image.width as f32);
    let y1 = y1.min(image.height as f32);
    if x1 <= x0 || y1 <= y0 {
        return Color::TRANSPARENT;
    }
    let mut red = 0.0;
    let mut green = 0.0;
    let mut blue = 0.0;
    let mut alpha = 0.0;
    let mut total = 0.0;
    for sy in y0.floor() as i32..y1.ceil() as i32 {
        let wy = (y1.min(sy as f32 + 1.0) - y0.max(sy as f32)).max(0.0);
        if wy == 0.0 {
            continue;
        }
        for sx in x0.floor() as i32..x1.ceil() as i32 {
            let wx = (x1.min(sx as f32 + 1.0) - x0.max(sx as f32)).max(0.0);
            if wx == 0.0 {
                continue;
            }
            let color = pixel_clamped(image, sx, sy);
            let a = color.a as f32;
            let weight = wx * wy;
            red += color.r as f32 * a * weight / 255.0;
            green += color.g as f32 * a * weight / 255.0;
            blue += color.b as f32 * a * weight / 255.0;
            alpha += a * weight;
            total += weight;
        }
    }
    unpremultiplied(red, green, blue, alpha, total)
}

/// Convert accumulated premultiplied channels and alpha back into a straight-alpha color.
fn unpremultiplied(red: f32, green: f32, blue: f32, alpha: f32, total: f32) -> Color {
    if total <= 0.0 || alpha <= 0.0 {
        return Color::TRANSPARENT;
    }
    Color::new(
        (red * 255.0 / alpha).round().clamp(0.0, 255.0) as u8,
        (green * 255.0 / alpha).round().clamp(0.0, 255.0) as u8,
        (blue * 255.0 / alpha).round().clamp(0.0, 255.0) as u8,
        (alpha / total).round().clamp(0.0, 255.0) as u8,
    )
}

fn pixel_clamped(image: &RgbaImage, x: i32, y: i32) -> Color {
    let x = x.clamp(0, image.width as i32 - 1) as u32;
    let y = y.clamp(0, image.height as i32 - 1) as u32;
    image.get(x, y).unwrap_or(Color::TRANSPARENT)
}

#[cfg(test)]
mod tests {
    use super::Rasterizer;
    use crate::buffer::PixelTarget;
    use rr_core::{Color, RectI};
    use rr_image::RgbaImage;

    #[test]
    fn fill_rect_respects_clip() {
        let mut pixels = vec![0u32; 4 * 4];
        let mut rasterizer = Rasterizer::new(PixelTarget::new(4, 4, &mut pixels));
        rasterizer.push_clip(RectI::new(1, 1, 2, 2));
        rasterizer.fill_rect(RectI::new(0, 0, 4, 4), Color::WHITE);
        assert_eq!(rasterizer.target.get(0, 0), Some(0));
        assert_eq!(
            rasterizer.target.get(1, 1),
            Some(Color::WHITE.to_xrgb_u32())
        );
    }

    #[test]
    fn smooth_line_antialiases_diagonal_edges() {
        let mut pixels = vec![0u32; 24 * 24];
        let mut rasterizer = Rasterizer::new(PixelTarget::new(24, 24, &mut pixels));
        rasterizer.stroke_line_smooth(3.25, 20.5, 20.75, 3.5, 1.3, Color::WHITE);

        let white = Color::WHITE.to_xrgb_u32();
        let mut shades = std::collections::HashSet::new();
        for y in 0..24 {
            for x in 0..24 {
                let value = rasterizer.target.get(x, y).unwrap();
                assert!(value <= white);
                if value > 0 && value < white {
                    shades.insert(value);
                }
            }
        }
        assert!(
            shades.len() >= 3,
            "diagonal edges should have multiple intermediate brightness levels, but got only {}",
            shades.len()
        );
    }

    #[test]
    fn fill_polygon_fills_triangle_interior_and_skips_outside() {
        let mut pixels = vec![0u32; 20 * 20];
        let mut rasterizer = Rasterizer::new(PixelTarget::new(20, 20, &mut pixels));
        rasterizer.fill_polygon(&[(2.0, 2.0), (18.0, 6.0), (10.0, 18.0)], Color::WHITE);
        let white = Color::WHITE.to_xrgb_u32();
        assert_eq!(rasterizer.target.get(10, 8), Some(white));
        assert_eq!(rasterizer.target.get(0, 0), Some(0));
        assert_eq!(rasterizer.target.get(19, 19), Some(0));
        assert_eq!(rasterizer.damage.rect(), RectI::new(2, 2, 16, 16));
    }

    #[test]
    fn fill_polygon_respects_clip() {
        let mut pixels = vec![0u32; 20 * 20];
        let mut rasterizer = Rasterizer::new(PixelTarget::new(20, 20, &mut pixels));
        rasterizer.push_clip(RectI::new(4, 4, 12, 12));
        rasterizer.fill_polygon(&[(2.0, 2.0), (18.0, 6.0), (10.0, 18.0)], Color::WHITE);
        assert_eq!(rasterizer.target.get(2, 2), Some(0));
        assert_eq!(rasterizer.target.get(10, 8).is_some(), true);
    }

    #[test]
    fn fill_round_rect_antialiases_corners() {
        let mut pixels = vec![0u32; 20 * 20];
        let mut rasterizer = Rasterizer::new(PixelTarget::new(20, 20, &mut pixels));
        rasterizer.fill_round_rect(RectI::new(0, 0, 20, 20), 8, Color::WHITE);

        let white = Color::WHITE.to_xrgb_u32();
        assert_eq!(rasterizer.target.get(0, 0), Some(0));
        assert_eq!(rasterizer.target.get(10, 10), Some(white));
        let mut shades = std::collections::HashSet::new();
        for y in 0..8 {
            for x in 0..8 {
                let value = rasterizer.target.get(x, y).unwrap();
                if value > 0 && value < white {
                    shades.insert(value);
                }
            }
        }
        assert!(
            shades.len() >= 3,
            "rounded edges should have multiple intermediate brightness levels, but got only {}",
            shades.len()
        );
        assert_eq!(rasterizer.damage.rect(), RectI::new(0, 0, 20, 20));
    }

    #[test]
    fn fill_round_rect_respects_clip() {
        let mut pixels = vec![0u32; 20 * 20];
        let mut rasterizer = Rasterizer::new(PixelTarget::new(20, 20, &mut pixels));
        rasterizer.push_clip(RectI::new(4, 4, 10, 10));
        rasterizer.fill_round_rect(RectI::new(0, 0, 20, 20), 8, Color::WHITE);
        assert_eq!(rasterizer.target.get(2, 2), Some(0));
        assert_eq!(
            rasterizer.target.get(10, 10),
            Some(Color::WHITE.to_xrgb_u32())
        );
        assert_eq!(rasterizer.damage.rect(), RectI::new(4, 4, 10, 10));
    }

    #[test]
    fn blit_image_scaled_downsample_averages_source_pixels() {
        let mut source = RgbaImage::new(2, 2);
        source.set(0, 0, Color::WHITE);
        let mut pixels = vec![0u32];
        let mut rasterizer = Rasterizer::new(PixelTarget::new(1, 1, &mut pixels));
        rasterizer.blit_image_scaled(0, 0, 1, 1, &source);

        let blended = Color::from_xrgb_u32(rasterizer.target.get(0, 0).unwrap());
        assert_eq!(blended.r, 64);
        assert_eq!(blended.g, 64);
        assert_eq!(blended.b, 64);
    }

    #[test]
    fn blit_image_scaled_downsample_keeps_edge_color() {
        let mut source = RgbaImage::new(2, 1);
        source.set(0, 0, Color::WHITE);
        let mut pixels = vec![0u32];
        let mut rasterizer = Rasterizer::new(PixelTarget::new(1, 1, &mut pixels));
        rasterizer.blit_image_scaled(0, 0, 1, 1, &source);

        let blended = Color::from_xrgb_u32(rasterizer.target.get(0, 0).unwrap());
        assert_eq!(blended.r, 128);
        assert_eq!(blended.g, 128);
        assert_eq!(blended.b, 128);
    }
}
