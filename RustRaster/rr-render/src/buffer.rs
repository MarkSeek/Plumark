//! Mutable pixel target: a platform-independent frame canvas for the render layer.

/// Row-major, XRGB8-format CPU pixel target.
#[derive(Debug)]
pub struct PixelTarget<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: &'a mut [u32],
}

impl<'a> PixelTarget<'a> {
    pub fn new(width: u32, height: u32, pixels: &'a mut [u32]) -> Self {
        debug_assert_eq!(
            pixels.len(),
            (width as usize).saturating_mul(height as usize),
            "pixel buffer length must match the dimensions"
        );
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn put(&mut self, x: i32, y: i32, color: u32) {
        if x < 0 || y < 0 {
            return;
        }
        let (x, y) = (x as usize, y as usize);
        if x >= self.width as usize || y >= self.height as usize {
            return;
        }
        let index = y * self.width as usize + x;
        if let Some(slot) = self.pixels.get_mut(index) {
            *slot = color;
        }
    }

    pub fn get(&self, x: i32, y: i32) -> Option<u32> {
        if x < 0 || y < 0 {
            return None;
        }
        let (x, y) = (x as usize, y as usize);
        if x >= self.width as usize || y >= self.height as usize {
            return None;
        }
        self.pixels.get(y * self.width as usize + x).copied()
    }
}
