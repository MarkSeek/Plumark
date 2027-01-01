//! Unified source-line classification for paragraphs, blank lines, and in-paragraph lines.
//!
//! Parsed blocks cover the source lines that produce visible text. The remaining source lines are
//! either paragraph separators, visible empty paragraph lines, or the dedicated empty line that a
//! paragraph's trailing hard break renders before the next block.

use std::collections::{HashMap, HashSet};

use pl_core::source_lines::{lines as source_lines, SourceLine};

use crate::{BlockContent, BlockKind, RenderBlock, RenderDoc};

/// A source blank line outside block content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlankLine {
    /// Start byte offset of the blank line.
    pub offset: usize,
    /// End byte offset of the blank line content, excluding its line break.
    pub end: usize,
    /// Whether the line is a visible empty paragraph instead of a hidden separator.
    pub visible: bool,
}

/// Source lines classified once per document so rendering, hit testing, and editing agree on
/// paragraphs, blank separators, and in-paragraph lines.
#[derive(Debug, Clone)]
pub struct DocumentLines {
    lines: Vec<SourceLine>,
    blanks: Vec<BlankLine>,
    /// Block start offset -> start offset of its dedicated trailing hard-break line.
    continuations: HashMap<usize, usize>,
}

impl DocumentLines {
    /// Classify every source line against the parsed blocks of `doc`.
    pub fn new(doc: &RenderDoc, source: &str) -> Self {
        let lines: Vec<SourceLine> = source_lines(source).collect();
        let mut continuations = HashMap::new();
        for block in &doc.blocks {
            if let Some(offset) = paragraph_continuation_offset(block, &lines, source) {
                continuations.insert(block.source.start, offset);
            }
        }
        let blanks = classify_blanks(doc, &lines, source, &continuations);
        Self {
            lines,
            blanks,
            continuations,
        }
    }

    /// Blank lines outside blocks, in source order.
    pub fn blanks(&self) -> &[BlankLine] {
        &self.blanks
    }

    /// All classified source lines.
    pub fn lines(&self) -> &[SourceLine] {
        &self.lines
    }

    /// Start offset of the empty continuation line rendered for a paragraph's trailing hard break.
    pub fn paragraph_continuation(&self, block: &RenderBlock) -> Option<usize> {
        self.continuations.get(&block.source.start).copied()
    }

    /// Number of trailing source newlines at the end of a block that have not produced visual
    /// lines, such as the final `> ` of a quote block.
    pub fn trailing_source_lines(&self, block: &RenderBlock, source: &str) -> usize {
        let end = block.source.end.min(source.len());
        let last_text_end = match &block.content {
            BlockContent::Inlines(spans) => spans
                .last()
                .map(|span| span.source.end.min(end))
                .unwrap_or(block.source.start.min(end)),
            _ => end,
        };
        let count = source[last_text_end..end]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        let followed_by_blank_line = matches!(&block.content, BlockContent::Inlines(_))
            && source
                .get(end..)
                .map_or(false, |rest| rest.starts_with('\n'));
        if followed_by_blank_line {
            count.saturating_sub(1)
        } else {
            count
        }
    }
}

/// A paragraph's trailing hard break only renders an empty continuation line when the next source
/// line is a dedicated blank line (another blank line or the end of the source follows it). A
/// single newline before the next block is just the paragraph separator, so trailing spaces stay
/// invisible.
fn paragraph_continuation_offset(
    block: &RenderBlock,
    lines: &[SourceLine],
    source: &str,
) -> Option<usize> {
    if !matches!(block.kind, BlockKind::Paragraph)
        || !matches!(block.content, BlockContent::Inlines(_))
    {
        return None;
    }
    let end = block.source.end.min(source.len());
    let hard_break_index = lines
        .iter()
        .rposition(|line| line.next == end && line.has_hard_break(source))?;
    let continuation = lines.get(hard_break_index + 1)?;
    if !continuation.is_blank(source) {
        return None;
    }
    let dedicated = lines
        .get(hard_break_index + 2)
        .map_or(true, |next| next.is_blank(source));
    dedicated.then_some(continuation.start)
}

