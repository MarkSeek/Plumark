//! CommonMark parsing based on pulldown-cmark, producing a render model with source offsets.

use std::collections::HashMap;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::html::{inline_tag, parse_blocks, InlineTag};
use crate::model::{
    apply_heading_style, BlockContent, BlockKind, Footnote, FootnoteDefinitionMarker, FootnoteRole,
    InlineSpan, RenderBlock, RenderDoc, SpanStyle,
};
use crate::offset::clamp_boundary;
use pl_core::source_lines::SourceLine;
use pl_core::LinkInfo;
use pl_emoji::expand_shortcodes;

#[derive(Debug)]
struct ListState {
    ordered: bool,
    index: usize,
    depth: usize,
}

#[derive(Debug, Default)]
struct TableState {
    header: Vec<Vec<Vec<InlineSpan>>>,
    header_sources: Vec<Vec<std::ops::Range<usize>>>,
    rows: Vec<Vec<Vec<InlineSpan>>>,
    row_sources: Vec<Vec<std::ops::Range<usize>>>,
    current_row: Vec<Vec<InlineSpan>>,
    current_row_sources: Vec<std::ops::Range<usize>>,
    current_cell: Vec<InlineSpan>,
    current_cell_source: std::ops::Range<usize>,
    in_header: bool,
}

/// Shared parser options: kept consistent between preview rendering and link hit testing.
fn parser_options() -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    options.insert(Options::ENABLE_MATH);
    options
}

/// When a list marker at the start of a line is not yet followed by a space, CommonMark
/// treats a bare `-`/`1.` as an empty list item. Such markers are temporarily replaced
/// with equal-length control characters and restored after parsing by source offset: byte
/// ranges stay unchanged, and the WYSIWYG view shows only plain text until the user types
/// the space.
fn defer_bare_list_markers(source: &str) -> String {
    let mut bytes = source.as_bytes().to_vec();
    let mut line_start = 0usize;
    while line_start < bytes.len() {
        let line_end = bytes[line_start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(bytes.len(), |offset| line_start + offset);
        let mut cursor = line_start;
        let mut indent = 0;
        while cursor < line_end && bytes[cursor] == b' ' && indent < 3 {
            cursor += 1;
            indent += 1;
        }
        while cursor < line_end && bytes[cursor] == b'>' {
            cursor += 1;
            if cursor < line_end && bytes[cursor] == b' ' {
                cursor += 1;
            }
            indent = 0;
            while cursor < line_end && bytes[cursor] == b' ' && indent < 3 {
                cursor += 1;
                indent += 1;
            }
        }
        let at_line_end = |position: usize| position >= line_end || bytes[position] == b'\r';
        if cursor < line_end
            && matches!(bytes[cursor], b'-' | b'*' | b'+')
            && at_line_end(cursor + 1)
        {
            bytes[cursor] = marker_placeholder(bytes[cursor]);
        } else {
            let mut digits = cursor;
            while digits < line_end && bytes[digits].is_ascii_digit() {
                digits += 1;
            }
            if digits > cursor
                && digits < line_end
                && matches!(bytes[digits], b'.' | b')')
                && at_line_end(digits + 1)
            {
                bytes[digits] = marker_placeholder(bytes[digits]);
            }
        }
        line_start = if line_end == bytes.len() {
            bytes.len()
        } else {
            line_end + 1
        };
    }
    String::from_utf8(bytes).expect("placeholder bytes keep source valid UTF-8")
}

fn marker_placeholder(marker: u8) -> u8 {
    match marker {
        b'-' => 0x01,
        b'*' => 0x02,
        b'+' => 0x03,
        b'.' => 0x04,
        b')' => 0x05,
        _ => marker,
    }
}

fn is_marker_placeholder(byte: u8) -> bool {
    matches!(byte, 0x01..=0x05)
}

/// Restores placeholders in parser event text to their original characters using the
/// same offsets in the source.
fn restore_bare_list_markers(text: &str, source: &str, offset: usize) -> String {
    if !text.bytes().any(is_marker_placeholder) {
        return text.to_owned();
    }
    let mut restored = Vec::with_capacity(text.len());
    for (index, byte) in text.bytes().enumerate() {
        let byte = if is_marker_placeholder(byte) {
            source
                .as_bytes()
                .get(offset + index)
                .copied()
                .unwrap_or(byte)
        } else {
            byte
        };
        restored.push(byte);
    }
    String::from_utf8(restored).expect("restoring ASCII markers keeps text valid UTF-8")
}

/// Parses Markdown source into a render model.
pub fn parse(source: &str) -> RenderDoc {
    let parse_source = defer_bare_list_markers(source);
    let footnotes = collect_footnotes(&parse_source, source);
    let mut builder = Builder {
        footnotes: footnotes.clone(),
        ..Builder::default()
    };
    builder.doc.footnotes = footnotes;
    for (event, range) in Parser::new_ext(&parse_source, parser_options()).into_offset_iter() {
        builder.handle(event, range, source);
    }
    builder.finish(source)
}

/// Source range of the `[^label]:` marker at the start of a footnote definition.
fn footnote_marker_range(
    range: std::ops::Range<usize>,
    label: &str,
    source: &str,
) -> std::ops::Range<usize> {
    let start = range.start.min(source.len());
    let rest = source.get(start..).unwrap_or("");
    let marker = format!("[^{label}]:");
    let end = if rest
        .get(..marker.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&marker))
    {
        start + marker.len()
    } else {
        // pulldown-cmark normalizes labels (for example lowercasing), so fall back to
        // the `]:` delimiter on the opening line when the original casing differs.
        let line_end = rest.find('\n').unwrap_or(rest.len());
        rest[..line_end]
            .find("]:")
            .map_or(range.end.min(source.len()), |offset| start + offset + 2)
    };
    boundary_range(source, start..end)
}

/// Collects footnote definitions and references, numbering them in first-reference
/// order as specified by GFM; unreferenced definitions follow in source order.
fn collect_footnotes(parse_source: &str, source: &str) -> Vec<Footnote> {
    let mut reference_order: Vec<String> = Vec::new();
    let mut references: HashMap<String, Vec<std::ops::Range<usize>>> = HashMap::new();
    let mut definitions: Vec<(String, std::ops::Range<usize>)> = Vec::new();
    for (event, range) in Parser::new_ext(parse_source, parser_options()).into_offset_iter() {
        match event {
            Event::FootnoteReference(label) => {
                let label = label.into_string();
                let range = boundary_range(source, range);
                if !references.contains_key(&label) {
                    reference_order.push(label.clone());
                }
                references.entry(label).or_default().push(range);
            }
            Event::Start(Tag::FootnoteDefinition(label)) => {
                let label = label.into_string();
                let marker = footnote_marker_range(range, &label, source);
                definitions.push((label, marker));
            }
            _ => {}
        }
    }
    let mut footnotes: Vec<Footnote> = reference_order
        .into_iter()
        .map(|label| Footnote {
            number: 0,
            references: references.remove(&label).unwrap_or_default(),
            definition: None,
            label,
        })
        .collect();
    for (label, marker) in definitions {
        if let Some(footnote) = footnotes
            .iter_mut()
            .find(|footnote| footnote.label == label)
        {
            footnote.definition = Some(marker);
        } else {
            footnotes.push(Footnote {
                label,
                number: 0,
                definition: Some(marker),
                references: Vec::new(),
            });
        }
    }
    for (index, footnote) in footnotes.iter_mut().enumerate() {
        footnote.number = index + 1;
    }
    footnotes
}

#[derive(Debug, Default)]
struct Builder {
    doc: RenderDoc,
    footnotes: Vec<Footnote>,
    current: Option<RenderBlock>,
    styles: Vec<SpanStyle>,
    inline_depth: usize,
    lists: Vec<ListState>,
    quote_depth: usize,
    quote_groups: Vec<usize>,
    next_quote_group: usize,
    footnote_depth: usize,
    footnote_body_started: bool,
    footnote_content_end: usize,
    table: Option<TableState>,
    /// Code block text not yet split at a newline; accumulated across Text events
    /// before being split into lines.
    code_text: String,
    /// The range of the HTML block currently being processed. Html event text normalizes
    /// CRLF to LF, so offsets must be taken directly from source slices rather than by
    /// concatenating event text.
    html_block: Option<std::ops::Range<usize>>,
    /// Stack of inline HTML tags, ensuring `</span>` pops only the matching `<span>` style.
    html_tags: Vec<&'static str>,
    /// Stack of `<details>` continuations across HTML blocks: CommonMark breaks an HTML
    /// block at blank lines within it.
    html_details_stack: Vec<usize>,
    skipping_image: bool,
    image_alt: String,
    image_dest: String,
    image_range: std::ops::Range<usize>,
}

impl Builder {
    fn style(&self) -> SpanStyle {
        self.styles.last().copied().unwrap_or(SpanStyle::PLAIN)
    }

