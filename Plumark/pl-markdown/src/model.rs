//! Markdown render model: blocks, inline spans, and source offsets.

use std::ops::Range;

/// A color value used by HTML inline styles; converting it to a draw color is the
/// view layer's responsibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HtmlColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl HtmlColor {
    /// Constructs a color from RGBA components.
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Constructs an opaque color from RGB components.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::new(r, g, b, 255)
    }
}

/// Role of a synthesized footnote span, used by the view layer for jump hits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FootnoteRole {
    /// A `[^label]` reference rendered as a superscript `[n]`.
    Reference,
    /// The `[^label]:` marker of a definition rendered as `n.`.
    Label,
}

/// Style flags for inline text, derived from Markdown syntax and common HTML tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpanStyle {
    pub bold: bool,
    /// Synthetic bold weight (0 = regular, 1..=9 = progressively thicker); H1..=H3 use 9..=7, H4..=H6 stay regular.
    pub weight: u8,
    pub italic: bool,
    pub strike: bool,
    /// HTML `<u>` and `text-decoration: underline`.
    pub underline: bool,
    pub code: bool,
    pub link: bool,
    /// HTML `<sub>`: drawn with subscript glyphs.
    pub sub: bool,
    /// HTML `<sup>`: drawn with superscript glyphs.
    pub sup: bool,
    /// Foreground color specified by `<span style="color: ...">` and similar.
    pub color: Option<HtmlColor>,
    /// Background color specified by `<span style="background-color: ...">`.
    pub background: Option<HtmlColor>,
    /// A LaTeX math formula: the text is raw TeX, typeset by pl-math.
    pub math: bool,
    /// Role of a synthesized footnote reference or definition-label span.
    pub footnote: Option<FootnoteRole>,
    /// Source byte offset of the footnote jump target, resolved after parsing.
    pub footnote_target: Option<usize>,
}

impl SpanStyle {
    /// Plain text with no additional styling.
    pub const PLAIN: Self = Self {
        bold: false,
        weight: 0,
        italic: false,
        strike: false,
        underline: false,
        code: false,
        link: false,
        sub: false,
        sup: false,
        color: None,
        background: None,
        math: false,
        footnote: None,
        footnote_target: None,
    };
}

/// Synthetic bold weight of a level 1..=6 heading: H1..=H3 use 9..=7 with swash outline emboldening,
/// while H4..=H6 stay regular (0, not bold). Weight 6 matches ordinary `**bold**` emphasis.
pub fn heading_weight(level: u8) -> u8 {
    match level {
        1 => 9,
        2 => 8,
        3 => 7,
        _ => 0,
    }
}

/// Apply the level's synthetic weight to every inline span of a bold heading block; H4..=H6 keep their own styles.
pub fn apply_heading_style(spans: &mut [InlineSpan], level: u8) {
    let weight = heading_weight(level);
    if weight == 0 {
        return;
    }
    for span in spans {
        span.style.bold = true;
        span.style.weight = weight;
    }
}

/// A piece of drawable inline text, carrying its byte range in the source.
#[derive(Debug, Clone)]
pub struct InlineSpan {
    pub text: String,
    pub style: SpanStyle,
    pub source: Range<usize>,
    /// The text came from expanding a `:shortcode:`; during layout the whole span
    /// maps back to the shortcode's source range.
    pub emoji: bool,
    /// Footnote label associated with a synthesized footnote span, used to resolve jump targets.
    pub footnote_label: Option<String>,
}

/// The presentation type of a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Heading(u8),
    ListItem {
        ordered: bool,
        depth: usize,
        index: usize,
        checked: Option<bool>,
    },
    Quote,
    Code,
    Table,
    Image,
    Rule,
    Html,
    /// A standalone block-level math formula.
    Math,
}

/// The concrete content of a block.
#[derive(Debug, Clone)]
pub enum BlockContent {
    Inlines(Vec<InlineSpan>),
    Code {
        lang: String,
        lines: Vec<String>,
    },
    Table {
        header: Vec<Vec<Vec<InlineSpan>>>,
        /// Cell source ranges corresponding to `header`, for locating clicks within
        /// the table.
        header_sources: Vec<Vec<Range<usize>>>,
        rows: Vec<Vec<Vec<InlineSpan>>>,
        /// Cell source ranges corresponding to `rows`.
        row_sources: Vec<Vec<Range<usize>>>,
    },
    Image {
        alt: String,
        dest: String,
    },
    /// The raw TeX source of a block-level formula.
    Math {
        tex: String,
    },
    Empty,
}

/// The `[^label]:` marker that begins a footnote definition.
#[derive(Debug, Clone)]
pub struct FootnoteDefinitionMarker {
    pub label: String,
    /// Source range of the `[^label]:` prefix.
    pub marker: Range<usize>,
}

/// A render block and its range in the source.
#[derive(Debug, Clone)]
pub struct RenderBlock {
    pub kind: BlockKind,
    pub content: BlockContent,
    pub source: Range<usize>,
    /// The nesting depth of the enclosing quote block; 0 means not inside a quote.
    pub quote_depth: usize,
    /// Quote container group IDs from outermost to innermost; identical IDs indicate
    /// the same BlockQuote.
    pub quote_groups: Vec<usize>,
    /// Source offset of the enclosing HTML `<details>`; `None` means not inside a
    /// collapsible region.
    pub details_start: Option<usize>,
    /// This block is the summary line of a `<details>`; clicking toggles folding.
    pub details_summary: bool,
    /// The `[^label]:` marker if this block begins a footnote definition.
    pub footnote_definition: Option<FootnoteDefinitionMarker>,
}

/// A footnote definition and its references, numbered in first-reference order.
#[derive(Debug, Clone)]
pub struct Footnote {
    pub label: String,
    pub number: usize,
    /// Source range of the `[^label]:` marker in the definition.
    pub definition: Option<Range<usize>>,
    /// Source ranges of `[^label]` references in order of appearance.
    pub references: Vec<Range<usize>>,
}

/// The result of one parse, shared by drawing and hit testing.
#[derive(Debug, Clone, Default)]
pub struct RenderDoc {
    pub blocks: Vec<RenderBlock>,
    pub footnotes: Vec<Footnote>,
}

impl RenderDoc {
    /// Whether the document has no blocks at all.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Look up a footnote by its normalized label.
    pub fn footnote(&self, label: &str) -> Option<&Footnote> {
        self.footnotes
            .iter()
            .find(|footnote| footnote.label == label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_doc_reports_empty() {
        assert!(RenderDoc::default().is_empty());
    }

    #[test]
    fn only_h1_to_h3_receive_synthetic_heading_weight() {
        assert_eq!(
            (1..=6).map(heading_weight).collect::<Vec<_>>(),
            vec![9, 8, 7, 0, 0, 0]
        );
        for level in 4..=6 {
            let mut spans = vec![InlineSpan {
                text: "Heading".to_owned(),
                style: SpanStyle::PLAIN,
                source: 0..7,
                emoji: false,
                footnote_label: None,
            }];
            apply_heading_style(&mut spans, level);
            assert!(!spans[0].style.bold, "H{level} should not be bold");
            assert_eq!(spans[0].style.weight, 0);
        }
    }
}
