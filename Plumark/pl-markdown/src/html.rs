//! HTML fragment parsing: maps common tags onto the render model.
//!
//! pulldown-cmark emits HTML only as raw text events; this module adds a lightweight
//! parsing layer on top, covering the formatting tags and `style` attributes commonly
//! used in notes, without aiming for full browser semantics.

use std::ops::Range;

use crate::model::{apply_heading_style, HtmlColor, InlineSpan, RenderBlock, SpanStyle};

use crate::model::{BlockContent, BlockKind};

/// A style action corresponding to an inline `InlineHtml` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineTag {
    /// An opening tag that pushes onto the style stack; the name is used to match
    /// the closing tag.
    Open {
        name: &'static str,
        style: SpanStyle,
    },
    /// A closing tag that pops from the style stack.
    Close(&'static str),
    /// A `<br>` line break.
    Break,
}

#[derive(Debug, Clone, Copy)]
struct TagInfo<'a> {
    name: &'a str,
    closing: bool,
    attrs: &'a str,
}

/// Splits out the tag name and attributes, ignoring case and angle brackets inside
/// attribute values.
fn split_tag(html: &str) -> Option<TagInfo<'_>> {
    let inner = html
        .trim()
        .strip_prefix('<')?
        .strip_suffix('>')?
        .trim_start();
    let (closing, rest) = match inner.strip_prefix('/') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, inner),
    };
    let end = rest
        .find(|character: char| character.is_whitespace() || character == '/')
        .unwrap_or(rest.len());
    let name = &rest[..end];
    if name.is_empty()
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
    {
        return None;
    }
    Some(TagInfo {
        name,
        closing,
        attrs: &rest[end..],
    })
}

/// Normalizes tag aliases so the closing tags of `<b>` and `<strong>` can match
/// each other.
fn canonical(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "strong" | "b" => Some("strong"),
        "em" | "i" => Some("em"),
        "del" | "s" | "strike" => Some("del"),
        "code" | "kbd" | "samp" | "tt" => Some("code"),
        "sub" => Some("sub"),
        "sup" => Some("sup"),
        "span" => Some("span"),
        "u" => Some("u"),
        _ => None,
    }
}

/// Parses an inline HTML event; unknown tags return `None` and are displayed verbatim
/// from the source.
pub fn inline_tag(html: &str) -> Option<InlineTag> {
    let tag = split_tag(html)?;
    if tag.name.eq_ignore_ascii_case("br") {
        return (!tag.closing).then_some(InlineTag::Break);
    }
    let name = canonical(tag.name)?;
    if tag.closing {
        return Some(InlineTag::Close(name));
    }
    let mut style = SpanStyle::PLAIN;
    match name {
        "strong" => style.bold = true,
        "em" => style.italic = true,
        "del" => style.strike = true,
        "code" => style.code = true,
        "sub" => style.sub = true,
        "sup" => style.sup = true,
        "u" => style.underline = true,
        _ => {}
    }
    apply_style_attribute(tag.attrs, &mut style);
    Some(InlineTag::Open { name, style })
}

/// Reads the color and glyph declarations in a `style="..."` attribute.
fn apply_style_attribute(attrs: &str, style: &mut SpanStyle) {
    let Some(value) = style_attribute(attrs) else {
        return;
    };
    for declaration in value.split(';') {
        let (property, value) = match declaration.split_once(':') {
            Some(pair) => pair,
            None => continue,
        };
        let property = property.trim().to_ascii_lowercase();
        let value = value.trim();
        match property.as_str() {
            "color" => style.color = parse_css_color(value),
            "background-color" => style.background = parse_css_color(value),
            "background" => {
                style.background = parse_css_color(value)
                    .or_else(|| value.split_whitespace().find_map(parse_css_color));
            }
            "font-weight" => {
                let weight = value.to_ascii_lowercase();
                if weight == "bold"
                    || weight == "bolder"
                    || weight
                        .parse::<u16>()
                        .is_ok_and(|number| (600..=900).contains(&number))
                {
                    style.bold = true;
                }
            }
            "font-style" => {
                if value.eq_ignore_ascii_case("italic") || value.eq_ignore_ascii_case("oblique") {
                    style.italic = true;
                }
            }
            "text-decoration" | "text-decoration-line" => {
                let decoration = value.to_ascii_lowercase();
                if decoration.contains("line-through") {
                    style.strike = true;
                }
                if decoration.contains("underline") {
                    style.underline = true;
                }
            }
            _ => {}
        }
    }
}