    fn push_inline(
        &mut self,
        text: &str,
        range: std::ops::Range<usize>,
        style: SpanStyle,
        source: &str,
    ) {
        if self.skipping_image {
            self.image_alt.push_str(text);
            return;
        }
        if text.is_empty() {
            return;
        }
        let range = boundary_range(source, range);
        if !style.code && !style.link {
            for (text, piece_source, piece_style) in split_bare_urls(text, &range, style) {
                let piece_range = boundary_range(source, piece_source);
                for (text, source, emoji) in expand_shortcodes(&text, piece_range) {
                    self.append_span(InlineSpan {
                        text,
                        style: piece_style,
                        source,
                        emoji,
                        footnote_label: None,
                    });
                }
            }
            return;
        }
        self.append_span(InlineSpan {
            text: text.to_owned(),
            style,
            source: range,
            emoji: false,
            footnote_label: None,
        });
    }

    /// For `~subscript~` / `^superscript^` in plain text: split off bare URLs first so
    /// the delimiters do not interfere with link recognition.
    fn push_text_with_ext(
        &mut self,
        text: &str,
        range: std::ops::Range<usize>,
        style: SpanStyle,
        source: &str,
    ) {
        if self.skipping_image || (!text.contains('~') && !text.contains('^')) {
            self.push_inline(text, range, style, source);
            return;
        }
        let offsets = event_offsets(text, source, &range);
        for (part, part_source, part_style) in split_bare_urls(text, &range, style) {
            let part_range = boundary_range(source, part_source);
            if part_style.link {
                self.push_inline(&part, part_range, part_style, source);
                continue;
            }
            let shift = part_range.start.saturating_sub(range.start);
            let part_offsets = offsets.get(shift..).unwrap_or(&[]);
            for (piece, start, end, piece_style) in
                split_sub_sup(&part, part_offsets, source, part_style)
            {
                self.push_inline(
                    &piece,
                    part_range.start + start..part_range.start + end,
                    piece_style,
                    source,
                );
            }
        }
    }

    /// Keeps a math formula's raw TeX intact, with a source range covering the delimiters,
    /// so URL/emoji splitting cannot break the formula.
    fn push_math(&mut self, tex: &str, range: std::ops::Range<usize>) {
        if tex.is_empty() {
            return;
        }
        let mut style = SpanStyle::PLAIN;
        style.math = true;
        self.append_span(InlineSpan {
            text: tex.to_owned(),
            style,
            source: range,
            emoji: false,
            footnote_label: None,
        });
    }

    /// Inserts a synthesized superscript `[n]` for a `[^label]` reference, spanning the
    /// full source marker so caret and selection mapping stay aligned.
    fn push_footnote_reference(
        &mut self,
        label: &str,
        range: std::ops::Range<usize>,
        source: &str,
    ) {
        let number = self
            .footnotes
            .iter()
            .find(|footnote| footnote.label == label)
            .map(|footnote| footnote.number)
            .unwrap_or(1);
        let text = format!("[{number}]");
        if self.skipping_image {
            self.image_alt.push_str(&text);
            return;
        }
        let mut style = self.style();
        style.sup = true;
        style.link = true;
        style.footnote = Some(FootnoteRole::Reference);
        self.append_span(InlineSpan {
            text,
            style,
            source: boundary_range(source, range),
            emoji: false,
            footnote_label: Some(label.to_owned()),
        });
    }

