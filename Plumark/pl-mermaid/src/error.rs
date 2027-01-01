//! Parse failure details, used by pl-view to fall back to code-block rendering.

use std::fmt;

/// An error with the 1-based source line that caused it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MermaidError {
    pub line: usize,
    pub message: String,
}

impl MermaidError {
    pub fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for MermaidError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for MermaidError {}
