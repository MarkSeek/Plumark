//! Vertical/horizontal stack layout.

use rr_core::{Rect, Size, Vec2};

pub fn vertical(origin: Vec2, sizes: &[Size], spacing: f32) -> Vec<Rect> {
    let mut cursor = origin;
    sizes
        .iter()
        .map(|size| {
            let rect = Rect::from_origin_size(cursor, *size);
            cursor.y += size.height + spacing;
            rect
        })
        .collect()
}

pub fn horizontal(origin: Vec2, sizes: &[Size], spacing: f32) -> Vec<Rect> {
    let mut cursor = origin;
    sizes
        .iter()
        .map(|size| {
            let rect = Rect::from_origin_size(cursor, *size);
            cursor.x += size.width + spacing;
            rect
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{horizontal, vertical};
    use rr_core::{Size, Vec2};

    #[test]
    fn vertical_stacks_with_spacing() {
        let rects = vertical(
            Vec2::new(0.0, 0.0),
            &[Size::new(10.0, 20.0), Size::new(10.0, 30.0)],
            5.0,
        );
        assert_eq!(rects[1].y, 25.0);
    }

    #[test]
    fn horizontal_stacks_with_spacing() {
        let rects = horizontal(
            Vec2::new(0.0, 0.0),
            &[Size::new(10.0, 20.0), Size::new(20.0, 20.0)],
            5.0,
        );
        assert_eq!(rects[1].x, 15.0);
    }
}
