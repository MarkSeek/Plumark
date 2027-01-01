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
        return localized_parse(previous_source, previous_doc, source);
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

/// Maximum lines to walk from an edit before giving up on finding a safe block boundary.
const BOUNDARY_SCAN_LIMIT: usize = 128;
/// Maximum size of the changed middle region for localized incremental parsing.
const LOCALIZED_EDIT_LIMIT: usize = 4096;

/// Whether all block constructs in `source` are local to blank-line-separated regions.
///
/// Fenced code, HTML blocks, math blocks, link reference definitions, and footnotes
/// can affect parsing outside their own region, so those documents still use a full parse.
pub fn block_local_safe(source: &str) -> bool {
    !source.contains("```")
        && !source.contains("~~~")
        && !source.contains("[^")
        && !source.contains("]:")
        && !source.contains("$$")
        && !source.contains('<')
}

fn common_prefix(a: &str, b: &str) -> usize {
    let mut offset = 0;
    while offset < a.len() && offset < b.len() && a.as_bytes()[offset] == b.as_bytes()[offset] {
        offset += 1;
    }
    // Distinct multi-byte characters can share leading bytes; never split a character.
    while offset > 0 && !(a.is_char_boundary(offset) && b.is_char_boundary(offset)) {
        offset -= 1;
    }
    offset
}

fn common_suffix(a: &str, b: &str, prefix: usize) -> usize {
    let mut count = 0;
    let mut left = a[prefix..].bytes().rev();
    let mut right = b[prefix..].bytes().rev();
    while let (Some(x), Some(y)) = (left.next(), right.next()) {
        if x != y {
            break;
        }
        count += 1;
    }
    while count > 0
        && (!a.is_char_boundary(a.len() - count) || !b.is_char_boundary(b.len() - count))
    {
        count -= 1;
    }
    count
}

fn line_start_before(source: &str, offset: usize) -> usize {
    if offset == 0 {
        return 0;
    }
    let mut cursor = offset - 1;
    if source.as_bytes()[cursor] == b'\n' {
        if cursor == 0 {
            return 0;
        }
        cursor -= 1;
    }
    while cursor > 0 && source.as_bytes()[cursor] != b'\n' {
        cursor -= 1;
    }
    if source.as_bytes()[cursor] == b'\n' {
        cursor + 1
    } else {
        0
    }
}

fn line_at(source: &str, offset: usize) -> &str {
    let end = source[offset..]
        .find('\n')
        .map_or(source.len(), |index| offset + index);
    source[offset..end].trim_end_matches('\r')
}

fn next_line_start(source: &str, offset: usize) -> Option<usize> {
    if offset >= source.len() {
        return None;
    }
    let line = line_at(source, offset);
    let mut next = offset + line.len();
    if source.as_bytes().get(next) == Some(&b'\n') {
        next += 1;
    }
    (next > offset).then_some(next)
}

fn ordered_list_marker(line: &str) -> bool {
    let mut bytes = line.bytes();
    let digits = bytes
        .by_ref()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    digits > 0 && matches!(bytes.next(), Some(b'.' | b')')) && matches!(bytes.next(), Some(b' '))
}

/// Whether a line can continue a multi-line block construct (list, quote, fence, HTML, math, indented code).
fn block_continuation_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    indent >= 4
        || trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
        || trimmed.starts_with('>')
        || trimmed.starts_with('<')
        || trimmed.starts_with("```")
        || trimmed.starts_with("~~~")
        || trimmed.starts_with("$$")
        || ordered_list_marker(trimmed)
}

/// Whether `offset` (a line start) separates two independent top-level blocks.
fn safe_boundary(source: &str, offset: usize) -> bool {
    if offset == 0 || offset == source.len() {
        return true;
    }
    if !source.is_char_boundary(offset) || !line_at(source, offset).trim().is_empty() {
        return false;
    }
    let mut before = line_start_before(source, offset);
    while before > 0 {
        let prev = line_start_before(source, before);
        if !line_at(source, prev).trim().is_empty() {
            if block_continuation_line(line_at(source, prev)) {
                return false;
            }
            break;
        }
        before = prev;
    }
    let mut after = offset;
    while let Some(next) = next_line_start(source, after) {
        after = next;
        let text = line_at(source, after);
        if !text.trim().is_empty() {
            return !block_continuation_line(text);
        }
    }
    true
}

fn boundary_before(source: &str, offset: usize) -> Option<usize> {
    let mut cursor = line_start_before(source, offset);
    for _ in 0..BOUNDARY_SCAN_LIMIT {
        if safe_boundary(source, cursor) {
            return Some(cursor);
        }
        if cursor == 0 {
            break;
        }
        cursor = line_start_before(source, cursor);
    }
    None
}

fn line_start_containing(source: &str, offset: usize) -> usize {
    if offset == 0 || source.is_empty() {
        return 0;
    }
    let mut cursor = offset.min(source.len() - 1);
    while cursor > 0 && source.as_bytes()[cursor] != b'\n' {
        cursor -= 1;
    }
    if source.as_bytes()[cursor] == b'\n' {
        cursor + 1
    } else {
        0
    }
}

