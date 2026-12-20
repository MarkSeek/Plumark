//! rr-font — System font discovery, loading, fallback, and face management
//!
//! See plumark.md's layering plan for responsibilities. Currently implements Windows system font discovery.

pub mod face;
pub mod system;

pub use face::{FontFace, FontManager};
pub use system::{candidate_paths, family_from_path, fonts_directory};