    /// Code block text is accumulated across multiple Text events and split into complete
    /// lines only at newlines. With CRLF source, pulldown-cmark places the newline at the
    /// start of the next event, so splitting event by event would produce extra blank lines.
    fn append_code_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.code_text.push_str(text);
        let Some(block) = self.current.as_mut() else {
            self.code_text.clear();
            return;
        };
        let BlockContent::Code { lines, .. } = &mut block.content else {
            self.code_text.clear();
            return;
        };
        while let Some(position) = self.code_text.find('\n') {
            let line = self.code_text[..position].to_owned();
            self.code_text.drain(..=position);
            lines.push(line);
        }
    }

    fn append_span(&mut self, span: InlineSpan) {
        if let Some(table) = self.table.as_mut() {
            table.current_cell.push(span);
            return;
        }
        if matches!(
            self.current.as_ref().map(|block| &block.kind),
            Some(BlockKind::Code)
        ) {
            self.append_code_text(&span.text);
            return;
        }
        if let Some(block) = self.current.as_mut() {
            if let BlockContent::Inlines(spans) = &mut block.content {
                spans.push(span);
            }
        }
    }

    fn flush_block(&mut self) {
        if let Some(block) = self.current.as_mut() {
            if let BlockContent::Code { lines, .. } = &mut block.content {
                if !self.code_text.is_empty() {
                    lines.push(std::mem::take(&mut self.code_text));
                }
            }
            if let (BlockKind::Heading(level), BlockContent::Inlines(spans)) =
                (block.kind, &mut block.content)
            {
                apply_heading_style(spans, level);
            }
        }
        if let Some(block) = self.current.take() {
            self.doc.blocks.push(block);
        }
    }

    fn start_block(&mut self, kind: BlockKind, range: std::ops::Range<usize>) {
        self.flush_block();
        self.current = Some(RenderBlock {
            kind,
            content: BlockContent::Inlines(Vec::new()),
            source: range,
            quote_depth: self.quote_depth,
            quote_groups: self.quote_groups.clone(),
            details_start: self.html_details_stack.last().copied(),
            details_summary: false,
            footnote_definition: None,
        });
    }

    fn in_footnote_definition(&self) -> bool {
        self.footnote_depth > 0
            && self
                .current
                .as_ref()
                .is_some_and(|block| block.footnote_definition.is_some())
    }

    fn current_is_container(&self) -> bool {
        matches!(self.current.as_ref(), Some(block) if matches!(
            block.kind,
            BlockKind::Quote | BlockKind::ListItem { .. }
        ))
    }

    /// Paragraphs inside quotes and list items continue writing into the current block,
    /// avoiding separation of body text from its bullet.
    fn start_container_paragraph(
        &mut self,
        kind: BlockKind,
        range: std::ops::Range<usize>,
        source: &str,
    ) {
        if !self.current_is_container() {
            // After a nested quote ends, return to the outer quote; subsequent paragraphs
            // still belong to the quote block.
            if self.quote_depth > 0 {
                self.start_block(BlockKind::Quote, range);
            } else {
                self.start_block(kind, range);
            }
            return;
        }
        let has_text = match self.current.as_ref().map(|block| &block.content) {
            Some(BlockContent::Inlines(spans)) => !spans.is_empty(),
            _ => false,
        };
        if has_text {
            self.push_inline("\n", range, SpanStyle::PLAIN, source);
        }
    }

    fn start_style(&mut self, style: SpanStyle) {
        let mut next = self.style();
        next.bold |= style.bold;
        next.italic |= style.italic;
        next.strike |= style.strike;
        next.underline |= style.underline;
        next.code |= style.code;
        next.link |= style.link;
        next.sub |= style.sub;
        next.sup |= style.sup;
        if style.color.is_some() {
            next.color = style.color;
        }
        if style.background.is_some() {
            next.background = style.background;
        }
        self.styles.push(next);
        self.inline_depth += 1;
    }

    /// Handles inline HTML tags not recognized by CommonMark, such as `<strong>` and
    /// `<span style=...>`.
    fn handle_inline_html(&mut self, text: &str, range: std::ops::Range<usize>, source: &str) {
        let Some(tag) = inline_tag(text) else {
            return;
        };
        match tag {
            InlineTag::Open { name, style } => {
                self.start_style(style);
                self.html_tags.push(name);
            }
            InlineTag::Close(name) => {
                if self.html_tags.last() == Some(&name) {
                    self.html_tags.pop();
                    self.end_style();
                }
            }
            InlineTag::Break => self.push_inline("\n", range, self.style(), source),
        }
    }

    /// Ends the current HTML block, parsing tags directly from the raw source so offsets
    /// are not disrupted by CRLF normalization.
    fn finish_html_block(&mut self, source: &str) {
        let Some(range) = self.html_block.take() else {
            return;
        };
        let Some(html) = source.get(range.clone()) else {
            return;
        };
        if html.trim().is_empty() {
            return;
        }
        let quote_depth = self.quote_depth;
        let quote_groups = self.quote_groups.clone();
        self.doc.blocks.extend(parse_blocks(
            html,
            range,
            quote_depth,
            &quote_groups,
            &mut self.html_details_stack,
        ));
    }

    fn end_style(&mut self) {
        if self.inline_depth > 0 {
            self.styles.pop();
            self.inline_depth -= 1;
        }
    }

    fn handle(&mut self, event: Event<'_>, range: std::ops::Range<usize>, source: &str) {
        match event {
            Event::Start(tag) => self.start_tag(tag, range, source),
            Event::End(tag) => self.end_tag(tag, range, source),
            Event::Text(text) => {
                let owned = text.into_string();
                let owned = restore_bare_list_markers(&owned, source, range.start);
                let range = expand_range(range, &owned, source);
                self.push_text_with_ext(&owned, range, self.style(), source);
            }
            Event::Code(text) => {
                let owned = text.into_string();
                let owned = restore_bare_list_markers(&owned, source, range.start);
                let range = expand_range(range, &owned, source);
                let mut style = self.style();
                style.code = true;
                self.push_inline(&owned, range, style, source);
            }
            Event::Html(text) => {
                if self.html_block.is_some() {
                    return;
                }
                let owned = text.into_string();
                self.push_inline(&owned, range, self.style(), source);
            }
            Event::InlineHtml(text) => {
                let owned = text.into_string();
                self.handle_inline_html(&owned, range, source);
            }
            Event::FootnoteReference(text) => {
                self.push_footnote_reference(&text.into_string(), range, source);
            }
            Event::SoftBreak | Event::HardBreak => {
                self.push_inline("\n", range, self.style(), source);
            }
            Event::Rule => {
                self.flush_block();
                self.doc.blocks.push(RenderBlock {
                    kind: BlockKind::Rule,
                    content: BlockContent::Empty,
                    source: range,
                    quote_depth: self.quote_depth,
                    quote_groups: self.quote_groups.clone(),
                    details_start: self.html_details_stack.last().copied(),
                    details_summary: false,
                    footnote_definition: None,
                });
            }
            Event::TaskListMarker(checked) => {
                if let Some(block) = self.current.as_mut() {
                    if let BlockKind::ListItem { checked: slot, .. } = &mut block.kind {
                        *slot = Some(checked);
                    }
                }
            }
            Event::InlineMath(text) => {
                self.push_math(&text, range);
            }
            Event::DisplayMath(text) => {
                self.flush_block();
                self.doc.blocks.push(RenderBlock {
                    kind: BlockKind::Math,
                    content: BlockContent::Math {
                        tex: text.into_string(),
                    },
                    source: range,
                    quote_depth: self.quote_depth,
                    quote_groups: self.quote_groups.clone(),
                    details_start: self.html_details_stack.last().copied(),
                    details_summary: false,
                    footnote_definition: None,
                });
            }
        }
    }

    fn start_tag(&mut self, tag: Tag<'_>, range: std::ops::Range<usize>, source: &str) {
        match tag {
            Tag::Paragraph => {
                if self.in_footnote_definition() {
                    // Paragraphs inside a `[^label]:` definition share the block that
                    // carries the definition marker, separated by a visual newline.
                    if self.footnote_body_started {
                        self.push_inline("\n", range, SpanStyle::PLAIN, source);
                    }
                    self.footnote_body_started = true;
                    return;
                }
                self.start_container_paragraph(BlockKind::Paragraph, range, source)
            }
            Tag::Heading { level, .. } => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                self.start_block(BlockKind::Heading(level), range);
            }
            Tag::BlockQuote(_) => {
                // Before a nested quote begins, first flush the outer block; once the real
                // content arrives, create blocks at the current depth. This avoids empty
                // quote blocks with no text from opening tags level by level in `> > >`.
                self.flush_block();
                self.quote_depth += 1;
                self.next_quote_group += 1;
                self.quote_groups.push(self.next_quote_group);
            }
            Tag::HtmlBlock => {
                self.flush_block();
                self.html_block = Some(range);
            }
            Tag::FootnoteDefinition(label) => {
                let label = label.into_string();
                let marker = footnote_marker_range(range.clone(), &label, source);
                let number = self
                    .footnotes
                    .iter()
                    .find(|footnote| footnote.label == label)
                    .map(|footnote| footnote.number)
                    .unwrap_or(1);
                self.footnote_depth += 1;
                self.footnote_body_started = false;
                self.footnote_content_end = marker.end;
                self.flush_block();
                self.start_block(BlockKind::Paragraph, range);
                if let Some(block) = self.current.as_mut() {
                    block.footnote_definition = Some(FootnoteDefinitionMarker {
                        label: label.clone(),
                        marker: marker.clone(),
                    });
                }
                let mut style = SpanStyle::PLAIN;
                style.link = true;
                style.footnote = Some(FootnoteRole::Label);
                self.append_span(InlineSpan {
                    text: format!("{number}. "),
                    style,
                    source: marker,
                    emoji: false,
                    footnote_label: Some(label),
                });
            }
            Tag::List(start) => {
                self.flush_block();
                let depth = self.lists.len();
                self.lists.push(ListState {
                    ordered: start.is_some(),
                    index: start.unwrap_or(1) as usize,
                    depth,
                });
            }
            Tag::Item => {
                let (ordered, index, depth) = self
                    .lists
                    .last_mut()
                    .map(|list| {
                        let index = list.index;
                        list.index += 1;
                        (list.ordered, index, list.depth)
                    })
                    .unwrap_or((false, 1, 0));
                self.start_block(
                    BlockKind::ListItem {
                        ordered,
                        depth,
                        index,
                        checked: None,
                    },
                    range,
                );
            }
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(lang) => lang.into_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.flush_block();
                self.code_text.clear();
                self.current = Some(RenderBlock {
                    kind: BlockKind::Code,
                    content: BlockContent::Code {
                        lang,
                        lines: Vec::new(),
                    },
                    source: range,
                    quote_depth: self.quote_depth,
                    quote_groups: self.quote_groups.clone(),
                    details_start: self.html_details_stack.last().copied(),
                    details_summary: false,
                    footnote_definition: None,
                });
            }
            Tag::Table(_) => {
                self.flush_block();
                self.table = Some(TableState::default());
            }
            Tag::TableHead => {
                if let Some(table) = self.table.as_mut() {
                    table.in_header = true;
                    table.current_row.clear();
                    table.current_row_sources.clear();
                }
            }
            Tag::TableRow => {
                if let Some(table) = self.table.as_mut() {
                    table.in_header = false;
                    table.current_row.clear();
                    table.current_row_sources.clear();
                }
            }
            Tag::TableCell => {
                if let Some(table) = self.table.as_mut() {
                    table.current_cell.clear();
                    table.current_cell_source = range;
                }
            }
            Tag::Emphasis => self.start_style(SpanStyle {
                italic: true,
                ..SpanStyle::PLAIN
            }),
            Tag::Strong => self.start_style(SpanStyle {
                bold: true,
                ..SpanStyle::PLAIN
            }),
            Tag::Strikethrough => self.start_style(SpanStyle {
                strike: true,
                ..SpanStyle::PLAIN
            }),
            Tag::Link { .. } => self.start_style(SpanStyle {
                link: true,
                ..SpanStyle::PLAIN
            }),
            Tag::Image { dest_url, .. } => {
                self.flush_block();
                self.image_alt.clear();
                self.image_dest = dest_url.into_string();
                self.image_range = range;
                self.skipping_image = true;
            }
            _ => {}
        }
    }

    fn end_tag(&mut self, tag: TagEnd, range: std::ops::Range<usize>, source: &str) {
        match tag {
            TagEnd::Paragraph => {
                if self.in_footnote_definition() {
                    self.footnote_content_end = range.end.min(source.len());
                }
                if !self.in_footnote_definition() && !self.current_is_container() {
                    self.flush_block();
                }
            }
            TagEnd::Heading(_) => self.flush_block(),
            TagEnd::FootnoteDefinition => {
                self.footnote_depth = self.footnote_depth.saturating_sub(1);
                let content_end = self.footnote_content_end;
                if let Some(block) = self.current.as_mut() {
                    if block.footnote_definition.is_some() {
                        block.source.end = content_end.max(block.source.start);
                    }
                }
                self.flush_block();
            }
            TagEnd::HtmlBlock => self.finish_html_block(source),
            TagEnd::BlockQuote(_) => {
                self.flush_block();
                self.quote_depth = self.quote_depth.saturating_sub(1);
                self.quote_groups.pop();
            }
            TagEnd::Item => self.flush_block(),
            TagEnd::List(_) => {
                self.lists.pop();
            }
            TagEnd::CodeBlock => self.flush_block(),
            TagEnd::Table => {
                self.flush_block();
                if let Some(table) = self.table.take() {
                    self.doc.blocks.push(RenderBlock {
                        kind: BlockKind::Table,
                        content: BlockContent::Table {
                            header: table.header,
                            header_sources: table.header_sources,
                            rows: table.rows,
                            row_sources: table.row_sources,
                        },
                        source: range,
                        quote_depth: self.quote_depth,
                        quote_groups: self.quote_groups.clone(),
                        details_start: self.html_details_stack.last().copied(),
                        details_summary: false,
                        footnote_definition: None,
                    });
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                if let Some(table) = self.table.as_mut() {
                    let row = std::mem::take(&mut table.current_row);
                    let sources = std::mem::take(&mut table.current_row_sources);
                    if table.in_header {
                        table.header.push(row);
                        table.header_sources.push(sources);
                    } else {
                        table.rows.push(row);
                        table.row_sources.push(sources);
                    }
                }
            }
            TagEnd::TableCell => {
                if let Some(table) = self.table.as_mut() {
                    let cell = std::mem::take(&mut table.current_cell);
                    table.current_row.push(cell);
                    table
                        .current_row_sources
                        .push(std::mem::take(&mut table.current_cell_source));
                }
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link => {
                self.end_style()
            }
            TagEnd::Image => {
                self.skipping_image = false;
                self.doc.blocks.push(RenderBlock {
                    kind: BlockKind::Image,
                    content: BlockContent::Image {
                        alt: std::mem::take(&mut self.image_alt),
                        dest: std::mem::take(&mut self.image_dest),
                    },
                    source: self.image_range.clone(),
                    quote_depth: self.quote_depth,
                    quote_groups: self.quote_groups.clone(),
                    details_start: self.html_details_stack.last().copied(),
                    details_summary: false,
                    footnote_definition: None,
                });
            }
            _ => {}
        }
    }

    fn finish(mut self, source: &str) -> RenderDoc {
        self.finish_html_block(source);
        self.flush_block();
        self.doc.footnotes = self.footnotes;
        resolve_footnote_targets(&mut self.doc);
        join_hard_break_paragraphs(&mut self.doc.blocks, source);
        self.doc
    }
}

/// Merge paragraphs joined only by two-space hard-break lines into one visual paragraph.
///
/// CommonMark treats a whitespace-only line such as `"  "` as a blank line and therefore
/// starts a new paragraph after it. WYSIWYG Shift+Enter uses exactly those lines to keep
/// empty in-paragraph lines in the source, so rejoin the spans with explicit newline
/// separators to keep all lines of the paragraph on the tighter in-paragraph grid.
fn join_hard_break_paragraphs(blocks: &mut Vec<RenderBlock>, source: &str) {
    if !source.contains("  \n") && !source.contains("  \r\n") {
        return;
    }
    let mut index = 0;
    while index + 1 < blocks.len() {
        let (Some(left), Some(right)) =
            (blocks.get(index).cloned(), blocks.get(index + 1).cloned())
        else {
            break;
        };
        if !matches!(
            (&left.kind, &left.content, &right.kind, &right.content),
            (
                BlockKind::Paragraph,
                BlockContent::Inlines(_),
                BlockKind::Paragraph,
                BlockContent::Inlines(_)
            )
        ) || left.quote_depth != right.quote_depth
            || left.quote_groups != right.quote_groups
            || left.details_start != right.details_start
            || left.details_summary != right.details_summary
            || left.footnote_definition.is_some()
            || right.footnote_definition.is_some()
        {
            index += 1;
            continue;
        }
        let left_end = left.source.end.min(source.len());
        let right_start = right.source.start.min(source.len());
        let Some(break_lines) = hard_break_lines_between(source, left_end, right_start) else {
            index += 1;
            continue;
        };
        let (BlockContent::Inlines(left_spans), BlockContent::Inlines(right_spans)) =
            (&left.content, &right.content)
        else {
            unreachable!()
        };
        let mut spans = left_spans.clone();
        for line in break_lines {
            spans.push(InlineSpan {
                text: "\n".to_owned(),
                style: SpanStyle::PLAIN,
                source: line.end..line.next,
                emoji: false,
                footnote_label: None,
            });
        }
        spans.extend(right_spans.iter().cloned());
        let merged = RenderBlock {
            kind: left.kind,
            content: BlockContent::Inlines(spans),
            source: left.source.start..right.source.end,
            quote_depth: left.quote_depth,
            quote_groups: left.quote_groups,
            details_start: left.details_start,
            details_summary: left.details_summary,
            footnote_definition: left.footnote_definition,
        };
        blocks[index] = merged;
        blocks.remove(index + 1);
    }
}

/// Hard-break lines from the end of `left` through `right`, or `None` when the gap is not
/// made exclusively of two-space blank lines following a hard-break line.
fn hard_break_lines_between(
    source: &str,
    left_end: usize,
    right_start: usize,
) -> Option<Vec<SourceLine>> {
    if left_end > right_start || right_start > source.len() {
        return None;
    }
    let before = &source[..left_end];
    let last_left = pl_core::source_lines::lines(before)
        .filter(|line| line.next == left_end && !line.is_blank(before))
        .last()?;
    if !last_left.has_hard_break(before) {
        return None;
    }
    let gap = &source[left_end..right_start];
    if gap.is_empty() {
        return None;
    }
    let mut result = vec![SourceLine {
        start: last_left.start,
        end: last_left.end,
        next: last_left.next,
    }];
    let mut has_blank_break = false;
    for line in pl_core::source_lines::lines(gap) {
        // `lines` yields an implicit empty final line after a trailing newline; it has no
        // content or line break of its own and does not describe the gap.
        if line.start >= gap.len() {
            break;
        }
        if !line.is_blank(gap) || !line.has_hard_break(gap) || line.next > gap.len() {
            return None;
        }
        has_blank_break = true;
        result.push(SourceLine {
            start: left_end + line.start,
            end: left_end + line.end,
            next: left_end + line.next,
        });
    }
    has_blank_break.then_some(result)
}

/// Resolves the jump target of each synthesized footnote span once all definitions
/// and references have been collected: references jump to their definition, and
/// definition labels jump back to the first reference.
fn resolve_footnote_targets(doc: &mut RenderDoc) {
    let targets: HashMap<String, (Option<usize>, Option<usize>)> = doc
        .footnotes
        .iter()
        .map(|footnote| {
            (
                footnote.label.clone(),
                (
                    footnote.definition.as_ref().map(|range| range.start),
                    footnote.references.first().map(|range| range.start),
                ),
            )
        })
        .collect();
    for block in &mut doc.blocks {
        let mut groups: Vec<&mut Vec<InlineSpan>> = match &mut block.content {
            BlockContent::Inlines(spans) => vec![spans],
            BlockContent::Table { header, rows, .. } => header
                .iter_mut()
                .flatten()
                .chain(rows.iter_mut().flatten())
                .collect(),
            _ => Vec::new(),
        };
        for spans in &mut groups {
            for span in spans.iter_mut() {
                let (Some(role), Some(label)) =
                    (span.style.footnote, span.footnote_label.as_deref())
                else {
                    continue;
                };
                let Some(&(definition, reference)) = targets.get(label) else {
                    continue;
                };
                span.style.footnote_target = match role {
                    FootnoteRole::Reference => definition,
                    FootnoteRole::Label => reference,
                };
            }
        }
    }
}

/// pulldown-cmark omits source ranges for some events; fills them in using the text
/// length so cursor mapping still works.
fn expand_range(range: std::ops::Range<usize>, text: &str, source: &str) -> std::ops::Range<usize> {
    let start = range.start.min(source.len());
    let end = range.end.min(source.len());
    if end > start {
        start..end
    } else {
        start..(start + text.len()).min(source.len())
    }
}

/// Snaps parser event ranges to UTF-8 character boundaries to avoid crashes when
/// layout slices by byte.
fn boundary_range(source: &str, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let start = clamp_boundary(source, range.start);
    let end = clamp_boundary(source, range.end).max(start);
    start..end
}

/// Approximate mapping from event-text indices to source offsets: pulldown-cmark drops
/// the backslash in `\~` and folds entities into single characters. Alignment here is
/// byte-order based and is used only to decide whether a delimiter is escaped.
fn event_offsets(text: &str, source: &str, range: &std::ops::Range<usize>) -> Vec<usize> {
    let source_bytes = source.as_bytes();
    let end = range.end.min(source.len());
    let mut cursor = range.start.min(end);
    let mut offsets = Vec::with_capacity(text.len());
    for byte in text.bytes() {
        while cursor < end && source_bytes[cursor] != byte {
            cursor += 1;
        }
        offsets.push(cursor.min(source.len()));
        if cursor < end {
            cursor += 1;
        }
    }
    offsets
}

/// Whether a delimiter is escaped by a preceding backslash in the source.
fn is_escaped_at(index: usize, offsets: &[usize], source: &str) -> bool {
    offsets
        .get(index)
        .is_some_and(|&offset| offset > 0 && source.as_bytes().get(offset - 1) == Some(&b'\\'))
}

/// Extension syntax: `~subscript~` and `^superscript^`. Returned ranges are byte
/// indices relative to `text`.
fn split_sub_sup(
    text: &str,
    offsets: &[usize],
    source: &str,
    base: SpanStyle,
) -> Vec<(String, usize, usize, SpanStyle)> {
    let bytes = text.as_bytes();
    let mut pieces = Vec::new();
    let mut segment = 0usize;
    let mut cursor = 0usize;
    while cursor < text.len() {
        let marker = bytes[cursor];
        // `~~strikethrough~~` is handled by pulldown-cmark; only single delimiters
        // belong to the extension syntax.
        let doubled = bytes.get(cursor + 1) == Some(&marker);
        if (marker == b'~' || marker == b'^') && !doubled && !is_escaped_at(cursor, offsets, source)
        {
            if let Some(close) = find_sub_sup_close(text, cursor, marker, offsets, source) {
                let content = &text[cursor + 1..close];
                let edge_space = content.chars().next().is_some_and(char::is_whitespace)
                    || content.chars().next_back().is_some_and(char::is_whitespace);
                if !content.is_empty() && !edge_space {
                    if cursor > segment {
                        pieces.push((text[segment..cursor].to_owned(), segment, cursor, base));
                    }
                    let mut style = base;
                    if marker == b'~' {
                        style.sub = true;
                        style.sup = false;
                    } else {
                        style.sup = true;
                        style.sub = false;
                    }
                    pieces.push((content.to_owned(), cursor + 1, close, style));
                    cursor = close + 1;
                    segment = cursor;
                    continue;
                }
            }
        }
        cursor += text[cursor..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(1);
    }
    if segment < text.len() {
        pieces.push((text[segment..].to_owned(), segment, text.len(), base));
    }
    pieces
}

/// Finds the closing delimiter matching `open`; skips escapes and whitespace directly
/// adjacent to delimiters.
fn find_sub_sup_close(
    text: &str,
    open: usize,
    marker: u8,
    offsets: &[usize],
    source: &str,
) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut cursor = open + 1;
    while cursor < text.len() {
        if bytes[cursor] == marker {
            let prev_space = text[..cursor]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
            if !prev_space && !is_escaped_at(cursor, offsets, source) {
                return Some(cursor);
            }
        }
        cursor += text[cursor..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(1);
    }
    None
}

/// Splits bare URLs in plain text into separate clickable spans, leaving the rest of
/// the text in its original style.
fn split_bare_urls(
    text: &str,
    range: &std::ops::Range<usize>,
    style: SpanStyle,
) -> Vec<(String, std::ops::Range<usize>, SpanStyle)> {
    let mut pieces = Vec::new();
    let mut cursor = 0usize;
    for (start, end) in bare_url_ranges(text) {
        if start > cursor {
            pieces.push((
                text[cursor..start].to_owned(),
                range.start + cursor..range.start + start,
                style,
            ));
        }
        let mut link_style = style;
        link_style.link = true;
        pieces.push((
            text[start..end].to_owned(),
            range.start + start..range.start + end,
            link_style,
        ));
        cursor = end;
    }
    if cursor < text.len() {
        pieces.push((
            text[cursor..].to_owned(),
            range.start + cursor..range.start + text.len(),
            style,
        ));
    }
    if pieces.is_empty() {
        pieces.push((text.to_owned(), range.clone(), style));
    }
    pieces
}

/// Finds byte ranges of bare URLs in text that begin with http(s).
fn bare_url_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut index = 0usize;
    while index < text.len() {
        let rest = &text[index..];
        let scheme_len = if rest.starts_with("https://") {
            8usize
        } else if rest.starts_with("http://") {
            7usize
        } else {
            index += rest.chars().next().map(char::len_utf8).unwrap_or(1);
            continue;
        };
        let start = index;
        index += scheme_len;
        while index < text.len() {
            let character = text[index..].chars().next().expect("index is in bounds");
            if is_url_terminator(character) {
                break;
            }
            index += character.len_utf8();
        }
        let mut end = index;
        while end > start + scheme_len
            && matches!(text[..end].chars().next_back(), Some('.' | ',' | ';'))
        {
            end -= 1;
        }
        if end > start + scheme_len {
            ranges.push((start, end));
        }
    }
    ranges
}

fn is_url_terminator(character: char) -> bool {
    character.is_whitespace()
        || matches!(
            character,
            '<' | '>'
                | '"'
                | '\''
                | '('
                | ')'
                | '['
                | ']'
                | '。'
                | '，'
                | '；'
                | '、'
                | '！'
                | '？'
        )
}

/// Locates the Markdown link containing a source offset, so the editing area can read
/// its target address and source range on click.
pub fn link_at(source: &str, offset: usize) -> Option<LinkInfo> {
    for (event, range) in Parser::new_ext(source, parser_options()).into_offset_iter() {
        if let Event::Start(Tag::Link { dest_url, .. }) = event {
            if range.start <= offset && offset < range.end {
                let source_range = expand_reference_link(source, &range);
                let label = link_label_range(source, &source_range);
                let destination = dest_url.into_string();
                let destination = if !destination.contains("://")
                    && !destination.starts_with("mailto:")
                    && destination.contains('@')
                {
                    format!("mailto:{destination}")
                } else {
                    destination
                };
                return Some(LinkInfo {
                    label,
                    destination,
                    source: source_range,
                });
            }
        }
    }
    for (start, end) in bare_url_ranges(source) {
        if start <= offset && offset < end {
            let destination = source[start..end].to_owned();
            return Some(LinkInfo {
                label: start..end,
                source: start..end,
                destination,
            });
        }
    }
    None
}

/// Cheap check against a cached `RenderDoc` before running the full `link_at` parser.
///
/// Returns true only when `offset` falls inside a link span (excluding footnote jumps,
/// which are handled separately by the view layer).
pub fn has_link_at(doc: &RenderDoc, source: &str, offset: usize) -> bool {
    fn spans_in<'a>(block: &'a crate::model::RenderBlock) -> Vec<&'a InlineSpan> {
        match &block.content {
            BlockContent::Inlines(spans) => spans.iter().collect(),
            BlockContent::Table { header, rows, .. } => header
                .iter()
                .flatten()
                .chain(rows.iter().flatten())
                .flatten()
                .collect(),
            _ => Vec::new(),
        }
    }
    // Be deliberately permissive: `link_at`'s event range includes the `[` before the
    // label and the `](destination)` after it. A false positive only runs `link_at`,
    // while a false negative would miss a real link.
    if bare_url_ranges(source)
        .iter()
        .any(|&(start, end)| start <= offset && offset < end)
    {
        return true;
    }
    doc.blocks.iter().any(|block| {
        spans_in(block).iter().any(|span| {
            span.style.link
                && span.style.footnote.is_none()
                && span.source.start.saturating_sub(1) <= offset
                && offset < block.source.end
        })
    })
}

