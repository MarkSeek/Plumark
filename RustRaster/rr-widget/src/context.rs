//! Immediate-mode widget context.

use rr_core::{RectI, WidgetId};
use rr_frame::Frame;
use rr_input::FocusState;

/// Shared state needed for widget drawing: command buffer, pointer position, focus, and this frame's click target.
pub struct WidgetCtx<'a> {
    pub frame: &'a mut Frame,
    pub pointer: (i32, i32),
    pub focus: &'a FocusState,
    pub clicked: Option<WidgetId>,
    /// Last-frame hovered widget ID, when hover state is supplied by the application.
    pub hovered: Option<WidgetId>,
}

impl WidgetCtx<'_> {
    pub fn pointer_hits(&self, rect: RectI) -> bool {
        let (x, y) = self.pointer;
        x >= rect.x && x < rect.right() && y >= rect.y && y < rect.bottom()
    }
}
