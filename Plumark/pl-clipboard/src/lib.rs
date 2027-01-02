//! pl-clipboard — Clipboard read/write and rich-text/plain-text conversion
//!
//! Each call creates an independent clipboard handle to avoid sharing platform objects
//! across threads. Images are returned as RGBA8 bytes; the caller decides the on-disk
//! format and the Markdown reference inserted into the editor.

use std::borrow::Cow;

use arboard::{Clipboard, ImageData};
use rr_widget::TextClipboard;

/// Adapter exposing the system clipboard to the shared `rr-widget` text input interaction helpers.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlClipboard;

impl TextClipboard for PlClipboard {
    fn write_text(&self, text: &str) -> bool {
        write_text(text)
    }

    fn read_text(&self) -> Option<String> {
        read_text()
    }
}

/// An RGBA8 image from the system clipboard.
#[derive(Debug, Clone)]
pub struct ClipImage {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

/// Writes plain text to the system clipboard. Empty text does not overwrite existing content.
pub fn write_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    Clipboard::new()
        .and_then(|mut clipboard| clipboard.set_text(text.to_owned()))
        .is_ok()
}

/// Reads plain text from the system clipboard; returns `None` if the clipboard is
/// unavailable or contains no text.
pub fn read_text() -> Option<String> {
    Clipboard::new()
        .and_then(|mut clipboard| clipboard.get_text())
        .ok()
}

/// Writes an RGBA8 image to the system clipboard; invalid dimensions or empty buffers do not touch the clipboard.
pub fn write_image(width: u32, height: u32, rgba: &[u8]) -> bool {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4));
    if width == 0 || height == 0 || expected != Some(rgba.len()) {
        return false;
    }
    Clipboard::new()
        .and_then(|mut clipboard| {
            clipboard.set_image(ImageData {
                width: width as usize,
                height: height as usize,
                bytes: Cow::Borrowed(rgba),
            })
        })
        .is_ok()
}

/// Reads an image from the system clipboard; returns `None` if the clipboard is
/// unavailable or contains no image.
pub fn read_image() -> Option<ClipImage> {
    let image = Clipboard::new()
        .and_then(|mut clipboard| clipboard.get_image())
        .ok()?;
    if image.width == 0 || image.height == 0 || image.bytes.is_empty() {
        return None;
    }
    Some(ClipImage {
        width: image.width as u32,
        height: image.height as u32,
        bytes: image.bytes.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_does_not_touch_clipboard() {
        assert!(!write_text(""));
    }

    #[test]
    fn invalid_image_dimensions_are_rejected() {
        assert!(!write_image(0, 2, &[]));
        assert!(!write_image(2, 2, &[0; 3]));
    }
}
