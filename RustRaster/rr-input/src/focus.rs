//! Focus state tracking.

use rr_core::WidgetId;

#[derive(Debug, Default, Clone)]
pub struct FocusState {
    focused: Option<WidgetId>,
}

impl FocusState {
    pub fn focus(&mut self, id: WidgetId) {
        self.focused = Some(id);
    }

    pub fn clear(&mut self) {
        self.focused = None;
    }

    pub fn focused(&self) -> Option<WidgetId> {
        self.focused
    }

    pub fn is_focused(&self, id: WidgetId) -> bool {
        self.focused == Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::FocusState;
    use rr_core::WidgetId;

    #[test]
    fn tracks_focus() {
        let mut state = FocusState::default();
        let id = WidgetId::new(7);
        state.focus(id);
        assert!(state.is_focused(id));
        state.clear();
        assert_eq!(state.focused(), None);
    }
}
