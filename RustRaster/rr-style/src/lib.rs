//! rr-style — Style engine: theme tokens, style resolution, and inheritance
//!
//! See plumark.md's layering plan for responsibilities. Currently provides theme tokens and default light/dark themes.

pub mod theme;
pub mod tokens;

pub use theme::Theme;
pub use tokens::ThemeTokens;