/// Finds `style` in an attribute string, supporting single-quoted, double-quoted,
/// and unquoted values.
fn style_attribute(attrs: &str) -> Option<&str> {
    let folded = attrs.to_ascii_lowercase();
    let mut search = 0usize;
    while let Some(found) = folded[search..].find("style") {
        let index = search + found;
        let boundary = index == 0
            || !folded.as_bytes()[index - 1].is_ascii_alphanumeric()
                && folded.as_bytes()[index - 1] != b'-';
        if boundary {
            let rest = attrs[index + 5..].trim_start();
            if let Some(rest) = rest.strip_prefix('=') {
                let rest = rest.trim_start();
                if let Some(rest) = rest.strip_prefix('"') {
                    return rest.split('"').next();
                }
                if let Some(rest) = rest.strip_prefix('\'') {
                    return rest.split('\'').next();
                }
                return rest.split_whitespace().next();
            }
        }
        search = index + 5;
    }
    None
}

/// Parses common CSS color notations: named colors, `#rgb(a)`, `#rrggbb(aa)`,
/// and `rgb()/rgba()`.
fn parse_css_color(value: &str) -> Option<HtmlColor> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        return match hex.len() {
            3 | 4 => {
                let r = hex_nibble(hex.as_bytes()[0])? * 17;
                let g = hex_nibble(hex.as_bytes()[1])? * 17;
                let b = hex_nibble(hex.as_bytes()[2])? * 17;
                let a = if hex.len() == 4 {
                    hex_nibble(hex.as_bytes()[3])? * 17
                } else {
                    255
                };
                Some(HtmlColor::new(r, g, b, a))
            }
            6 | 8 => {
                let r = hex_byte(&hex[0..2])?;
                let g = hex_byte(&hex[2..4])?;
                let b = hex_byte(&hex[4..6])?;
                let a = if hex.len() == 8 {
                    hex_byte(&hex[6..8])?
                } else {
                    255
                };
                Some(HtmlColor::new(r, g, b, a))
            }
            _ => None,
        };
    }
    let folded = value.to_ascii_lowercase();
    if folded == "transparent" {
        return Some(HtmlColor::new(0, 0, 0, 0));
    }
    let channels = if let Some(inner) = folded
        .strip_prefix("rgba(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        split_channels(inner, 4)
    } else if let Some(inner) = folded
        .strip_prefix("rgb(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        split_channels(inner, 3).map(|mut channels| {
            channels.push(255);
            channels
        })
    } else {
        None
    };
    if let Some(channels) = channels {
        let [r, g, b, a]: [u8; 4] = channels.try_into().ok()?;
        return Some(HtmlColor::new(r, g, b, a));
    }
    named_color(&folded)
}