fn boundary_after(source: &str, offset: usize) -> Option<usize> {
    let mut cursor = line_start_containing(source, offset);
    for _ in 0..BOUNDARY_SCAN_LIMIT {
        if safe_boundary(source, cursor) {
            return Some(cursor);
        }
        cursor = next_line_start(source, cursor)?;
    }
    None
}

fn max_quote_group(blocks: &[RenderBlock]) -> usize {
    blocks
        .iter()
        .map(|block| block.quote_groups.last().copied().unwrap_or(0))
        .max()
        .unwrap_or(0)
}

fn shift_quote_groups(blocks: &mut [RenderBlock], shift: usize) {
    if shift == 0 {
        return;
    }
    for block in blocks {
        for group in &mut block.quote_groups {
            *group += shift;
        }
    }
}

/// Safe top-level block boundaries around a localized edit, shared by incremental
/// parsing and layout so both reuse the same prefix and suffix.
#[derive(Debug, Clone, Copy)]
pub struct LocalizedEdit {
    pub old_prefix_end: usize,
    pub old_suffix_start: usize,
    pub new_prefix_end: usize,
    pub new_suffix_start: usize,
}

/// Find safe top-level block boundaries around a localized edit.
pub fn localized_edit_boundaries(previous_source: &str, source: &str) -> Option<LocalizedEdit> {
    if !block_local_safe(previous_source) || !block_local_safe(source) {
        return None;
    }
    let prefix = common_prefix(previous_source, source);
    let suffix = common_suffix(previous_source, source, prefix);
    let old_edit_start = prefix;
    let old_edit_end = previous_source.len().saturating_sub(suffix);
    if old_edit_end < old_edit_start {
        return None;
    }
    let changed = (old_edit_end - old_edit_start).max(source.len().saturating_sub(prefix + suffix));
    if changed > LOCALIZED_EDIT_LIMIT {
        return None;
    }
    let delta = source.len() as isize - previous_source.len() as isize;
    let old_prefix_end = boundary_before(previous_source, old_edit_start)?;
    let old_suffix_start = boundary_after(previous_source, old_edit_end)?;
    let new_prefix_end = old_prefix_end;
    let shifted_suffix = old_suffix_start as isize + delta;
    if shifted_suffix < 0 {
        return None;
    }
    let new_suffix_start = shifted_suffix as usize;
    // Shifting a previous source boundary by the byte delta can land inside a multi-byte
    // character when the changed bytes have a different width than the replaced ones;
    // reject such shifts instead of slicing at an invalid boundary.
    if old_prefix_end > old_suffix_start
        || new_prefix_end > new_suffix_start
        || new_suffix_start > source.len()
        || !previous_source.is_char_boundary(old_prefix_end)
        || !previous_source.is_char_boundary(old_suffix_start)
        || !source.is_char_boundary(new_prefix_end)
        || !source.is_char_boundary(new_suffix_start)
    {
        return None;
    }
    if source[..new_prefix_end] != previous_source[..old_prefix_end]
        || source[new_suffix_start..] != previous_source[old_suffix_start..]
    {
        return None;
    }
    Some(LocalizedEdit {
        old_prefix_end,
        old_suffix_start,
        new_prefix_end,
        new_suffix_start,
    })
}

struct LocalizedPlan {
    new_prefix_end: usize,
    new_suffix_start: usize,
    prefix_blocks: usize,
    suffix_blocks: usize,
    base_groups: usize,
    old_mid_groups: usize,
    delta: isize,
}

fn localized_plan(
    previous_source: &str,
    previous_doc: &RenderDoc,
    source: &str,
) -> Option<LocalizedPlan> {
    let bounds = localized_edit_boundaries(previous_source, source)?;
    let old_prefix_end = bounds.old_prefix_end;
    let old_suffix_start = bounds.old_suffix_start;
    let new_prefix_end = bounds.new_prefix_end;
    let new_suffix_start = bounds.new_suffix_start;
    let delta = source.len() as isize - previous_source.len() as isize;
    let prefix_blocks = previous_doc
        .blocks
        .iter()
        .take_while(|block| block.source.start < old_prefix_end)
        .count();
    let suffix_blocks = if old_suffix_start >= previous_source.len() {
        previous_doc.blocks.len()
    } else {
        prefix_blocks
            + previous_doc.blocks[prefix_blocks..]
                .iter()
                .position(|block| block.source.start >= old_suffix_start)?
    };
    if prefix_blocks > 0 && previous_doc.blocks[prefix_blocks - 1].source.end > old_prefix_end {
        return None;
    }
    let base_groups = max_quote_group(&previous_doc.blocks[..prefix_blocks]);
    let old_mid_groups = max_quote_group(&previous_doc.blocks[prefix_blocks..suffix_blocks])
        .saturating_sub(base_groups);
    Some(LocalizedPlan {
        new_prefix_end,
        new_suffix_start,
        prefix_blocks,
        suffix_blocks,
        base_groups,
        old_mid_groups,
        delta,
    })
}

