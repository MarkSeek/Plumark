//! Basic Flex row layout: distribute available width by weight.

use rr_core::{Rect, Size, Vec2};

pub fn row(origin: Vec2, available: Size, weights: &[f32], spacing: f32) -> Vec<Rect> {
    let total_weight: f32 = weights.iter().sum();
    if total_weight <= 0.0 {
        return Vec::new();
    }
    let gaps = spacing * weights.len().saturating_sub(1) as f32;
    let usable = (available.width - gaps).max(0.0);
    let mut cursor = origin;
    weights
        .iter()
        .map(|weight| {
            let width = usable * weight / total_weight;
            let rect = Rect::new(cursor.x, cursor.y, width, available.height);
            cursor.x += width + spacing;
            rect
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::row;
    use rr_core::{Size, Vec2};

    #[test]
    fn distributes_remaining_width() {
        let rects = row(Vec2::ZERO, Size::new(100.0, 20.0), &[1.0, 3.0], 0.0);
        assert_eq!(rects[0].width, 25.0);
        assert_eq!(rects[1].width, 75.0);
    }
}
