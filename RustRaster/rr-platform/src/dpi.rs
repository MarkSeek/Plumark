//! Conversion between logical and physical pixels.

/// A scaling factor constructed from winit's `scale_factor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DpiScale(f32);

impl Default for DpiScale {
    fn default() -> Self {
        Self(1.0)
    }
}

impl DpiScale {
    pub fn new(scale: f32) -> Self {
        Self(scale.max(0.25))
    }

    pub fn scale(self) -> f32 {
        self.0
    }

    /// Convert logical coordinates to physical pixel coordinates (rounded).
    pub fn to_physical(self, logical: f32) -> i32 {
        (logical * self.0).round() as i32
    }

    /// Convert physical pixel coordinates back to logical coordinates.
    pub fn to_logical(self, physical: i32) -> f32 {
        physical as f32 / self.0
    }
}

#[cfg(test)]
mod tests {
    use super::DpiScale;

    #[test]
    fn converts_both_directions() {
        let scale = DpiScale::new(1.5);
        assert_eq!(scale.to_physical(10.0), 15);
        assert_eq!(scale.to_logical(15), 10.0);
    }
}
