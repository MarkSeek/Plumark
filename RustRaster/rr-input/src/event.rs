//! Unified input event types. All coordinates are in physical pixels.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
}

/// Keyboard modifier state; the shell syncs it to the app when it changes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyModifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    PointerDown {
        x: i32,
        y: i32,
        button: PointerButton,
    },
    PointerUp {
        x: i32,
        y: i32,
        button: PointerButton,
    },
    PointerMove {
        x: i32,
        y: i32,
    },
    Wheel {
        x: i32,
        y: i32,
        delta: f32,
    },
    /// Modifier state change, used for Shift-selection, Ctrl shortcuts, and so on.
    ModifiersChanged {
        modifiers: KeyModifiers,
    },
    KeyDown {
        key: String,
        /// Text produced by the key press; for IME input such as Chinese this is usually `None`, with the text provided by ImeCommit.
        text: Option<String>,
    },
    KeyUp {
        key: String,
        text: Option<String>,
    },
    /// The IME was activated; Preedit/Commit events will follow.
    ImeEnabled,
    /// The IME was deactivated; pre-edit text should be cleared.
    ImeDisabled,
    /// Pre-edit text currently being composed; `cursor` is a byte range.
    ImePreedit {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    /// Final text committed by the IME, to be inserted at the cursor position.
    ImeCommit {
        text: String,
    },
    Resized {
        width: u32,
        height: u32,
    },
}