/// Replace the old middle blocks in place with the re-parsed middle of `source`.
fn apply_localized(plan: &LocalizedPlan, blocks: &mut Vec<RenderBlock>, source: &str) -> bool {
    let mut middle_doc = parse(&source[plan.new_prefix_end..plan.new_suffix_start]);
    if max_quote_group(&middle_doc.blocks) != plan.old_mid_groups {
        return false;
    }
    shift_quote_groups(&mut middle_doc.blocks, plan.base_groups);
    rebase_blocks(&mut middle_doc.blocks, plan.new_prefix_end as isize);
    rebase_blocks(&mut blocks[plan.suffix_blocks..], plan.delta);
    let tail = blocks.split_off(plan.suffix_blocks);
    blocks.truncate(plan.prefix_blocks);
    blocks.extend(middle_doc.blocks);
    blocks.extend(tail);
    true
}

/// Incrementally re-parse a localized edit inside a document with lists, tables, or quotes.
fn localized_parse(
    previous_source: &str,
    previous_doc: &RenderDoc,
    source: &str,
) -> Option<RenderDoc> {
    let plan = localized_plan(previous_source, previous_doc, source)?;
    let mut doc = previous_doc.clone();
    if !apply_localized(&plan, &mut doc.blocks, source) {
        return None;
    }
    doc.footnotes.clear();
    Some(doc)
}

/// Incrementally re-parse using ownership of the previous document, avoiding suffix clones.
pub(crate) fn incremental_parse_owned(
    previous_source: &str,
    mut previous_doc: RenderDoc,
    source: &str,
) -> RenderDoc {
    if let Some(plan) = localized_plan(previous_source, &previous_doc, source) {
        if apply_localized(&plan, &mut previous_doc.blocks, source) {
            previous_doc.footnotes.clear();
            return previous_doc;
        }
    }
    parse(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_parity(before: &str, after: &str) {
        let expected = parse(after);
        let previous = parse(before);
        let actual = incremental_parse(before, &previous, after)
            .unwrap_or_else(|| panic!("incremental parse should be eligible for {after:?}"));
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

    #[test]
    fn multibyte_edits_never_slice_inside_a_character() {
        // Distinct CJK characters can share leading UTF-8 bytes.
        assert_eq!(common_prefix("中", "串"), 0);
        // Appending an ASCII digit after a multi-byte character previously shifted the suffix
        // boundary into the middle of that character.
        for (before, after) in [
            ("段落", "段落1"),
            ("中", "串"),
            ("中文", "中文a"),
            ("段落\n\n第二段", "段落\n\n第二段1"),
        ] {
            let _ = localized_edit_boundaries(before, after);
            let owned = incremental_parse_owned(before, parse(before), after);
            assert_eq!(
                owned.blocks.len(),
                parse(after).blocks.len(),
                "{before:?} -> {after:?}"
            );
        }
        let base = "# 标题\n\n中文段落\n\n结尾\n";
        let after = base.replace("中文段落", "中文段落1");
        assert_parity(base, &after);
    }

    #[test]
    fn localized_parse_matches_full_parse_with_lists_tables_and_quotes() {
        let base = concat!(
            "# Heading\n\n",
            "Intro paragraph with **bold** and `code`.\n\n",
            "- first item\n- second item\n- third item\n\n",
            "| Path | Purpose |\n| --- | --- |\n| `a.md` | Index |\n| `b.md` | Notes |\n\n",
            "1. Step one\n2. Step two\n3. Step three\n\n",
            "> Tip: keep notes short.\n\n",
            "## Next\n\n",
            "Closing paragraph with [a link](https://example.com).\n",
        );
        let edits = [
            base.replacen("Intro paragraph", "Updated intro paragraph", 1),
            base.replacen("second item", "second edited item", 1),
            base.replacen("`a.md`", "`c.md`", 1),
            base.replacen("Step two", "Step two!", 1),
            base.replacen("keep notes short", "keep notes organized", 1),
            base.replacen("Closing paragraph", "Final paragraph", 1),
            format!("{base}\n\nAppended paragraph.\n"),
            base.replacen("- third item", "- third item\n- fourth item", 1),
        ];
        for after in edits {
            assert_parity(base, &after);
            let previous = parse(base);
            let owned = incremental_parse_owned(base, previous, &after);
            assert_eq!(owned.blocks.len(), parse(&after).blocks.len());
        }
    }

    #[test]
    fn block_local_safe_accepts_lists_tables_and_quotes_but_rejects_global_state() {
        assert!(block_local_safe(
            "- item\n\n> quote\n\n| a | b |\n|---|---|\n| 1 | 2 |"
        ));
        assert!(!block_local_safe("```rust\nfn main() {}\n```"));
        assert!(!block_local_safe("[ref]: https://example.com\n\n[ref]"));
        assert!(!block_local_safe("[^1] and [^1]: note"));
        assert!(!block_local_safe(
            "<details><summary>x</summary>y</details>"
        ));
        assert!(!block_local_safe("$$x + y$$"));
    }
}