/// A reference link's event range may cover only `[text]`; append the following `[label]`.
fn expand_reference_link(source: &str, range: &std::ops::Range<usize>) -> std::ops::Range<usize> {
    let text = source.get(range.clone()).unwrap_or("");
    if !text.starts_with('[') || !text.ends_with(']') || text.contains("](") {
        return range.clone();
    }
    let rest = &source[range.end.min(source.len())..];
    let trimmed = rest.trim_start_matches([' ', '\t']);
    let Some(after_open) = trimmed.strip_prefix('[') else {
        return range.clone();
    };
    let Some(close) = after_open.find(']') else {
        return range.clone();
    };
    let consumed = rest.len() - trimmed.len() + close + 2;
    range.start..(range.end + consumed).min(source.len())
}

/// The source range of link text: for inline/reference links take the square brackets,
/// for autolinks take the angle brackets or the whole bare URL.
fn link_label_range(source: &str, range: &std::ops::Range<usize>) -> std::ops::Range<usize> {
    let text = source.get(range.clone()).unwrap_or("");
    if text.len() >= 2 && text.starts_with('<') && text.ends_with('>') {
        return range.start + 1..range.end - 1;
    }
    if let Some(open) = text.find('[') {
        if let Some(relative_close) = find_label_close(&text[open + 1..]) {
            let close = open + 1 + relative_close;
            return range.start + open + 1..range.start + close;
        }
    }
    range.clone()
}

