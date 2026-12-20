//! pl-math — Parsing and layout of commonly used LaTeX math formulas
//!
//! Covers only the common subset needed for Markdown preview: subscripts/superscripts,
//! fractions, square roots, sum/integral limits, bmatrix matrices, and Greek letters.
//! The output is a set of glyphs/rules decoupled from any drawing backend, which pl-view
//! translates into immediate-mode draw commands.

pub mod ast;
pub mod layout;
pub mod lexer;
pub mod model;
pub mod parser;

pub use layout::{layout, layout_display};
pub use model::{MathGlyph, MathLayout, MathRule};

#[cfg(test)]
mod tests {
    use super::*;
    use rr_text::ApproxMeasurer;

    #[test]
    fn renders_all_section_fourteen_examples() {
        let examples = [
            "E = mc^2",
            "a^2 + b^2 = c^2",
            "\\frac{a+b}{c+d}",
            "\\sqrt{x^2+y^2}",
            "\\sum_{i=1}^{n} i = \\frac{n(n+1)}{2}",
            "\\int_{0}^{\\infty} e^{-x} dx = 1",
            "\\begin{bmatrix} 1 & 2 \\\\ 3 & 4 \\end{bmatrix}",
            "\\alpha + \\beta = \\gamma",
        ];
        let mut measurer = ApproxMeasurer;
        for tex in examples {
            let result = layout(tex, 16.0, &mut measurer);
            assert!(!result.glyphs.is_empty(), "empty layout for {tex}");
            assert!(result.width > 0.0, "zero width for {tex}");
            assert!(result.ascent > 0.0, "zero ascent for {tex}");
        }
    }

    #[test]
    fn greek_glyphs_are_italic_in_layout() {
        let mut measurer = ApproxMeasurer;
        let result = layout("\\alpha + \\omega = \\sum", 16.0, &mut measurer);
        let italic: Vec<_> = result
            .glyphs
            .iter()
            .filter(|glyph| glyph.italic)
            .map(|glyph| glyph.text.as_str())
            .collect();
        assert_eq!(italic, ["α", "ω"]);
    }

    #[test]
    fn integral_maps_upper_limit_glyph() {
        let mut measurer = ApproxMeasurer;
        let result = layout("\\int_{0}^{\\infty} e^{-x} dx = 1", 16.0, &mut measurer);
        assert!(result.glyphs.iter().any(|glyph| glyph.text == "∫"));
        assert!(result.glyphs.iter().any(|glyph| glyph.text == "∞"));
    }
}
