//! Conservative segment-level incremental Markdown parsing.
//!
//! Many edits touch a single paragraph or heading in an otherwise unchanged
//! document. When the source contains only constructs whose rendering is local
//! to a blank-line-separated segment, unchanged prefix and suffix segments can
//! reuse their already-parsed `RenderBlock`s; only the changed middle is parsed.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use crate::model::{BlockContent, InlineSpan, RenderBlock, RenderDoc};
use crate::parser::parse;

/// Byte range and content hash of one blank-line-separated source segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Segment {
    start: usize,
    end: usize,
    hash: u64,
}

/// Split `source` into blank-line-separated segments with content hashes.
fn segments(source: &str) -> Vec<Segment> {
    let mut result = Vec::new();
    let mut start = 0usize;
    let mut in_blank = false;
    for (offset, line) in source.split_inclusive('\n').scan(0usize, |pos, line| {
        let current = *pos;
        *pos += line.len();
        Some((current, line))
    }) {
        let blank = line.trim().is_empty();
        if blank && !in_blank {
            result.push(make_segment(source, start, offset));
            in_blank = true;
        } else if !blank {
            if in_blank {
                start = offset;
            }
            in_blank = false;
        }
    }
    if start < source.len() || result.is_empty() {
        result.push(make_segment(source, start, source.len()));
    }
    result
}

fn make_segment(source: &str, start: usize, end: usize) -> Segment {
    let mut hasher = DefaultHasher::new();
    source[start..end].hash(&mut hasher);
    Segment {
        start,
        end,
        hash: hasher.finish(),
    }
}

/// Whether incremental parsing can safely reuse unchanged segments.
///
/// Constructs with cross-segment, document-wide, or nesting-sensitive state
/// (blockquote groups, footnotes, reference definitions, tables, code fences,
/// HTML details, lists, and setext headings) fall back to a full parse.
pub fn incremental_safe(source: &str) -> bool {
    if source.is_empty() {
        return true;
    }
    for marker in ["```", "~~~", "[^", "]:", "<", ">", "|", "$", "=="] {
        if source.contains(marker) {
            return false;
        }
    }
    !source.split_inclusive('\n').any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("- ")
            || trimmed.starts_with("* ")
            || trimmed.starts_with("+ ")
            || trimmed.starts_with("---")
            || trimmed.starts_with("***")
            || trimmed.starts_with("___")
            || (trimmed
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_digit())
                && trimmed[1..].starts_with(". "))
    })
}

/// Rebase every source byte range inside `blocks` by `shift`.
fn rebase_blocks(blocks: &mut [RenderBlock], shift: isize) {
    if shift == 0 {
        return;
    }
    for block in blocks {
        block.source = shift_range(block.source.clone(), shift);
        if let Some(details) = &mut block.details_start {
            *details = shift_value(*details, shift);
        }
        if let Some(marker) = &mut block.footnote_definition {
            marker.marker = shift_range(marker.marker.clone(), shift);
        }
        match &mut block.content {
            BlockContent::Inlines(spans) => rebase_spans(spans, shift),
            BlockContent::Table {
                header,
                header_sources,
                rows,
                row_sources,
            } => {
                for cell in header.iter_mut().chain(rows.iter_mut()) {
                    for spans in cell {
                        rebase_spans(spans, shift);
                    }
                }
                for ranges in header_sources.iter_mut().chain(row_sources.iter_mut()) {
                    for range in ranges {
                        *range = shift_range(range.clone(), shift);
                    }
                }
            }
            BlockContent::Code { .. }
            | BlockContent::Image { .. }
            | BlockContent::Math { .. }
            | BlockContent::Empty => {}
        }
    }
}

fn rebase_spans(spans: &mut [InlineSpan], shift: isize) {
    for span in spans {
        span.source = shift_range(span.source.clone(), shift);
        if let Some(target) = &mut span.style.footnote_target {
            *target = shift_value(*target, shift);
        }
    }
}

fn shift_value(value: usize, shift: isize) -> usize {
    (value as isize + shift).max(0) as usize
}

fn shift_range(range: Range<usize>, shift: isize) -> Range<usize> {
    shift_value(range.start, shift)..shift_value(range.end, shift)
}

