//! rr-platform — Platform backend abstraction: softbuffer, IOSurface, Wayland/X11, Windows
//!
//! See plumark.md's layering plan for responsibilities. Currently only the Windows + softbuffer backend is implemented.

pub mod dpi;
pub mod surface;

pub use dpi::DpiScale;
pub use surface::{Pixels, WindowsSurface};
