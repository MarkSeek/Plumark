//! pl-highlight — Syntax highlighting based on limn-hl, shared by code blocks and inline Markdown.
//!
//! Lexical analysis is delegated to limn-hl; this crate handles language resolution,
//! byte-range alignment, and dark-theme coloring.

pub use limn::TokenKind;
use limn::{Grammar, Registry};
use rr_core::Color;

/// A contiguous UTF-8 byte range from limn-hl, with offsets relative to the source slice
/// passed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HighlightSpan {
    pub start: usize,
    pub end: usize,
    pub kind: TokenKind,
}

impl HighlightSpan {
    /// Returns the source text corresponding to this token.
    pub fn text<'a>(&self, src: &'a str) -> &'a str {
        &src[self.start..self.end]
    }
}

impl From<limn::Token> for HighlightSpan {
    fn from(token: limn::Token) -> Self {
        Self {
            start: token.start as usize,
            end: token.end as usize,
            kind: token.kind,
        }
    }
}

fn registry() -> &'static Registry {
    limn::lang::all()
}

/// The info string of a preview code fence may carry extra parameters separated by spaces
/// or commas; look up the full name first, then the first segment.
fn lookup_language<'a>(reg: &'a Registry, lang: &str) -> Option<&'a Grammar> {
    let lang = lang.trim();
    if lang.is_empty() {
        return None;
    }
    if let Some(grammar) = reg.lookup(lang) {
        return Some(grammar);
    }
    let first = lang.split_whitespace().next()?.trim_end_matches(',');
    if !first.is_empty() {
        if let Some(grammar) = reg.lookup(first) {
            return Some(grammar);
        }
    }
    None
}

fn grammar_for(code: &str, lang: &str) -> &'static Grammar {
    let reg = registry();
    lookup_language(reg, lang)
        .or_else(|| {
            let detected = limn::detect_in(code, reg);
            reg.lookup(detected)
        })
        .unwrap_or_else(limn::lang::plain)
}

/// Splits code into tokens by language, returning tokens covering the entire slice;
/// unknown languages fall back to limn-hl's offline detection.
pub fn highlight(code: &str, lang: &str) -> Vec<HighlightSpan> {
    let reg = registry();
    let grammar = grammar_for(code, lang);
    let mut spans = Vec::new();
    limn::each_token(code, Some(grammar), Some(reg), |token| {
        spans.push(HighlightSpan::from(token));
    });
    spans
}

/// Colors for the various syntax token kinds in the dark preview area.
pub mod palette {
    use super::{Color, TokenKind};

    pub const PLAIN: Color = Color::rgb(205, 210, 222);
    pub const KEYWORD: Color = Color::rgb(187, 148, 233);
    pub const TYPE: Color = Color::rgb(94, 201, 199);
    pub const CONSTANT: Color = Color::rgb(229, 164, 108);
    pub const NUMBER: Color = Color::rgb(241, 170, 104);
    pub const STRING: Color = Color::rgb(163, 210, 130);
    pub const ESCAPE: Color = Color::rgb(226, 171, 124);
    pub const COMMENT: Color = Color::rgb(113, 122, 140);
    pub const FUNC: Color = Color::rgb(122, 172, 238);
    pub const VARIABLE: Color = Color::rgb(220, 224, 236);
    pub const PROPERTY: Color = Color::rgb(154, 182, 230);
    pub const OPERATOR: Color = Color::rgb(203, 210, 226);
    pub const PUNCTUATION: Color = Color::rgb(160, 168, 186);
    pub const SECTION: Color = Color::rgb(123, 134, 232);
    pub const INSERTED: Color = Color::rgb(126, 204, 140);
    pub const DELETED: Color = Color::rgb(226, 116, 116);
    pub const ERROR: Color = Color::rgb(240, 116, 116);

    /// Maps limn-hl semantic categories to preview-area colors.
    pub fn color(kind: TokenKind) -> Color {
        match kind {
            TokenKind::Plain => PLAIN,
            TokenKind::Keyword => KEYWORD,
            TokenKind::Type => TYPE,
            TokenKind::Constant => CONSTANT,
            TokenKind::Number => NUMBER,
            TokenKind::String => STRING,
            TokenKind::Escape => ESCAPE,
            TokenKind::Comment => COMMENT,
            TokenKind::Func => FUNC,
            TokenKind::Variable => VARIABLE,
            TokenKind::Property => PROPERTY,
            TokenKind::Operator => OPERATOR,
            TokenKind::Punctuation => PUNCTUATION,
            TokenKind::Section => SECTION,
            TokenKind::Inserted => INSERTED,
            TokenKind::Deleted => DELETED,
            TokenKind::Error => ERROR,
        }
    }
}

