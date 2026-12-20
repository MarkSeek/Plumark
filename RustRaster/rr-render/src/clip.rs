//! Clip rectangle stack and dirty rectangle merging.

use rr_core::RectI;

/// Stack of nested clip regions, with the canvas bounds at the bottom.
#[derive(Debug)]
pub struct ClipStack {
    stack: Vec<RectI>,
}

impl ClipStack {
    pub fn new(bounds: RectI) -> Self {
        Self {
            stack: vec![bounds],
        }
    }

    pub fn current(&self) -> RectI {
        *self
            .stack
            .last()
            .expect("clip stack should always contain the canvas bounds")
    }

    pub fn push(&mut self, rect: RectI) {
        let clipped = self
            .current()
            .intersection(rect)
            .unwrap_or_else(RectI::default);
        self.stack.push(clipped);
    }

    pub fn pop(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
    }
}

/// Smallest bounding rectangle affected by this draw, for later partial presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Damage(RectI);

impl Damage {
    pub fn none() -> Self {
        Self(RectI::default())
    }

    pub fn rect(self) -> RectI {
        self.0
    }

    pub fn is_empty(self) -> bool {
        self.0.width <= 0 || self.0.height <= 0
    }

    pub fn add(&mut self, rect: RectI) {
        if rect.width <= 0 || rect.height <= 0 {
            return;
        }
        self.0 = if self.is_empty() {
            rect
        } else {
            self.0.union(rect)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::{ClipStack, Damage};
    use rr_core::RectI;

    #[test]
    fn clip_intersection() {
        let mut stack = ClipStack::new(RectI::new(0, 0, 100, 100));
        stack.push(RectI::new(20, 20, 50, 50));
        assert_eq!(stack.current(), RectI::new(20, 20, 50, 50));
        stack.push(RectI::new(0, 0, 30, 30));
        assert_eq!(stack.current(), RectI::new(20, 20, 10, 10));
        stack.pop();
        assert_eq!(stack.current(), RectI::new(20, 20, 50, 50));
    }

    #[test]
    fn damage_unions() {
        let mut damage = Damage::none();
        damage.add(RectI::new(0, 0, 10, 10));
        damage.add(RectI::new(20, 20, 10, 10));
        assert_eq!(damage.rect(), RectI::new(0, 0, 30, 30));
    }
}
