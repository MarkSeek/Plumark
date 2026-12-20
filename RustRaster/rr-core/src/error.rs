//! RustRaster public error types.

use std::fmt;

#[derive(Debug)]
pub enum RrError {
    Io(std::io::Error),
    Font(String),
    Platform(String),
    Raster(String),
    InvalidState(String),
}

impl fmt::Display for RrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "I/O error: {error}"),
            Self::Font(message) => write!(f, "Font error: {message}"),
            Self::Platform(message) => write!(f, "Platform error: {message}"),
            Self::Raster(message) => write!(f, "Rasterization error: {message}"),
            Self::InvalidState(message) => write!(f, "Invalid state: {message}"),
        }
    }
}

impl std::error::Error for RrError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for RrError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

pub type Result<T> = std::result::Result<T, RrError>;
