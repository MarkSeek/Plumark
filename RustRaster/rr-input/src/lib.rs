//! rr-input — Event types, hit testing, focus, and pointer/keyboard state
//!
//! See plumark.md's layering plan for responsibilities. Coordinates are uniformly in physical pixels, with DPI conversion handled by the shell.

pub mod cursor;
pub mod event;
pub mod focus;
pub mod hit_test;

pub use cursor::CursorKind;
pub use event::{Event, KeyModifiers, PointerButton};
pub use focus::FocusState;
pub use hit_test::hit_test;