fn split_channels(value: &str, expected: usize) -> Option<Vec<u8>> {
    let parts: Vec<&str> = value.split(',').map(str::trim).collect();
    if parts.len() != expected {
        return None;
    }
    parts
        .into_iter()
        .map(|part| {
            let number: f32 = part.parse().ok()?;
            Some(number.round().clamp(0.0, 255.0) as u8)
        })
        .collect()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_byte(value: &str) -> Option<u8> {
    let bytes = value.as_bytes();
    Some(hex_nibble(*bytes.first()?)? << 4 | hex_nibble(*bytes.get(1)?)?)
}

fn named_color(name: &str) -> Option<HtmlColor> {
    let (r, g, b) = match name {
        "black" => (0, 0, 0),
        "white" => (255, 255, 255),
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "lime" => (0, 255, 0),
        "blue" => (0, 0, 255),
        "yellow" => (255, 255, 0),
        "orange" => (255, 165, 0),
        "purple" => (128, 0, 128),
        "pink" => (255, 192, 203),
        "cyan" | "aqua" => (0, 255, 255),
        "magenta" | "fuchsia" => (255, 0, 255),
        "teal" => (0, 128, 128),
        "navy" => (0, 0, 128),
        "gray" | "grey" => (128, 128, 128),
        "lightgray" | "lightgrey" => (211, 211, 211),
        "darkgray" | "darkgrey" => (169, 169, 169),
        "lightblue" => (173, 216, 230),
        "darkblue" => (0, 0, 139),
        "lightgreen" => (144, 238, 144),
        "darkgreen" => (0, 100, 0),
        "brown" => (165, 42, 42),
        "gold" => (255, 215, 0),
        "silver" => (192, 192, 192),
        "crimson" => (220, 20, 60),
        "violet" => (238, 130, 238),
        "indigo" => (75, 0, 130),
        "coral" => (255, 127, 80),
        "salmon" => (250, 128, 114),
        "khaki" => (240, 230, 140),
        "beige" => (245, 245, 220),
        "ivory" => (255, 255, 240),
        "tomato" => (255, 99, 71),
        "orchid" => (218, 112, 214),
        "turquoise" => (64, 224, 208),
        "currentcolor" => return None,
        _ => return None,
    };
    Some(HtmlColor::rgb(r, g, b))
}

#[derive(Debug, Clone, Copy)]
enum PendingKind {
    Paragraph {
        start: usize,
    },
    Summary {
        start: usize,
    },
    Heading {
        start: usize,
        level: u8,
    },
    List {
        start: usize,
        ordered: bool,
        depth: usize,
        index: usize,
    },
    Cell {
        start: usize,
    },
}

#[derive(Debug, Clone, Copy)]
struct Pending {
    kind: PendingKind,
}

#[derive(Debug, Clone, Copy)]
struct Element {
    name: &'static str,
    style: SpanStyle,
}

#[derive(Debug, Default)]
struct ListContext {
    ordered: bool,
    index: usize,
}

#[derive(Debug)]
struct TableContext {
    header: Vec<Vec<Vec<InlineSpan>>>,
    header_sources: Vec<Vec<Range<usize>>>,
    rows: Vec<Vec<Vec<InlineSpan>>>,
    row_sources: Vec<Vec<Range<usize>>>,
    current_row: Vec<Vec<InlineSpan>>,
    current_row_sources: Vec<Range<usize>>,
    in_header: bool,
}

impl TableContext {
    fn new() -> Self {
        Self {
            header: Vec::new(),
            header_sources: Vec::new(),
            rows: Vec::new(),
            row_sources: Vec::new(),
            current_row: Vec::new(),
            current_row_sources: Vec::new(),
            in_header: false,
        }
    }

    fn finish_row(&mut self) {
        if self.current_row.is_empty() {
            return;
        }
        let row = std::mem::take(&mut self.current_row);
        let sources = std::mem::take(&mut self.current_row_sources);
        if self.in_header {
            self.header.push(row);
            self.header_sources.push(sources);
        } else {
            self.rows.push(row);
            self.row_sources.push(sources);
        }
    }
}

/// Converts a piece of raw HTML into render blocks; `range` is the byte range of
/// this text within the whole source.
pub fn parse_blocks(
    html: &str,
    range: Range<usize>,
    quote_depth: usize,
    quote_groups: &[usize],
    open_details: &mut Vec<usize>,
) -> Vec<RenderBlock> {
    let mut parser = BlockParser {
        base: range.start,
        end: range.end,
        quote_depth,
        quote_groups: quote_groups.to_vec(),
        blocks: Vec::new(),
        stack: Vec::new(),
        pending: None,
        paragraph: Vec::new(),
        lists: Vec::new(),
        table: None,
        details_depth: 0,
        details_stack: std::mem::take(open_details),
        bare_index: 1,
    };
    parser.run(html);
    parser.finish();
    *open_details = std::mem::take(&mut parser.details_stack);
    parser.blocks
}

#[derive(Debug)]
struct BlockParser {
    base: usize,
    end: usize,
    quote_depth: usize,
    quote_groups: Vec<usize>,
    blocks: Vec<RenderBlock>,
    stack: Vec<Element>,
    pending: Option<Pending>,
    paragraph: Vec<InlineSpan>,
    lists: Vec<ListContext>,
    table: Option<TableContext>,
    details_depth: usize,
    details_stack: Vec<usize>,
    bare_index: usize,
}

impl BlockParser {
    fn source_range(&self, start: usize, end: usize) -> Range<usize> {
        let start = start.min(self.end);
        start..end.clamp(start, self.end)
    }

    fn style(&self) -> SpanStyle {
        let mut style = SpanStyle::PLAIN;
        for element in &self.stack {
            merge_style(&mut style, element.style);
        }
        style
    }

    fn push_block(
        &mut self,
        kind: BlockKind,
        mut content: BlockContent,
        source: Range<usize>,
        summary: bool,
    ) {
        if let (BlockKind::Heading(level), BlockContent::Inlines(spans)) = (kind, &mut content) {
            apply_heading_style(spans, level);
        }
        self.blocks.push(RenderBlock {
            kind,
            content,
            source,
            quote_depth: self.quote_depth,
            quote_groups: self.quote_groups.clone(),
            details_start: self.details_stack.last().copied(),
            details_summary: summary,
            footnote_definition: None,
        });
    }

    fn flush(&mut self, end: usize) {
        let Some(pending) = self.pending.take() else {
            self.paragraph.clear();
            return;
        };
        let spans = std::mem::take(&mut self.paragraph);
        if spans.is_empty() {
            return;
        }
        let summary = matches!(pending.kind, PendingKind::Summary { .. });
        match pending.kind {
            PendingKind::Paragraph { start } => self.push_block(
                BlockKind::Paragraph,
                BlockContent::Inlines(spans),
                self.source_range(start, end),
                summary,
            ),
            PendingKind::Summary { start } => {
                let spans = spans
                    .into_iter()
                    .map(|mut span| {
                        span.style.bold = true;
                        span
                    })
                    .collect();
                self.push_block(
                    BlockKind::Paragraph,
                    BlockContent::Inlines(spans),
                    self.source_range(start, end),
                    summary,
                );
            }
            PendingKind::Heading { start, level } => self.push_block(
                BlockKind::Heading(level),
                BlockContent::Inlines(spans),
                self.source_range(start, end),
                summary,
            ),
            PendingKind::List {
                start,
                ordered,
                depth,
                index,
            } => self.push_block(
                BlockKind::ListItem {
                    ordered,
                    depth,
                    index,
                    checked: None,
                },
                BlockContent::Inlines(spans),
                self.source_range(start, end),
                summary,
            ),
            PendingKind::Cell { start } => {
                let source = self.source_range(start, end);
                if let Some(table) = self.table.as_mut() {
                    table.current_row.push(spans);
                    table.current_row_sources.push(source);
                }
            }
        }
    }

    fn run(&mut self, html: &str) {
        let mut index = 0usize;
        while index < html.len() {
            if html[index..].starts_with("<!--") {
                if let Some(close) = html[index + 4..].find("-->") {
                    index += 4 + close + 3;
                    continue;
                }
            }
            if html.as_bytes()[index] == b'<' {
                if let Some(relative) = html[index..].find('>') {
                    let close = index + relative;
                    let text = &html[index..=close];
                    let start = self.base + index;
                    let end = self.base + close + 1;
                    self.handle_tag(text, start, end);
                    index = close + 1;
                    continue;
                }
            }
            let next = html[index..]
                .find('<')
                .map_or(html.len(), |relative| index + relative);
            if next > index {
                let text = &html[index..next];
                self.push_text(text, self.base + index);
            }
            index = next;
        }
    }

    fn handle_tag(&mut self, text: &str, start: usize, end: usize) {
        let Some(tag) = split_tag(text) else {
            return;
        };
        if let Some(level) = heading_level(tag.name) {
            if tag.closing {
                self.flush(end);
            } else {
                self.flush(start);
                self.pending = Some(Pending {
                    kind: PendingKind::Heading { start, level },
                });
            }
            return;
        }
        let name = tag.name.to_ascii_lowercase();
        match name.as_str() {
            "div" | "section" | "article" | "main" | "header" | "footer" | "blockquote" => {
                self.flush(if tag.closing { end } else { start });
            }
            "p" => {
                self.flush(if tag.closing { end } else { start });
                if !tag.closing {
                    self.pending = Some(Pending {
                        kind: PendingKind::Paragraph { start },
                    });
                }
            }
            "ul" | "ol" => {
                self.flush(if tag.closing { end } else { start });
                if tag.closing {
                    self.lists.pop();
                } else {
                    self.lists.push(ListContext {
                        ordered: name == "ol",
                        index: 1,
                    });
                }
            }
            "li" => {
                self.flush(if tag.closing { end } else { start });
                if !tag.closing {
                    let context = self.lists.last_mut();
                    let (ordered, depth, index) = match context {
                        Some(list) => {
                            let index = list.index;
                            list.index += 1;
                            (list.ordered, self.lists.len() - 1, index)
                        }
                        None => (false, 0, self.bare_index),
                    };
                    self.pending = Some(Pending {
                        kind: PendingKind::List {
                            start,
                            ordered,
                            depth,
                            index,
                        },
                    });
                }
            }
            "table" => {
                self.flush(if tag.closing { end } else { start });
                if tag.closing {
                    if let Some(mut table) = self.table.take() {
                        table.finish_row();
                        self.push_block(
                            BlockKind::Table,
                            BlockContent::Table {
                                header: table.header,
                                header_sources: table.header_sources,
                                rows: table.rows,
                                row_sources: table.row_sources,
                            },
                            self.source_range(start, end),
                            false,
                        );
                    }
                } else {
                    self.table = Some(TableContext::new());
                }
            }
            "thead" | "tfoot" => {
                if let Some(table) = self.table.as_mut() {
                    table.in_header = name == "thead";
                }
            }
            "tbody" => {
                if let Some(table) = self.table.as_mut() {
                    table.in_header = false;
                }
            }
            "tr" => {
                self.flush(start);
                if tag.closing {
                    if let Some(table) = self.table.as_mut() {
                        table.finish_row();
                    }
                }
            }
            "th" | "td" => {
                self.flush(if tag.closing { end } else { start });
                if !tag.closing {
                    self.pending = Some(Pending {
                        kind: PendingKind::Cell { start },
                    });
                }
            }
            "details" => {
                self.flush(if tag.closing { end } else { start });
                if tag.closing {
                    self.details_depth = self.details_depth.saturating_sub(1);
                    self.details_stack.pop();
                } else {
                    self.details_depth += 1;
                    self.details_stack.push(start);
                }
            }
            "summary" => {
                self.flush(if tag.closing { end } else { start });
                if !tag.closing {
                    self.pending = Some(Pending {
                        kind: PendingKind::Summary { start },
                    });
                }
            }
            "hr" => {
                self.flush(start);
                if !tag.closing {
                    self.push_block(
                        BlockKind::Rule,
                        BlockContent::Empty,
                        self.source_range(start, end),
                        false,
                    );
                }
            }
            "br" => {
                if !tag.closing {
                    self.append_text("\n", start);
                }
            }
            "pre" => {
                self.flush(if tag.closing { end } else { start });
            }
            _ => self.handle_inline_tag(tag),
        }
    }

    fn handle_inline_tag(&mut self, tag: TagInfo<'_>) {
        let Some(name) = canonical(tag.name) else {
            return;
        };
        if tag.closing {
            if let Some(position) = self.stack.iter().rposition(|element| element.name == name) {
                self.stack.truncate(position);
            }
            return;
        }
        let mut style = SpanStyle::PLAIN;
        match name {
            "strong" => style.bold = true,
            "em" => style.italic = true,
            "del" => style.strike = true,
            "code" => style.code = true,
            "sub" => style.sub = true,
            "sup" => style.sup = true,
            "u" => style.underline = true,
            _ => {}
        }
        apply_style_attribute(tag.attrs, &mut style);
        self.stack.push(Element { name, style });
    }

    fn push_text(&mut self, text: &str, offset: usize) {
        let in_cell = self
            .pending
            .is_some_and(|pending| matches!(pending.kind, PendingKind::Cell { .. }));
        if !text.contains('\n') {
            let trimmed = if in_cell { text } else { text.trim() };
            if !trimmed.is_empty() {
                let leading = if in_cell {
                    0
                } else {
                    text.len() - text.trim_start().len()
                };
                self.append_text(trimmed, offset + leading);
            }
            return;
        }
        let mut line_offset = offset;
        for line in text.split_inclusive('\n') {
            let content = line.trim_end_matches(['\n', '\r']);
            let trimmed = content.trim();
            let leading = content.len() - content.trim_start().len();
            if trimmed.is_empty() {
                if !in_cell {
                    self.flush(line_offset + line.len());
                    self.bare_index = 1;
                }
            } else if let Some(bullet) = bullet_text(trimmed) {
                if !in_cell {
                    self.flush(line_offset + line.len());
                    let start = line_offset + leading;
                    self.pending = Some(Pending {
                        kind: PendingKind::List {
                            start,
                            ordered: false,
                            depth: 0,
                            index: self.bare_index,
                        },
                    });
                    self.bare_index += 1;
                    self.append_text(bullet, start + trimmed.len() - bullet.len());
                    self.flush(line_offset + line.len());
                } else {
                    self.append_text(trimmed, line_offset + leading);
                }
            } else {
                self.bare_index = 1;
                self.append_text(trimmed, line_offset + leading);
            }
            line_offset += line.len();
        }
    }

    fn append_text(&mut self, text: &str, offset: usize) {
        if text.is_empty() {
            return;
        }
        if self.pending.is_none() {
            self.pending = Some(Pending {
                kind: PendingKind::Paragraph { start: offset },
            });
        }
        self.paragraph.push(InlineSpan {
            text: text.to_owned(),
            style: self.style(),
            source: offset..offset + text.len(),
            emoji: false,
            footnote_label: None,
        });
    }

    fn finish(&mut self) {
        self.flush(self.end);
    }
}

fn heading_level(name: &str) -> Option<u8> {
    match name.to_ascii_lowercase().as_str() {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        _ => None,
    }
}

fn bullet_text(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && matches!(bytes[0], b'-' | b'*' | b'+') && bytes[1] == b' ' {
        Some(&text[2..])
    } else {
        None
    }
}

fn merge_style(base: &mut SpanStyle, next: SpanStyle) {
    base.bold |= next.bold;
    base.italic |= next.italic;
    base.strike |= next.strike;
    base.underline |= next.underline;
    base.code |= next.code;
    base.sub |= next.sub;
    base.sup |= next.sup;
    if next.color.is_some() {
        base.color = next.color;
    }
    if next.background.is_some() {
        base.background = next.background;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_tags_map_to_styles() {
        assert_eq!(
            inline_tag("<strong>"),
            Some(InlineTag::Open {
                name: "strong",
                style: SpanStyle {
                    bold: true,
                    ..SpanStyle::PLAIN
                }
            })
        );
        assert_eq!(inline_tag("</b>"), Some(InlineTag::Close("strong")));
        assert_eq!(inline_tag("<br>"), Some(InlineTag::Break));
        assert_eq!(inline_tag("<div>"), None);
        assert_eq!(
            inline_tag("<u>"),
            Some(InlineTag::Open {
                name: "u",
                style: SpanStyle {
                    underline: true,
                    ..SpanStyle::PLAIN
                }
            })
        );
    }

    #[test]
    fn css_colors_support_names_and_hex() {
        assert_eq!(parse_css_color(" red "), Some(HtmlColor::rgb(255, 0, 0)));
        assert_eq!(
            parse_css_color("#0f08"),
            Some(HtmlColor::new(0, 255, 0, 136))
        );
        assert_eq!(
            parse_css_color("rgb(1, 2, 3)"),
            Some(HtmlColor::rgb(1, 2, 3))
        );
    }

    #[test]
    fn nested_tags_merge_styles() {
        let source = "<p><strong style=\"color: red;\">Important<em>italic</em></strong></p>";
        let doc = parse_blocks(source, 0..source.len(), 0, &[], &mut Vec::new());
        assert_eq!(doc.len(), 1);
        let BlockContent::Inlines(spans) = &doc[0].content else {
            panic!("paragraph expected");
        };
        let text: String = spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, "Importantitalic");
        assert!(spans.iter().all(|span| span.style.bold));
        assert!(spans.iter().any(|span| span.style.italic));
        assert!(spans
            .iter()
            .all(|span| span.style.color == Some(HtmlColor::rgb(255, 0, 0))));
    }
}