/// Finds the closing bracket matching the link text, allowing nested brackets and
/// escapes within the label.
fn find_label_close(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
            continue;
        }
        match character {
            '[' => depth += 1,
            ']' if depth == 0 => return Some(index),
            ']' => depth -= 1,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_heading_and_inline_styles() {
        let doc = parse("# Title **bold** and `code`\n");
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].kind, BlockKind::Heading(1));
        let BlockContent::Inlines(spans) = &doc.blocks[0].content else {
            panic!("heading should contain inline spans");
        };
        assert!(spans.iter().any(|span| span.style.bold));
        assert!(spans.iter().any(|span| span.style.code));
    }

    #[test]
    fn parses_inline_math_with_source_range() {
        let source = "The mass-energy equation $E = mc^2$ holds\n";
        let doc = parse(source);
        let BlockContent::Inlines(spans) = &doc.blocks[0].content else {
            panic!("paragraph expected");
        };
        let math = spans
            .iter()
            .find(|span| span.style.math)
            .expect("math span");
        assert_eq!(math.text, "E = mc^2");
        assert_eq!(&source[math.source.clone()], "$E = mc^2$");
    }

    #[test]
    fn parses_markdown_sub_and_sup() {
        let source = "H~2~O and X^2^ (extended syntax)\n";
        let doc = parse(source);
        let block = &doc.blocks[0];
        assert_eq!(inline_text(block), "H2O and X2 (extended syntax)");
        let BlockContent::Inlines(spans) = &block.content else {
            panic!("inline content expected");
        };
        let sub = spans.iter().find(|span| span.style.sub).expect("sub span");
        assert_eq!(sub.text, "2");
        assert_eq!(&source[sub.source.clone()], "2");
        let sup = spans.iter().find(|span| span.style.sup).expect("sup span");
        assert_eq!(sup.text, "2");
        assert_eq!(&source[sup.source.clone()], "2");
    }

    #[test]
    fn sub_sup_keeps_strikethrough_math_and_escapes_intact() {
        let source = "~~Delete~~ $x^2$ \\~literal\\~ ~ spaces ~\n";
        let doc = parse(source);
        let block = &doc.blocks[0];
        let BlockContent::Inlines(spans) = &block.content else {
            panic!("inline content expected");
        };
        assert!(spans.iter().any(|span| span.style.strike));
        assert!(spans.iter().any(|span| span.style.math));
        assert!(spans.iter().all(|span| !span.style.sub && !span.style.sup));
        assert!(inline_text(block).contains("~literal~"));
    }

    #[test]
    fn sub_sup_does_not_break_bare_urls() {
        let doc = parse("Visit https://example.com/a^2^b here\n");
        let block = &doc.blocks[0];
        let BlockContent::Inlines(spans) = &block.content else {
            panic!("inline content expected");
        };
        let link = spans
            .iter()
            .find(|span| span.style.link)
            .expect("bare url span");
        assert_eq!(link.text, "https://example.com/a^2^b");
        assert!(spans.iter().all(|span| !span.style.sup));
    }

    #[test]
    fn parses_display_math_as_own_block() {
        let source = "$$\n\\frac{a+b}{c+d}\n$$\n";
        let doc = parse(source);
        let block = doc
            .blocks
            .iter()
            .find(|block| block.kind == BlockKind::Math)
            .expect("math block");
        let BlockContent::Math { tex } = &block.content else {
            panic!("math content expected");
        };
        assert!(tex.contains("\\frac{a+b}{c+d}"));
        assert!(source[block.source.clone()].starts_with("$$"));
    }

    #[test]
    fn parses_table_task_list_and_image() {
        let doc = parse("- [x] Done\n\n| A | B |\n| - | - |\n| 1 | 2 |\n\n![Diagram](a.png)\n");
        assert!(doc.blocks.iter().any(|block| matches!(
            block.kind,
            BlockKind::ListItem {
                checked: Some(true),
                ..
            }
        )));
        let table = doc
            .blocks
            .iter()
            .find(|block| block.kind == BlockKind::Table)
            .expect("table block");
        let BlockContent::Table {
            header,
            header_sources,
            rows,
            row_sources,
        } = &table.content
        else {
            panic!("table content expected");
        };
        assert_eq!(header.len(), 1);
        assert_eq!(header[0].len(), 2);
        assert_eq!(header_sources[0].len(), 2);
        assert_eq!(rows.len(), 1);
        assert_eq!(row_sources[0].len(), 2);
        assert!(doc
            .blocks
            .iter()
            .any(|block| block.kind == BlockKind::Image));
    }

    #[test]
    fn parses_titled_and_linked_images() {
        let doc = parse(
            "![Sample image](local/a.png \"Image title\")\n\n[![GitHub Logo](b.png)](https://github.com)\n",
        );
        let images: Vec<(String, String)> = doc
            .blocks
            .iter()
            .filter_map(|block| match &block.content {
                BlockContent::Image { alt, dest } => Some((alt.clone(), dest.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            images,
            vec![
                ("Sample image".to_owned(), "local/a.png".to_owned()),
                ("GitHub Logo".to_owned(), "b.png".to_owned()),
            ]
        );
    }

    #[test]
    fn parses_blockquote_as_single_block() {
        let doc = parse("> Notes are kept in memory for this demo.\n");
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].kind, BlockKind::Quote);
        let BlockContent::Inlines(spans) = &doc.blocks[0].content else {
            panic!("blockquote should contain inline spans");
        };
        let text: String = spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, "Notes are kept in memory for this demo.");
    }

    #[test]
    fn keeps_multiple_blockquote_paragraphs_in_one_block() {
        let doc = parse("> First paragraph\n>\n> Second paragraph\n");
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].kind, BlockKind::Quote);
        let BlockContent::Inlines(spans) = &doc.blocks[0].content else {
            panic!("blockquote should contain inline spans");
        };
        let text: String = spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, "First paragraph\nSecond paragraph");
    }

    #[test]
    fn nested_blockquotes_keep_each_depth() {
        let source = "> Level one\n>\n> > Level two\n>\n> > > Level three\n>\n> Outer ending\n";
        let doc = parse(source);
        let quotes: Vec<&RenderBlock> = doc
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::Quote)
            .collect();
        let depths: Vec<usize> = quotes.iter().map(|block| block.quote_depth).collect();
        let texts: Vec<String> = quotes
            .iter()
            .map(|block| match &block.content {
                BlockContent::Inlines(spans) => {
                    spans.iter().map(|span| span.text.as_str()).collect()
                }
                _ => String::new(),
            })
            .collect();
        assert_eq!(
            texts,
            vec!["Level one", "Level two", "Level three", "Outer ending"]
        );
        assert_eq!(depths, vec![1, 2, 3, 1]);
    }

    #[test]
    fn demo_document_nested_quotes_have_no_empty_blocks() {
        let source = concat!(
            "> This is a level-one quote.\n\n",
            "> This is a level-one quote.\n",
            ">\n",
            "> > This is a level-two nested quote.\n",
            "> >\n",
            "> > > This is a level-three nested quote.\n",
        );
        let doc = parse(source);
        let quotes: Vec<&RenderBlock> = doc
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::Quote)
            .collect();
        let texts: Vec<String> = quotes
            .iter()
            .map(|block| match &block.content {
                BlockContent::Inlines(spans) => {
                    spans.iter().map(|span| span.text.as_str()).collect()
                }
                _ => String::new(),
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                "This is a level-one quote.",
                "This is a level-one quote.",
                "This is a level-two nested quote.",
                "This is a level-three nested quote."
            ]
        );
        let depths: Vec<usize> = quotes.iter().map(|block| block.quote_depth).collect();
        assert_eq!(depths, vec![1, 1, 2, 3]);
    }

    #[test]
    fn spans_keep_source_offsets() {
        let source = "Body **highlight** ending";
        let doc = parse(source);
        let Some(block) = doc.blocks.first() else {
            panic!("paragraph expected");
        };
        let BlockContent::Inlines(spans) = &block.content else {
            panic!("inline spans expected");
        };
        let bold = spans.iter().find(|span| span.style.bold).unwrap();
        assert_eq!(&source[bold.source.clone()], "highlight");
        assert_eq!(
            super::super::offset::locate_text(source, &bold.source, &bold.text),
            0
        );
    }

    #[test]
    fn expands_emoji_shortcodes_with_source_offsets() {
        let source = "Hi :smile:! ` :smile: `";
        let doc = parse(source);
        let Some(block) = doc.blocks.first() else {
            panic!("paragraph expected");
        };
        let BlockContent::Inlines(spans) = &block.content else {
            panic!("inline spans expected");
        };
        let emoji = spans.iter().find(|span| span.emoji).unwrap();
        assert_eq!(emoji.text, "😄");
        assert_eq!(&source[emoji.source.clone()], ":smile:");
        assert_eq!(spans.iter().filter(|span| span.emoji).count(), 1);
        assert!(spans.iter().any(|span| span.style.code && !span.emoji));
    }

    #[test]
    fn list_item_text_stays_with_its_marker() {
        let source = "- Block-based, WYSIWYG editing\n- [x] Done\n";
        let doc = parse(source);
        assert_eq!(doc.blocks.len(), 2);

        let first = &doc.blocks[0];
        assert!(matches!(first.kind, BlockKind::ListItem { .. }));
        let BlockContent::Inlines(spans) = &first.content else {
            panic!("list item should contain inline spans");
        };
        let text: String = spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, "Block-based, WYSIWYG editing");
        assert_eq!(
            spans.first().unwrap().source.start,
            source.find("Block-based").unwrap()
        );

        let second = &doc.blocks[1];
        assert!(matches!(
            second.kind,
            BlockKind::ListItem {
                checked: Some(true),
                ..
            }
        ));
        let BlockContent::Inlines(spans) = &second.content else {
            panic!("task item should contain inline spans");
        };
        let text: String = spans.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(text, "Done");
    }

    #[test]
    fn different_unordered_markers_form_separate_lists() {
        let doc = parse("* Item A\n* Item B\n\n+ Item C\n+ Item D\n");
        let indices: Vec<usize> = doc
            .blocks
            .iter()
            .filter_map(|block| match block.kind {
                BlockKind::ListItem {
                    ordered: false,
                    index,
                    depth: 0,
                    ..
                } => Some(index),
                _ => None,
            })
            .collect();
        assert_eq!(indices, vec![1, 2, 1, 2]);
    }

    #[test]
    fn bare_list_marker_without_space_stays_plain_text() {
        for source in ["-", "*", "+", "1.", "2)"] {
            let doc = parse(source);
            assert_eq!(doc.blocks.len(), 1, "{source:?}");
            assert_eq!(doc.blocks[0].kind, BlockKind::Paragraph, "{source:?}");
            let BlockContent::Inlines(spans) = &doc.blocks[0].content else {
                panic!("plain paragraph expected");
            };
            let text: String = spans.iter().map(|span| span.text.as_str()).collect();
            assert_eq!(text, source);
            let original: String = spans
                .iter()
                .map(|span| &source[span.source.clone()])
                .collect();
            assert_eq!(original, source);
        }
    }

    #[test]
    fn bare_list_marker_in_quote_waits_for_space() {
        let doc = parse("> -");
        assert!(doc
            .blocks
            .iter()
            .all(|block| !matches!(block.kind, BlockKind::ListItem { .. })));
        let mut text = String::new();
        for block in &doc.blocks {
            if let BlockContent::Inlines(spans) = &block.content {
                for span in spans {
                    text.push_str(&span.text);
                }
            }
        }
        assert_eq!(text, "-");
    }

    #[test]
    fn list_marker_followed_by_space_still_creates_item() {
        for source in ["- ", "* item", "1. item"] {
            let doc = parse(source);
            assert!(
                doc.blocks
                    .iter()
                    .any(|block| matches!(block.kind, BlockKind::ListItem { .. })),
                "{source:?}"
            );
        }
    }

    #[test]
    fn link_at_returns_destination_and_source_ranges() {
        let source = "See here: [Doc](https://example.com/a?b=1) end";
        let offset = source.find("Doc").unwrap() + 1;
        let link = link_at(source, offset).expect("link at offset");
        assert_eq!(link.destination, "https://example.com/a?b=1");
        assert_eq!(&source[link.label], "Doc");
        assert_eq!(&source[link.source], "[Doc](https://example.com/a?b=1)");
        assert!(link_at(source, 0).is_none());
    }

    #[test]
    fn has_link_at_agrees_with_link_at_for_cached_docs() {
        let cases = [
            "See [Doc](https://example.com/a) end",
            "Reference [Doc][ref] end\n\n[ref]: https://example.com/b",
            "Bare https://example.com/c end",
            "<https://example.com/d>",
            "Footnote[^1] end\n\n[^1]: definition",
            "![alt](https://example.com/image.png)",
        ];
        for source in cases {
            let doc = parse(source);
            for offset in 0..=source.len() {
                if !source.is_char_boundary(offset) {
                    continue;
                }
                if link_at(source, offset).is_some() {
                    assert!(
                        has_link_at(&doc, source, offset),
                        "missed link at offset {offset} in {source:?}"
                    );
                }
            }
        }
        assert!(!has_link_at(
            &parse("plain text without links"),
            "plain text without links",
            4
        ));
    }

    #[test]
    fn link_at_reads_angle_bracket_destination() {
        let source = "[Note](<https://example.com/a b>)";
        let link = link_at(source, 2).expect("link at offset");
        assert_eq!(link.destination, "https://example.com/a b");
        assert_eq!(&source[link.label], "Note");
    }

    #[test]
    fn link_at_reads_reference_style_links() {
        let source = concat!(
            "### 7.3 Reference-style links\n\n",
            "This is a [Google][google-link].\n\n",
            "This is another [GitHub][github-link].\n\n",
            "[google-link]: https://www.google.com\n",
            "[github-link]: https://github.com\n",
        );
        let google = link_at(source, source.find("Google").unwrap() + 1).expect("Google link");
        assert_eq!(google.destination, "https://www.google.com");
        assert_eq!(&source[google.label], "Google");
        assert!(source[google.source.clone()].starts_with("[Google][google-link]"));

        let github = link_at(source, source.find("GitHub").unwrap() + 1).expect("GitHub link");
        assert_eq!(github.destination, "https://github.com");
        assert_eq!(&source[github.label], "GitHub");
    }

    #[test]
    fn link_at_reads_all_autolink_forms() {
        let source = concat!(
            "### 7.2 Autolinks\n\n",
            "https://www.example.com\n\n",
            "<https://www.example.com>\n\n",
            "<user@example.com>\n",
        );

        let bare = link_at(source, source.find("https://www.example.com").unwrap() + 2)
            .expect("bare URL link");
        assert_eq!(bare.destination, "https://www.example.com");
        assert_eq!(&source[bare.label], "https://www.example.com");

        let angle = link_at(source, source.find("<https").unwrap() + 2).expect("angle URL link");
        assert_eq!(angle.destination, "https://www.example.com");
        assert_eq!(&source[angle.label], "https://www.example.com");

        let email =
            link_at(source, source.find("user@example.com").unwrap() + 2).expect("email link");
        assert_eq!(email.destination, "mailto:user@example.com");
        assert_eq!(&source[email.label], "user@example.com");
    }

    #[test]
    fn bare_urls_are_rendered_as_links() {
        let doc = parse("https://www.example.com");
        let BlockContent::Inlines(spans) = &doc.blocks[0].content else {
            panic!("autolink should be inline content");
        };
        assert!(spans.iter().any(|span| span.style.link));
    }

    #[test]
    fn code_block_lines_match_source() {
        let lf = concat!(
            "```javascript\n",
            "function greet(name) {\n",
            "  return `Hello, ${name}!`;\n",
            "}\n",
            "\n",
            "console.log(greet(\"Markdown\"));\n",
            "```\n",
        );
        let expected = [
            "function greet(name) {",
            "  return `Hello, ${name}!`;",
            "}",
            "",
            "console.log(greet(\"Markdown\"));",
        ];
        for source in [lf.to_owned(), lf.replace('\n', "\r\n")] {
            let doc = parse(&source);
            let BlockContent::Code { lines, .. } = &doc.blocks[0].content else {
                panic!("fenced block should be code content");
            };
            assert_eq!(lines, &expected);
        }
    }

    #[test]
    fn spans_keep_utf8_boundaries_in_crlf_blockquotes() {
        let source = "> Fïrst paragraph\r\n>\r\n> Cövering CommonMark\r\n";
        let doc = parse(source);
        for block in &doc.blocks {
            let BlockContent::Inlines(spans) = &block.content else {
                continue;
            };
            for span in spans {
                assert!(
                    source.is_char_boundary(span.source.start),
                    "span start {:?} for {:?}",
                    span.source,
                    span.text
                );
                assert!(
                    source.is_char_boundary(span.source.end),
                    "span end {:?} for {:?}",
                    span.source,
                    span.text
                );
            }
        }
    }

    fn inline_text(block: &RenderBlock) -> String {
        match &block.content {
            BlockContent::Inlines(spans) => spans.iter().map(|span| span.text.as_str()).collect(),
            _ => String::new(),
        }
    }

    #[test]
    fn crlf_html_spans_keep_exact_source_offsets() {
        // pulldown-cmark normalizes CRLF to LF inside Html events; offsets must come
        // from the original source.
        let source = concat!(
            "<div>\r\n",
            "  <p>This is an HTML paràgraph. </p>\r\n",
            "  <strong>This is HTML bôld text.</strong>\r\n",
            "</div>\r\n",
            "\r\n",
            "<ul>\r\n",
            "  <li>HTML item öne</li>\r\n",
            "</ul>\r\n",
        );
        let doc = parse(source);
        let mut checked = 0;
        for block in &doc.blocks {
            let BlockContent::Inlines(spans) = &block.content else {
                continue;
            };
            for span in spans {
                assert!(source.is_char_boundary(span.source.start), "{span:?}");
                assert!(source.is_char_boundary(span.source.end), "{span:?}");
                assert_eq!(&source[span.source.clone()], span.text, "{span:?}");
                checked += 1;
            }
        }
        assert!(
            checked >= 3,
            "should parse multiple HTML spans with offsets"
        );
    }

    #[test]
    fn parses_common_html_block_and_inline_styles() {
        let source = concat!(
            "<div>\n",
            "  <p>This is an HTML paragraph.</p>\n",
            "  <strong>This is HTML bold text.</strong>\n",
            "  <em>This is HTML italic text.</em>\n",
            "</div>\n",
        );
        let doc = parse(source);
        assert_eq!(doc.blocks.len(), 3, "{:#?}", doc.blocks);
        assert_eq!(inline_text(&doc.blocks[0]), "This is an HTML paragraph.");

        let bold = &doc.blocks[1];
        let BlockContent::Inlines(spans) = &bold.content else {
            panic!("inline HTML should produce spans");
        };
        assert_eq!(inline_text(bold), "This is HTML bold text.");
        assert!(spans.iter().all(|span| span.style.bold));

        let italic = &doc.blocks[2];
        let BlockContent::Inlines(spans) = &italic.content else {
            panic!("inline HTML should produce spans");
        };
        assert_eq!(inline_text(italic), "This is HTML italic text.");
        assert!(spans.iter().all(|span| span.style.italic));
        for block in &doc.blocks {
            let BlockContent::Inlines(spans) = &block.content else {
                continue;
            };
            for span in spans {
                assert!(&source[span.source.clone()] == span.text, "{span:?}");
            }
        }
    }

    #[test]
    fn parses_html_lists() {
        let source = concat!(
            "<ul>\n",
            "  <li>HTML item one</li>\n",
            "  <li>HTML item two</li>\n",
            "  <li>HTML item three</li>\n",
            "</ul>\n",
        );
        let doc = parse(source);
        assert_eq!(doc.blocks.len(), 3);
        for (index, block) in doc.blocks.iter().enumerate() {
            assert!(matches!(
                block.kind,
                BlockKind::ListItem {
                    ordered: false,
                    depth: 0,
                    ..
                }
            ));
            assert_eq!(
                inline_text(block),
                format!("HTML item {}", ["one", "two", "three"][index])
            );
        }
    }

    #[test]
    fn parses_html_table() {
        let source = concat!(
            "<table>\n",
            "  <thead>\n",
            "    <tr><th>Name</th><th>Type</th></tr>\n",
            "  </thead>\n",
            "  <tbody>\n",
            "    <tr><td>Markdown</td><td>Markup language</td></tr>\n",
            "    <tr><td>HTML</td><td>HyperText Markup Language</td></tr>\n",
            "  </tbody>\n",
            "</table>\n",
        );
        let doc = parse(source);
        let table = doc
            .blocks
            .iter()
            .find(|block| block.kind == BlockKind::Table)
            .expect("HTML table block");
        let BlockContent::Table {
            header,
            rows,
            header_sources,
            row_sources,
        } = &table.content
        else {
            panic!("table content expected");
        };
        let cell_text = |cell: &Vec<InlineSpan>| -> String {
            cell.iter().map(|span| span.text.as_str()).collect()
        };
        assert_eq!(header.len(), 1);
        assert_eq!(header[0].len(), 2);
        assert_eq!(cell_text(&header[0][0]), "Name");
        assert_eq!(cell_text(&header[0][1]), "Type");
        assert_eq!(header_sources[0].len(), 2);
        assert_eq!(rows.len(), 2);
        assert_eq!(cell_text(&rows[1][1]), "HyperText Markup Language");
        assert_eq!(row_sources[1].len(), 2);
    }

    #[test]
    fn parses_html_details_summary_and_content() {
        let source = concat!(
            "<details>\n",
            "  <summary>Click to expand details</summary>\n",
            "\n",
            "  This is the content of the collapsed section.\n",
            "\n",
            "  It can contain paragraphs, lists, and more.\n",
            "\n",
            "  - Content one\n",
            "  - Content two\n",
            "\n",
            "</details>\n",
        );
        let doc = parse(source);
        let texts: Vec<String> = doc.blocks.iter().map(inline_text).collect();
        assert_eq!(
            texts,
            vec![
                "Click to expand details",
                "This is the content of the collapsed section.",
                "It can contain paragraphs, lists, and more.",
                "Content one",
                "Content two",
            ]
        );
        let start = source.find("<details>").unwrap();
        assert!(
            doc.blocks
                .iter()
                .all(|block| block.details_start == Some(start)),
            "all content should belong to the details region"
        );
        let summary = &doc.blocks[0];
        assert!(summary.details_summary);
        assert!(doc.blocks[1..].iter().all(|block| !block.details_summary));
        let BlockContent::Inlines(spans) = &summary.content else {
            panic!("summary should be inline content");
        };
        assert!(spans.iter().all(|span| span.style.bold));
    }

    #[test]
    fn parses_html_sub_sup_and_colors() {
        let doc = parse("H<sub>2</sub>O\n\nE = mc<sup>2</sup>\n");
        let water = &doc.blocks[0];
        let BlockContent::Inlines(spans) = &water.content else {
            panic!("inline content expected");
        };
        assert_eq!(inline_text(water), "H2O");
        let sub = spans.iter().find(|span| span.style.sub).expect("sub span");
        assert_eq!(sub.text, "2");
        assert_eq!(&"H<sub>2</sub>O"[sub.source.clone()], "2");

        let energy = &doc.blocks[1];
        let BlockContent::Inlines(spans) = &energy.content else {
            panic!("inline content expected");
        };
        let sup = spans.iter().find(|span| span.style.sup).expect("sup span");
        assert_eq!(sup.text, "2");

        let source = concat!(
            "<span style=\"color: red;\">Red text</span>\n",
            "<span style=\"color: blue;\">Blue text</span>\n",
            "<span style=\"background-color: yellow;\">Yellow background text</span>\n",
        );
        let doc = parse(source);
        let colors: Vec<_> = doc
            .blocks
            .iter()
            .flat_map(|block| match &block.content {
                BlockContent::Inlines(spans) => spans.to_vec(),
                _ => Vec::new(),
            })
            .filter(|span| span.style.color.is_some() || span.style.background.is_some())
            .collect();
        assert_eq!(colors.len(), 3);
        assert_eq!(
            colors[0].style.color,
            Some(crate::HtmlColor::rgb(255, 0, 0))
        );
        assert_eq!(
            colors[1].style.color,
            Some(crate::HtmlColor::rgb(0, 0, 255))
        );
        assert_eq!(
            colors[2].style.background,
            Some(crate::HtmlColor::rgb(255, 255, 0))
        );
        for span in &colors {
            assert!(&source[span.source.clone()] == span.text, "{span:?}");
        }
    }

    #[test]
    fn renders_footnote_references_and_definitions() {
        let source = concat!(
            "Here is a footnote[^1] and another[^note].\n",
            "\n",
            "[^1]: First *footnote*.\n",
            "\n",
            "[^note]: Second footnote.\n",
        );
        let doc = parse(source);
        assert_eq!(doc.blocks.len(), 3);
        assert_eq!(doc.footnotes.len(), 2);
        assert_eq!(doc.footnotes[0].label, "1");
        assert_eq!(doc.footnotes[0].number, 1);
        assert_eq!(doc.footnotes[1].label, "note");
        assert_eq!(doc.footnotes[1].number, 2);

        let first_ref = &doc.blocks[0];
        let BlockContent::Inlines(spans) = &first_ref.content else {
            panic!("inline content expected");
        };
        let reference = spans
            .iter()
            .find(|span| span.style.footnote == Some(FootnoteRole::Reference))
            .expect("footnote reference span");
        assert_eq!(reference.text, "[1]");
        assert!(reference.style.sup && reference.style.link);
        assert_eq!(&source[reference.source.clone()], "[^1]");
        assert_eq!(
            reference.style.footnote_target,
            Some(source.find("[^1]:").unwrap())
        );
        assert_eq!(reference.footnote_label.as_deref(), Some("1"));

        let second_ref = spans
            .iter()
            .filter(|span| span.style.footnote == Some(FootnoteRole::Reference))
            .nth(1)
            .expect("second footnote reference span");
        assert_eq!(second_ref.text, "[2]");
        assert_eq!(&source[second_ref.source.clone()], "[^note]");
        assert_eq!(
            second_ref.style.footnote_target,
            Some(source.find("[^note]:").unwrap())
        );

        let first_def = &doc.blocks[1];
        let marker = first_def
            .footnote_definition
            .as_ref()
            .expect("footnote definition marker");
        assert_eq!(marker.label, "1");
        assert_eq!(&source[marker.marker.clone()], "[^1]:");
        let BlockContent::Inlines(spans) = &first_def.content else {
            panic!("inline content expected");
        };
        let label = spans
            .iter()
            .find(|span| span.style.footnote == Some(FootnoteRole::Label))
            .expect("footnote label span");
        assert_eq!(label.text, "1. ");
        assert_eq!(&source[label.source.clone()], "[^1]:");
        assert_eq!(
            label.style.footnote_target,
            Some(source.find("[^1]").unwrap())
        );
        assert!(!spans.iter().any(|span| span.text == "\n"));
        assert_eq!(inline_text(first_def), "1. First footnote.");
        assert!(spans.iter().any(|span| span.style.italic));
    }

    #[test]
    fn numbers_footnotes_by_first_reference_and_reuses_references() {
        let source = concat!(
            "Text[^b] and[^a] and[^b].\n",
            "\n",
            "[^a]: Alpha.\n",
            "\n",
            "[^b]: Beta.\n",
            "\n",
            "[^unused]: Unused.\n",
        );
        let doc = parse(source);
        let labels: Vec<_> = doc
            .footnotes
            .iter()
            .map(|footnote| {
                (
                    footnote.label.as_str(),
                    footnote.number,
                    footnote.references.len(),
                )
            })
            .collect();
        assert_eq!(labels, vec![("b", 1, 2), ("a", 2, 1), ("unused", 3, 0)]);
        let all_spans: Vec<_> = doc
            .blocks
            .iter()
            .flat_map(|block| match &block.content {
                BlockContent::Inlines(spans) => spans.clone(),
                _ => Vec::new(),
            })
            .collect();
        let references: Vec<_> = all_spans
            .iter()
            .filter(|span| span.style.footnote == Some(FootnoteRole::Reference))
            .map(|span| span.text.as_str())
            .collect();
        assert_eq!(references, vec!["[1]", "[2]", "[1]"]);
    }

    #[test]
    fn normalized_footnote_labels_keep_marker_offsets() {
        let source = "Note[^Ref].\n\n[^Ref]: Body.\n";
        let doc = parse(source);
        assert_eq!(doc.footnotes.len(), 1);
        assert_eq!(doc.blocks.len(), 2);
        let marker = doc.blocks[1]
            .footnote_definition
            .as_ref()
            .expect("footnote definition marker");
        assert_eq!(&source[marker.marker.clone()], "[^Ref]:");
        assert_eq!(inline_text(&doc.blocks[1]), "1. Body.");
    }

    #[test]
    fn footnotes_inside_code_are_not_parsed() {
        let source = "`[^1]`\n\n```md\n[^1]: not a footnote\n```\n";
        let doc = parse(source);
        assert!(doc.footnotes.is_empty());
        assert!(doc
            .blocks
            .iter()
            .all(|block| block.footnote_definition.is_none()));
    }
}
