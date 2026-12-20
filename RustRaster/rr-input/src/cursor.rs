//! Mouse cursor shapes: requested by the app layer and mapped to platform cursors by the shell.

/// Cursor shape requested by the app from the shell.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CursorKind {
    #[default]
    Default,
    /// Horizontal drag, i.e. the `<->` shape.
    EwResize,
    /// Vertical drag, i.e. the `<^>` shape.
    NsResize,
    /// Top-left/bottom-right drag, i.e. the diagonal `<>` shape.
    NwseResize,
    /// Top-right/bottom-left drag, i.e. the diagonal `<>` shape.
    NeswResize,
    /// Text input area, i.e. the I-beam shape.
    Text,
    /// Actively dragging an item, i.e. the closed-hand shape.
    Grabbing,
}
