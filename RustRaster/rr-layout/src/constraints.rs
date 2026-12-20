//! Size constraints.

use rr_core::Size;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Constraints {
    pub min: Size,
    pub max: Size,
}

impl Constraints {
    pub fn new(min_width: f32, min_height: f32, max_width: f32, max_height: f32) -> Self {
        Self {
            min: Size::new(min_width, min_height),
            max: Size::new(max_width, max_height),
        }
    }

    pub fn loose(max: Size) -> Self {
        Self::new(0.0, 0.0, max.width, max.height)
    }

    pub fn tight(size: Size) -> Self {
        Self::new(size.width, size.height, size.width, size.height)
    }

    pub fn constrain(&self, size: Size) -> Size {
        Size::new(
            size.width.clamp(self.min.width, self.max.width),
            size.height.clamp(self.min.height, self.max.height),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Constraints;
    use rr_core::Size;

    #[test]
    fn constrains_size() {
        let constraints = Constraints::loose(Size::new(100.0, 50.0));
        assert_eq!(
            constraints.constrain(Size::new(200.0, 20.0)),
            Size::new(100.0, 20.0)
        );
    }
}