/// The color used by a syntax token in the preview area.
pub fn token_color(kind: TokenKind) -> Color {
    palette::color(kind)
}

/// Maps token ranges to a color for each byte in a line; the newline itself does not
/// belong to any line.
pub fn colors_for_line(
    tokens: &[HighlightSpan],
    line_start: usize,
    line_len: usize,
) -> Vec<Option<Color>> {
    let mut colors = vec![None; line_len];
    let line_end = line_start + line_len;
    for token in tokens {
        let start = token.start.max(line_start);
        let end = token.end.min(line_end);
        if start < end {
            let color = token_color(token.kind);
            colors[start - line_start..end - line_start].fill(Some(color));
        }
    }
    colors
}

/// Recognizes the opening line of a Markdown fence, returning the marker character,
/// its length, and the info string.
fn fence_info(line: &str) -> Option<(u8, usize, &str)> {
    let trimmed = line.trim_start();
    let marker = *trimmed.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|byte| *byte == marker).count();
    if count < 3 {
        return None;
    }
    Some((marker, count, trimmed[count..].trim()))
}

fn is_fence_end(line: &str, marker: u8, count: usize) -> bool {
    let trimmed = line.trim_start();
    let marker_count = trimmed.bytes().take_while(|byte| *byte == marker).count();
    marker_count >= count && trimmed[marker_count..].trim().is_empty()
}

/// Generates token colors line by line for fenced code blocks in source mode;
/// non-code lines return an empty vector.
pub fn source_line_colors(lines: &[String]) -> Vec<Vec<Option<Color>>> {
    let mut result = vec![Vec::new(); lines.len()];
    let mut index = 0;
    while index < lines.len() {
        let Some((marker, count, lang)) = fence_info(&lines[index]) else {
            index += 1;
            continue;
        };
        let mut end = index + 1;
        while end < lines.len() && !is_fence_end(&lines[end], marker, count) {
            end += 1;
        }
        let code = lines[index + 1..end].join("\n");
        let tokens = highlight(&code, lang);
        let mut line_start = 0;
        for (offset, line) in lines[index + 1..end].iter().enumerate() {
            result[index + 1 + offset] = colors_for_line(&tokens, line_start, line.len());
            line_start += line.len() + 1;
        }
        index = if end < lines.len() { end + 1 } else { end };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span_on<'a>(spans: &'a [HighlightSpan], src: &str, text: &str) -> &'a HighlightSpan {
        spans
            .iter()
            .find(|span| span.text(src) == text)
            .unwrap_or_else(|| panic!("missing token {text:?}"))
    }

    #[test]
    fn highlights_rust_tokens_with_byte_ranges() {
        let src = "fn main() { let n = 42; /* note */ }";
        let spans = highlight(src, "rust");
        let offset = src.find("42").unwrap();

        assert_eq!(span_on(&spans, src, "fn").kind, TokenKind::Keyword);
        assert_eq!(span_on(&spans, src, "42").kind, TokenKind::Number);
        assert_eq!(span_on(&spans, src, "/* note */").kind, TokenKind::Comment);
        assert_eq!(span_on(&spans, src, "42").start, offset);
    }

    #[test]
    fn accepts_fence_info_with_extra_text() {
        let src = "let x = 1;";
        let spans = highlight(src, "rust,ignore title");
        assert_eq!(span_on(&spans, src, "let").kind, TokenKind::Keyword);
    }

    #[test]
    fn unknown_language_still_covers_source() {
        let src = "fn main() { let x = 1; }";
        let spans = highlight(src, "not-a-language");
        let covered: usize = spans.iter().map(|span| span.end - span.start).sum();
        assert_eq!(covered, src.len());
        assert_eq!(spans.first().unwrap().start, 0);
        assert_eq!(spans.last().unwrap().end, src.len());
    }

    #[test]
    fn common_token_kinds_have_distinct_colors() {
        assert_ne!(
            token_color(TokenKind::Keyword),
            token_color(TokenKind::Number)
        );
        assert_ne!(
            token_color(TokenKind::String),
            token_color(TokenKind::Comment)
        );
    }

    #[test]
    fn source_line_colors_only_touch_fenced_code() {
        let lines = vec![
            "```rust".to_owned(),
            "fn main() {}".to_owned(),
            "```".to_owned(),
            "Plain text".to_owned(),
        ];
        let colors = source_line_colors(&lines);
        assert!(colors[0].is_empty());
        assert_eq!(colors[1][0], Some(token_color(TokenKind::Keyword)));
        assert!(colors[2].is_empty());
        assert!(colors[3].is_empty());
    }
}