/// Collect blank lines outside block ranges and decide which of them are visible empty paragraphs.
fn classify_blanks(
    doc: &RenderDoc,
    lines: &[SourceLine],
    source: &str,
    continuations: &HashMap<usize, usize>,
) -> Vec<BlankLine> {
    // Merge block source ranges once so each line's coverage check is O(1) instead of O(blocks).
    let mut ranges: Vec<(usize, usize)> = doc
        .blocks
        .iter()
        .map(|block| (block.source.start, block.source.end))
        .collect();
    ranges.sort_unstable_by_key(|&(start, _)| start);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        if end <= start {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    let continuation_offsets: HashSet<usize> = continuations.values().copied().collect();
    let mut range_index = 0usize;
    let mut covered = Vec::with_capacity(lines.len());
    for line in lines {
        while range_index < merged.len() && merged[range_index].1 <= line.start {
            range_index += 1;
        }
        let inside_block = range_index < merged.len() && merged[range_index].0 <= line.start;
        covered.push(inside_block || continuation_offsets.contains(&line.start));
    }
    let is_blank = |index: usize| !covered[index] && lines[index].is_blank(source);

    let mut result = Vec::new();
    let mut index = 0usize;
    // Blank runs are visited in ascending offset order, so the quote checks sweep the
    // block list once instead of scanning every block per run; a naive per-run scan
    // made opening long documents quadratic.
    let mut block_cursor = 0usize;
    let mut after_quote_best: Option<&RenderBlock> = None;
    while index < lines.len() {
        if !is_blank(index) {
            index += 1;
            continue;
        }
        let run_start = index;
        while index < lines.len() && is_blank(index) {
            index += 1;
        }
        let count = index - run_start;
        let followed_by_text = index < lines.len();
        // Among consecutive blank lines, each pair represents one empty paragraph; any leftover
        // single blank line is just a paragraph separator.
        let mut visible_count = if followed_by_text {
            (count - 1) / 2
        } else {
            (count / 2).max(1)
        };
        // After leaving an empty quote line, the blank line left in the source is the new
        // paragraph holding the caret and must be shown with a placeholder; otherwise the
        // following paragraph would sit on the same line as the caret. Blank lines between quotes
        // are still separators and stay hidden.
        if followed_by_text {
            let run_start_offset = lines[run_start].start;
            while block_cursor < doc.blocks.len() {
                let block = &doc.blocks[block_cursor];
                if block.source.end > run_start_offset {
                    break;
                }
                after_quote_best = match after_quote_best {
                    Some(best) if best.source.end > block.source.end => Some(best),
                    _ => Some(block),
                };
                block_cursor += 1;
            }
            let after_quote = after_quote_best
                .map(|block| matches!(block.kind, BlockKind::Quote))
                .unwrap_or(false);
            let run_end_offset = lines[index].start;
            let before_quote = doc.blocks[block_cursor.min(doc.blocks.len())..]
                .iter()
                .find(|block| block.source.start >= run_end_offset)
                .map(|block| matches!(block.kind, BlockKind::Quote))
                .unwrap_or(false);
            if after_quote && !before_quote {
                visible_count = visible_count.max(1);
            }
        }
        // Visible empty paragraphs fall on the second, fourth, ... line of a run of blank lines:
        // the first blank line is only the separator of the previous paragraph, and the second
        // blank line after the pair is the start of the new paragraph. If the run has fewer than
        // two lines (for example an empty paragraph added after leaving a quote), fall back to the
        // original trailing line so there is still a landing spot.
        let mut visible_lines = vec![false; count];
        for index_in_visible in 0..visible_count {
            let line_index =
                (2 * index_in_visible + 1).min(count - visible_count + index_in_visible);
            visible_lines[line_index] = true;
        }
        for (line_index, line) in lines[run_start..index].iter().enumerate() {
            result.push(BlankLine {
                offset: line.start,
                end: line.end,
                visible: visible_lines[line_index],
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn classification_never_panics_on_mixed_sources() {
        let tokens = [
            "a", "中", " ", "  ", "\n", "\r\n", "\n\n", "> ", "- ", "# ", "`", "```", "**", "\\",
            "1. ", "[x](y)", "---", "\t", "段落", "d      ",
        ];
        let mut state = 0x9E3779B97F4A7C15u64;
        for _ in 0..4000 {
            let mut source = String::new();
            for _ in 0..12 {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                source.push_str(tokens[(state >> 33) as usize % tokens.len()]);
            }
            let doc = parse(&source);
            let lines = DocumentLines::new(&doc, &source);
            for block in &doc.blocks {
                let _ = lines.paragraph_continuation(block);
                let _ = lines.trailing_source_lines(block, &source);
            }
            let _ = lines.blanks();
            let _ = lines.lines();
        }
    }

    #[test]
    fn trailing_hard_break_needs_a_dedicated_blank_line() {
        let source = "段落5\n\nd      \n\n段落6";
        let doc = parse(source);
        let lines = DocumentLines::new(&doc, source);
        let d_block = &doc.blocks[1];
        assert_eq!(lines.paragraph_continuation(d_block), None);
        assert_eq!(lines.blanks().len(), 2);
        assert!(lines.blanks().iter().all(|blank| !blank.visible));

        let source = "段落6  \n\n\n段落7";
        let doc = parse(source);
        let lines = DocumentLines::new(&doc, source);
        let block = &doc.blocks[0];
        assert_eq!(lines.paragraph_continuation(block), Some("段落6  \n".len()));
        assert_eq!(lines.blanks().len(), 1);
        assert!(!lines.blanks()[0].visible);
    }
}
