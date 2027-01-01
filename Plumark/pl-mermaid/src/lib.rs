//! pl-mermaid — Native parsing and layout of a practical Mermaid subset for Markdown preview.
//!
//! Covers the four most common diagram kinds: `flowchart`, `sequenceDiagram`, `pie`,
//! `stateDiagram(-v2)` and `classDiagram`. The output is a backend-independent list of
//! shapes, polylines and text labels, which pl-view translates into immediate-mode draw
//! commands. Any syntax outside the supported subset returns a `MermaidError` so the
//! caller can fall back to rendering the block as an ordinary code block.

pub mod class;
pub mod error;
pub mod flowchart;
pub mod layout;
pub mod model;
pub mod pie;
pub mod sequence;
pub mod state;
pub mod theme;

pub use error::MermaidError;
pub use model::{ArrowHead, MermaidLayout, Shape, TextLabel};
pub use theme::MermaidTheme;

use rr_text::TextMeasurer;

/// Parse and lay out one Mermaid diagram source within `max_width` logical pixels.
///
/// `font_size` is the base label size; diagram kinds may scale it slightly internally.
/// Returns `MermaidError` with the offending line for unsupported or invalid syntax.
pub fn render(
    source: &str,
    max_width: f32,
    font_size: f32,
    measurer: &mut dyn TextMeasurer,
    theme: &MermaidTheme,
) -> Result<MermaidLayout, MermaidError> {
    let head = source
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let keyword = head
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match keyword.as_str() {
        "flowchart" | "graph" => flowchart::layout(source, max_width, font_size, measurer, theme),
        "sequencediagram" => sequence::layout(source, max_width, font_size, measurer, theme),
        "pie" => pie::layout(source, max_width, font_size, measurer, theme),
        "statediagram" | "statediagram-v2" => {
            state::layout(source, max_width, font_size, measurer, theme)
        }
        "classdiagram" => class::layout(source, max_width, font_size, measurer, theme),
        _ => Err(MermaidError::new(
            1,
            format!("unsupported diagram kind `{head}`"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rr_text::ApproxMeasurer;

    #[test]
    fn dispatches_each_documented_kind() {
        let mut measurer = ApproxMeasurer;
        let theme = MermaidTheme::default();
        let sources = [
            ("flowchart TD\nA[Start] --> B[End]", true),
            ("graph LR\nA --> B", true),
            ("sequenceDiagram\nA->>B: hi", true),
            ("pie title Demo\n\"a\" : 1", true),
            ("stateDiagram-v2\n[*] --> S1", true),
            ("classDiagram\nclass Foo", true),
            ("vega-lite whatever", false),
            ("", false),
        ];
        for (source, ok) in sources {
            let result = render(source, 600.0, 14.0, &mut measurer, &theme);
            assert_eq!(result.is_ok(), ok, "unexpected result for {source:?}");
        }
    }

    #[test]
    fn errors_carry_the_offending_line() {
        let mut measurer = ApproxMeasurer;
        let theme = MermaidTheme::default();
        let error = render(
            "flowchart TD\nA[\nbroken",
            600.0,
            14.0,
            &mut measurer,
            &theme,
        )
        .expect_err("unterminated shape must fail");
        assert_eq!(error.line, 2);
    }
}