/// Incrementally parse `source` using the previous parse result as a template.
///
/// Returns `None` when the document is not eligible for incremental parsing or
/// when too little of the source is unchanged to justify reusing blocks.
pub(crate) fn incremental_parse(
    previous_source: &str,
    previous_doc: &RenderDoc,
    source: &str,
) -> Option<RenderDoc> {
    if !incremental_safe(source) || !incremental_safe(previous_source) {
        return None;
    }
    let old_segments = segments(previous_source);
    let new_segments = segments(source);
    if old_segments.len() < 2 || new_segments.len() < 2 {
        return None;
    }
    let mut prefix = 0usize;
    while prefix < old_segments.len()
        && prefix < new_segments.len()
        && old_segments[prefix].hash == new_segments[prefix].hash
    {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < old_segments.len() - prefix
        && suffix < new_segments.len() - prefix
        && old_segments[old_segments.len() - 1 - suffix].hash
            == new_segments[new_segments.len() - 1 - suffix].hash
    {
        suffix += 1;
    }
    // Require a meaningful unchanged prefix/suffix to make the extra bookkeeping worthwhile.
    if prefix + suffix < 2 || prefix + suffix < old_segments.len().min(new_segments.len()) / 2 {
        return None;
    }
    let old_prefix_end = prefix
        .checked_sub(1)
        .map_or(0, |index| old_segments[index].end);
    let new_prefix_end = prefix
        .checked_sub(1)
        .map_or(0, |index| new_segments[index].end);
    let old_suffix_start = suffix
        .checked_sub(1)
        .map_or(previous_source.len(), |index| {
            old_segments[old_segments.len() - 1 - index].start
        });
    let new_suffix_start = suffix.checked_sub(1).map_or(source.len(), |index| {
        new_segments[new_segments.len() - 1 - index].start
    });
    if old_prefix_end > old_suffix_start || new_prefix_end > new_suffix_start {
        return None;
    }

    // Prefix blocks are byte-identical; suffix blocks need only a constant shift.
    let prefix_blocks = previous_doc
        .blocks
        .iter()
        .take_while(|block| block.source.end <= old_prefix_end)
        .count();
    let suffix_blocks = previous_doc
        .blocks
        .iter()
        .position(|block| block.source.start >= old_suffix_start)
        .unwrap_or(previous_doc.blocks.len());
    if prefix_blocks > suffix_blocks {
        return None;
    }

    let mut blocks = previous_doc.blocks[..prefix_blocks].to_vec();
    let middle = &source[new_prefix_end..new_suffix_start];
    let mut middle_doc = parse(middle);
    rebase_blocks(&mut middle_doc.blocks, new_prefix_end as isize);
    blocks.extend(middle_doc.blocks);
    let mut tail = previous_doc.blocks[suffix_blocks..].to_vec();
    rebase_blocks(
        &mut tail,
        new_suffix_start as isize - old_suffix_start as isize,
    );
    blocks.extend(tail);

    Some(RenderDoc {
        blocks,
        footnotes: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_parity(before: &str, after: &str) {
        let expected = parse(after);
        let previous = parse(before);
        let actual = incremental_parse(before, &previous, after)
            .expect("incremental parse should be eligible");
        assert_eq!(
            actual.blocks.len(),
            expected.blocks.len(),
            "block count mismatch for {after:?}"
        );
        for (index, (left, right)) in actual.blocks.iter().zip(expected.blocks.iter()).enumerate() {
            assert_eq!(
                left.source, right.source,
                "source mismatch at block {index} for {after:?}"
            );
            assert_eq!(
                left.kind, right.kind,
                "kind mismatch at block {index} for {after:?}"
            );
            assert_eq!(
                left.quote_depth, right.quote_depth,
                "quote_depth mismatch at block {index}"
            );
            assert_eq!(
                left.quote_groups, right.quote_groups,
                "quote_groups mismatch at block {index}"
            );
            assert_eq!(
                left.details_start, right.details_start,
                "details_start mismatch at block {index}"
            );
            assert_eq!(
                left.details_summary, right.details_summary,
                "details_summary mismatch at block {index}"
            );
            match (&left.content, &right.content) {
                (BlockContent::Inlines(a), BlockContent::Inlines(b)) => {
                    assert_eq!(a.len(), b.len(), "span count mismatch at block {index}");
                    for (x, y) in a.iter().zip(b.iter()) {
                        assert_eq!(x.text, y.text, "span text mismatch at block {index}");
                        assert_eq!(x.source, y.source, "span source mismatch at block {index}");
                        assert_eq!(x.style, y.style, "span style mismatch at block {index}");
                    }
                }
                (a, b) => assert_eq!(
                    std::mem::discriminant(a),
                    std::mem::discriminant(b),
                    "content mismatch at block {index}"
                ),
            }
        }
    }

    #[test]
    fn incremental_parse_matches_full_parse_for_single_paragraph_edits() {
        let base = "# Title\n\nFirst paragraph with **bold** text.\n\nSecond paragraph with [a link](https://example.com).\n\n# End\n\nFinal paragraph.\n";
        assert_parity(base, &base.replace("First paragraph", "Updated paragraph"));
        assert_parity(
            base,
            &base.replace(
                "Second paragraph",
                "Longer second paragraph with extra words",
            ),
        );
        assert_parity(base, &format!("{base}\n\nAppended paragraph.\n"));
        assert_parity(
            base,
            "# New title\n\nFirst paragraph with **bold** text.\n\nSecond paragraph with [a link](https://example.com).\n\n# End\n\nFinal paragraph.\n",
        );
        // Deleting a whole segment and inserting UTF-8 text in another segment.
        let shortened = base.replace(
            "\n\nSecond paragraph with [a link](https://example.com).",
            "",
        );
        assert_parity(base, &shortened);
        assert_parity(base, &base.replace("Final paragraph", "日本語の段落 🎉"));
        // Two adjacent changed segments inside a larger unchanged document.
        assert_parity(
            base,
            &base
                .replace(
                    "First paragraph with **bold** text.",
                    "Rewritten first.\n\nInserted middle.",
                )
                .replace(
                    "Second paragraph with [a link](https://example.com).",
                    "Rewritten second.",
                ),
        );
    }

    #[test]
    fn blocks_have_non_overlapping_sources_for_simple_documents() {
        let source = "# Title\n\nFirst paragraph.\n\nSecond paragraph.\n";
        let doc = parse(source);
        for pair in doc.blocks.windows(2) {
            assert!(
                pair[0].source.end < pair[1].source.start,
                "overlapping block sources: {:?} then {:?}",
                pair[0].source,
                pair[1].source
            );
        }
    }

    #[test]
    fn incremental_parse_rejects_globally_sensitive_sources() {
        assert!(!incremental_safe("- item\n\ntext"));
        assert!(!incremental_safe("> quote\n\ntext"));
        assert!(!incremental_safe("```rust\nfn main() {}\n```\n\ntext"));
        assert!(!incremental_safe("[^1]\n\n[^1]: def"));
        assert!(!incremental_safe("| a | b |\n|---|---|\n| 1 | 2 |"));
        assert!(!incremental_safe(
            "<details><summary>x</summary>y</details>"
        ));
    }
}
