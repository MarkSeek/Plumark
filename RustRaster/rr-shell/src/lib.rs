//! rr-shell — winit event loop, window lifecycle, and dirty-flag scheduling
//!
//! See plumark.md's layering plan for responsibilities. Currently only the Windows backend is implemented.

pub mod runner;

pub use runner::{
    run, run_with_setup, App, ApproxMeasurer, RedrawHandle, ResizeEdge, Runner, TextMeasurer,
    WindowAction, WindowConfig, WindowGeometry,
};
