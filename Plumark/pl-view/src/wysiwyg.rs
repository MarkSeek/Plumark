//! WYSIWYG layout: arrange the render model into a table of drawable, hittable spans.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use pl_highlight::{colors_for_line, highlight};
use pl_markdown::{
    offset::locate_text, BlankLine, BlockContent, BlockKind, DocumentLines, FootnoteRole,
    InlineSpan, MarkdownCache, RenderBlock, RenderDoc, SpanStyle,
};
use pl_math::MathLayout;
use rr_core::{Color, RectI};
use rr_frame::{Frame, BOLD_WEIGHT};
use rr_image::RgbaImage;
use rr_text::TextMeasurer;
use rr_widget::{
    caret_bounds, caret_with_ime, paint_highlight_spans, HighlightRange, HighlightSpan,
};

/// Visual kind of a block, used when drawing backgrounds and borders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockVisual {
    Text,
    Code,
    /// A successfully rendered Mermaid diagram block.
    Diagram,
    /// A successfully parsed embedded infinite-canvas code block.
    Canvas,
    Quote,
    Table,
    Image,
    Rule,
}

/// A positioned run of inline text; consecutive characters are merged into one text draw command.
#[derive(Debug, Clone)]
pub struct LaidSpan {
    pub x: i32,
    pub baseline: i32,
    pub width: f32,
    pub font_size: f32,
    pub source: Range<usize>,
    pub text: String,
    pub style: SpanStyle,
    /// Code blocks are colored by syntax token; other text uses the default color from `style`.
    pub color: Option<Color>,
    pub chars: Vec<LaidChar>,
    /// Pre-laid-out glyphs for a math formula; `None` for ordinary text.
    pub math: Option<MathLayout>,
    /// Code-block language lines are kept for caret mapping but drawn by the language selector instead.
    pub hidden: bool,
}

/// Relative position of a single character within a span, used for hit testing and caret placement.
#[derive(Debug, Clone)]
pub struct LaidChar {
    pub x: f32,
    pub width: f32,
    pub source: Range<usize>,
}

/// Position of a blockquote bar and the quote container it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaidQuoteBar {
    pub x: i32,
    pub group: usize,
}

/// Positioned geometry of a task-list checkbox.
#[derive(Debug, Clone, Copy)]
pub struct LaidCheckbox {
    pub rect: RectI,
    pub checked: bool,
    /// Byte offset of the corresponding task line in the source, used for click-to-toggle.
    pub source: usize,
}

/// Draw position and font size of the caret at a given source offset.
#[derive(Debug, Clone, Copy)]
pub struct CaretPoint {
    pub x: i32,
    pub baseline: i32,
    pub font_size: f32,
}

/// Caret bounds relative to the baseline, scaled by font size to fit headings and inline formatting.
#[derive(Debug, Clone, Copy)]
struct CaretBounds {
    top: i32,
    bottom: i32,
}

impl CaretBounds {
    fn new(font_size: f32) -> Self {
        let (top, bottom) = caret_bounds(font_size, 0.92, 0.16);
        Self { top, bottom }
    }

    /// Vertical band shared by the caret and the text background (selection and search highlights):
    /// the glyph ink bounds padded symmetrically by `SELECTION_PADDING_Y`.
    fn text_band(font_size: f32) -> Self {
        let ink = Self::new(font_size);
        let pad = pl_theme::SELECTION_PADDING_Y;
        Self {
            top: ink.top - pad,
            bottom: ink.bottom + pad,
        }
    }

    fn height(self) -> i32 {
        self.bottom - self.top
    }
}

/// Hit region of a table cell and its corresponding source range.
#[derive(Debug, Clone)]
pub struct LaidTableCell {
    pub rect: RectI,
    pub source: Range<usize>,
}

/// A positioned render block.
#[derive(Debug, Clone)]
pub struct LaidBlock {
    pub y: i32,
    pub height: i32,
    pub x: i32,
    pub width: i32,
    pub visual: BlockVisual,
    /// Column and row boundaries of a table (relative to the block's top-left corner); empty for non-table blocks.
    pub grid: Vec<i32>,
    pub row_lines: Vec<i32>,
    /// Geometry and source ranges of table cells; empty for non-table blocks.
    pub cells: Vec<LaidTableCell>,
    /// Bitmap of a successfully loaded image block, scaled proportionally to the available width when drawn.
    pub image: Option<Arc<RgbaImage>>,
    /// Layout result of a successfully rendered Mermaid diagram block; `None` for other blocks.
    pub mermaid: Option<Arc<pl_mermaid::MermaidLayout>>,
    /// Layout result of an embedded `canvas` code block; `None` for other blocks.
    pub canvas: Option<Arc<pl_canvas::CanvasPreview>>,
    /// Blockquote bars, from outermost to innermost; empty for non-quote blocks.
    pub quote_bars: Vec<LaidQuoteBar>,
    pub source: Range<usize>,
    /// Source offset of the owning `<details>`, used for fold-toggle hits and grouping.
    pub details_start: Option<usize>,
    /// Whether this block is a `<details>` summary line and should draw the expand/collapse triangle.
    pub details_summary: bool,
    /// Whether the region owning this summary is currently collapsed.
    pub details_collapsed: bool,
}

/// A visual blank line with only a zero-width anchor, used to map clicks to that line's source offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmptyLineHit {
    pub y: i32,
    pub height: i32,
    pub offset: usize,
}

/// Clickable region of a footnote reference or definition label, with its jump target.
#[derive(Debug, Clone, Copy)]
pub struct FootnoteHit {
    pub rect: RectI,
    pub target: usize,
    pub role: FootnoteRole,
}

/// Result of one layout pass, reused by drawing and hit testing.
#[derive(Debug, Clone, Default)]
pub struct DocLayout {
    pub spans: Vec<LaidSpan>,
    pub checkboxes: Vec<LaidCheckbox>,
    pub blocks: Vec<LaidBlock>,
    pub empty_line_hits: Vec<EmptyLineHit>,
    pub footnote_hits: Vec<FootnoteHit>,
    /// Caret position of the visual-only pending hard-break line, overriding character-end mapping at the same offset.
    pub pending_caret: Option<(usize, CaretPoint)>,
    pub height: i32,
    /// Unscrolled y coordinate immediately after the last laid-out line, used for incremental layout composition.
    pub(crate) y_end: i32,
}

/// Chat messages also reuse this cache; its capacity must hold several replies to avoid re-laying out every frame.
const LAYOUT_CACHE_LIMIT: usize = 32;
/// Padding between the body baseline and the bottom of a visual line, leaving room for descenders of enlarged glyphs.
pub(crate) const TEXT_BASELINE_INSET: i32 = 6;
/// Indentation between a list bullet and the body text.
const LIST_INDENT: i32 = 24;
/// Indentation of a `<details>` region relative to the body text, leaving room on the left for the expand triangle.
const DETAILS_INDENT: i32 = 18;
/// Bullet characters for each unordered-list level, reused cyclically beyond the number of levels.
const UNORDERED_MARKERS: [&str; 3] = ["•", "◦", "▪"];
/// Indentation and bar spacing for each blockquote level.
const QUOTE_INDENT: i32 = 14;
/// Padding of the first and last quote bars relative to the block boundary, used to separate quotes from different paragraphs.
const QUOTE_BAR_INSET: i32 = 4;
/// Side length of a task checkbox.
const TASK_BOX_SIZE: i32 = 16;
/// Line height of code blocks and tables, scaled up together with the body font size.
const CODE_LINE_HEIGHT: i32 = 26;
const TABLE_ROW_HEIGHT: i32 = 30;
const TABLE_CELL_PADDING: i32 = 5;
const TABLE_BOTTOM_GAP: i32 = 12;
/// Maximum height of an image preview; larger images are scaled down proportionally.
const IMAGE_MAX_HEIGHT: i32 = 320;
/// Inner padding around a rendered Mermaid diagram inside its block box.
const DIAGRAM_PADDING: i32 = 10;
/// Font size of a level-one heading.
const HEADING_1_FONT_SIZE: f32 = 30.0;

/// Diagram colors assembled from the dark-palette theme tokens; the light theme is
/// produced later by `pl_theme::resolve_color` when commands are converted.
fn mermaid_theme() -> pl_mermaid::MermaidTheme {
    pl_mermaid::MermaidTheme {
        node_fill: pl_theme::ELEVATED,
        node_stroke: pl_theme::BORDER,
        text: pl_theme::TEXT,
        line: pl_theme::QUOTE,
        accent: pl_theme::ACCENT,
        band: pl_theme::CODE_BLOCK_BG,
    }
}

/// Layout coordinates are always generated in an unscrolled state; scrolling only translates during drawing and hit testing, avoiding a full re-layout on every scroll step.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LayoutKey {
    doc_index: usize,
    revision: u64,
    details_revision: u64,
    rect: RectI,
    image_dirs: Vec<PathBuf>,
    allow_remote: bool,
    pending_hard_break: Option<usize>,
}

/// Minimal per-block metadata retained by the layout cache so the Markdown parse
/// cache can exclusively own and update its `RenderDoc` on incremental edits.
#[derive(Debug, Clone)]
struct BlockMeta {
    source: Range<usize>,
    quote_groups: Vec<usize>,
}

#[derive(Debug, Clone)]
struct LayoutEntry {
    key: LayoutKey,
    source: String,
    block_meta: Rc<Vec<BlockMeta>>,
    layout: Rc<DocLayout>,
}

impl LayoutEntry {
    /// Whether another layout key shares the same width, images, and collapsed state,
    /// so its layout can be used as an incremental base.
    fn compatible_with(&self, key: &LayoutKey) -> bool {
        self.key.doc_index == key.doc_index
            && self.key.rect == key.rect
            && self.key.image_dirs == key.image_dirs
            && self.key.allow_remote == key.allow_remote
            && self.key.details_revision == key.details_revision
            && self.key.pending_hard_break.is_none()
            && key.pending_hard_break.is_none()
    }
}

/// Cache layout results by document version, rectangle, and scroll position, avoiding repeated text measurement during drag selection.
#[derive(Debug, Default)]
pub struct LayoutCache {
    entries: RefCell<Vec<LayoutEntry>>,
}

impl LayoutCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&self) {
        self.entries.borrow_mut().clear();
    }

    /// Get the unscrolled layout; on a cache miss, lay out once with the current document version.
    pub fn get_or_layout(
        &self,
        doc_index: usize,
        revision: u64,
        source: &str,
        rect: RectI,
        markdown: &MarkdownCache,
        measurer: &mut dyn TextMeasurer,
    ) -> Rc<DocLayout> {
        self.get_or_layout_with_images(
            doc_index,
            revision,
            source,
            rect,
            markdown,
            measurer,
            &[],
            true,
            None,
        )
    }

    /// Same as `get_or_layout`, but resolves relative Markdown image paths against the given directory.
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_layout_with_images(
        &self,
        doc_index: usize,
        revision: u64,
        source: &str,
        rect: RectI,
        markdown: &MarkdownCache,
        measurer: &mut dyn TextMeasurer,
        image_dirs: &[PathBuf],
        allow_remote: bool,
        pending_hard_break: Option<usize>,
    ) -> Rc<DocLayout> {
        self.get_or_layout_with_images_and_details(
            doc_index,
            revision,
            source,
            rect,
            markdown,
            measurer,
            image_dirs,
            allow_remote,
            &HashSet::new(),
            0,
            pending_hard_break,
        )
    }

    /// Same as `get_or_layout_with_images`, but laid out with the specified `<details>` regions collapsed
    /// and an optional pending hard break shown as an extra empty visual line.
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_layout_with_images_and_details(
        &self,
        doc_index: usize,
        revision: u64,
        source: &str,
        rect: RectI,
        markdown: &MarkdownCache,
        measurer: &mut dyn TextMeasurer,
        image_dirs: &[PathBuf],
        allow_remote: bool,
        collapsed: &HashSet<usize>,
        details_revision: u64,
        pending_hard_break: Option<usize>,
    ) -> Rc<DocLayout> {
        let key = LayoutKey {
            doc_index,
            revision,
            details_revision,
            rect,
            image_dirs: image_dirs.to_vec(),
            allow_remote,
            pending_hard_break,
        };
        if let Some(layout) = self.lookup(key.clone()) {
            return layout;
        }
        // Take the compatible previous entry out of the cache so its layout can be
        // edited in place; cloning it made every keystroke rebuild the whole document.
        let base_entry = {
            let mut entries = self.entries.borrow_mut();
            entries
                .iter()
                .rposition(|entry| entry.compatible_with(&key))
                .map(|index| entries.remove(index))
        };
        let laid = markdown.with_doc(doc_index, revision, source, |doc| {
            if let Some(entry) = base_entry {
                let request = IncrementalLayoutRequest {
                    doc,
                    source,
                    rect,
                    image_dirs,
                    allow_remote,
                    collapsed,
                    pending_hard_break,
                };
                match Rc::try_unwrap(entry.layout) {
                    Ok(mut owned) => {
                        if incremental_layout_in_place(
                            &entry.source,
                            &entry.block_meta,
                            &mut owned,
                            &request,
                            measurer,
                        ) {
                            return owned;
                        }
                        let base = IncrementalLayoutBase {
                            source: &entry.source,
                            block_meta: &entry.block_meta,
                            layout: &owned,
                        };
                        if let Some(composed) = incremental_layout(base, request, measurer) {
                            return composed;
                        }
                    }
                    Err(shared) => {
                        let base = IncrementalLayoutBase {
                            source: &entry.source,
                            block_meta: &entry.block_meta,
                            layout: &shared,
                        };
                        if let Some(composed) = incremental_layout(base, request, measurer) {
                            return composed;
                        }
                    }
                }
            }
            layout_with_images(
                doc,
                source,
                rect,
                0,
                measurer,
                image_dirs,
                allow_remote,
                collapsed,
                pending_hard_break,
            )
        });
        let shared = Rc::new(laid);
        let doc = markdown.shared_doc(doc_index, revision, source);
        let block_meta = Rc::new(
            doc.blocks
                .iter()
                .map(|block| BlockMeta {
                    source: block.source.clone(),
                    quote_groups: block.quote_groups.clone(),
                })
                .collect(),
        );
        self.store(LayoutEntry {
            key,
            source: source.to_owned(),
            block_meta,
            layout: Rc::clone(&shared),
        });
        shared
    }

    fn lookup(&self, key: LayoutKey) -> Option<Rc<DocLayout>> {
        let mut entries = self.entries.borrow_mut();
        let index = entries.iter().position(|entry| entry.key == key)?;
        let entry = entries.remove(index);
        let layout = Rc::clone(&entry.layout);
        entries.push(entry);
        Some(layout)
    }

    fn store(&self, entry: LayoutEntry) {
        let mut entries = self.entries.borrow_mut();
        if let Some(index) = entries.iter().position(|cached| cached.key == entry.key) {
            entries.remove(index);
        }
        entries.push(entry);
        while entries.len() > LAYOUT_CACHE_LIMIT {
            entries.remove(0);
        }
    }
}

/// Reuse unchanged prefix and suffix block geometry from a previous layout pass.
///
/// Only conservative Markdown sources are eligible: their blocks have disjoint source
/// ranges and no cross-block quote, list, footnote, or `<details>` state.
struct IncrementalLayoutBase<'a> {
    source: &'a str,
    block_meta: &'a [BlockMeta],
    layout: &'a DocLayout,
}

struct IncrementalLayoutRequest<'a> {
    doc: &'a RenderDoc,
    source: &'a str,
    rect: RectI,
    image_dirs: &'a [PathBuf],
    allow_remote: bool,
    collapsed: &'a HashSet<usize>,
    pending_hard_break: Option<usize>,
}

#[derive(Debug, Default)]
struct LayoutPart {
    spans: Vec<LaidSpan>,
    checkboxes: Vec<LaidCheckbox>,
    blocks: Vec<LaidBlock>,
    empty_line_hits: Vec<EmptyLineHit>,
}

impl LayoutPart {
    /// Partition layout items by source offset, preserving their layout order within each part.
    fn split_at(layout: &DocLayout, threshold: usize) -> (Self, Self) {
        let mut before = Self::default();
        let mut after = Self::default();
        for span in &layout.spans {
            if span.source.start < threshold {
                before.spans.push(span.clone());
            } else {
                after.spans.push(span.clone());
            }
        }
        for checkbox in &layout.checkboxes {
            if checkbox.source < threshold {
                before.checkboxes.push(*checkbox);
            } else {
                after.checkboxes.push(*checkbox);
            }
        }
        for block in &layout.blocks {
            if block.source.start < threshold {
                before.blocks.push(block.clone());
            } else {
                after.blocks.push(block.clone());
            }
        }
        for hit in &layout.empty_line_hits {
            if hit.offset < threshold {
                before.empty_line_hits.push(*hit);
            } else {
                after.empty_line_hits.push(*hit);
            }
        }
        (before, after)
    }

    fn rebase(&mut self, source_shift: isize, y_shift: i32) {
        rebase_span_slice(&mut self.spans, source_shift, y_shift);
        rebase_checkbox_slice(&mut self.checkboxes, source_shift, y_shift);
        rebase_block_slice(&mut self.blocks, source_shift, y_shift);
        rebase_hit_slice(&mut self.empty_line_hits, source_shift, y_shift);
    }

    fn extend_into(self, out: &mut DocLayout) {
        out.spans.extend(self.spans);
        out.checkboxes.extend(self.checkboxes);
        out.blocks.extend(self.blocks);
        out.empty_line_hits.extend(self.empty_line_hits);
    }
}

fn shift_layout_value(value: usize, shift: isize) -> usize {
    (value as isize + shift).max(0) as usize
}

fn shift_layout_range(range: Range<usize>, shift: isize) -> Range<usize> {
    shift_layout_value(range.start, shift)..shift_layout_value(range.end, shift)
}

fn shift_layout_y(layout: &mut DocLayout, y_shift: i32) {
    for span in &mut layout.spans {
        span.baseline += y_shift;
    }
    for checkbox in &mut layout.checkboxes {
        checkbox.rect.y += y_shift;
    }
    for block in &mut layout.blocks {
        block.y += y_shift;
        for cell in &mut block.cells {
            cell.rect.y += y_shift;
        }
    }
    for hit in &mut layout.empty_line_hits {
        hit.y += y_shift;
    }
}

fn rebase_span_slice(spans: &mut [LaidSpan], source_shift: isize, y_shift: i32) {
    if source_shift == 0 && y_shift == 0 {
        return;
    }
    for span in spans {
        span.source = shift_layout_range(span.source.clone(), source_shift);
        span.baseline += y_shift;
        if let Some(target) = &mut span.style.footnote_target {
            *target = shift_layout_value(*target, source_shift);
        }
        for character in &mut span.chars {
            character.source = shift_layout_range(character.source.clone(), source_shift);
        }
    }
}

fn rebase_checkbox_slice(checkboxes: &mut [LaidCheckbox], source_shift: isize, y_shift: i32) {
    if source_shift == 0 && y_shift == 0 {
        return;
    }
    for checkbox in checkboxes {
        checkbox.source = shift_layout_value(checkbox.source, source_shift);
        checkbox.rect.y += y_shift;
    }
}

fn rebase_block_slice(blocks: &mut [LaidBlock], source_shift: isize, y_shift: i32) {
    if source_shift == 0 && y_shift == 0 {
        return;
    }
    for block in blocks {
        block.source = shift_layout_range(block.source.clone(), source_shift);
        block.y += y_shift;
        for cell in &mut block.cells {
            cell.source = shift_layout_range(cell.source.clone(), source_shift);
            cell.rect.y += y_shift;
        }
    }
}

fn rebase_hit_slice(hits: &mut [EmptyLineHit], source_shift: isize, y_shift: i32) {
    if source_shift == 0 && y_shift == 0 {
        return;
    }
    for hit in hits {
        hit.offset = shift_layout_value(hit.offset, source_shift);
        hit.y += y_shift;
    }
}

fn blocks_compatible(
    old: &BlockMeta,
    old_source: &str,
    new: &RenderBlock,
    new_source: &str,
) -> bool {
    old.quote_groups == new.quote_groups
        && old_source.get(old.source.clone()) == new_source.get(new.source.clone())
}

/// Validated decomposition of an edit into reusable prefix/suffix geometry and a
/// relaid-out middle, shared by the clone-based and in-place incremental layouts.
struct IncrementalPlan {
    prefix: usize,
    suffix: usize,
    old_mid_start: usize,
    old_suffix_start: usize,
    new_suffix_start: usize,
    old_y_at_mid: i32,
    old_y_at_suffix: i32,
    base_y_end: i32,
}

fn plan_incremental_edit(
    base_source: &str,
    old_blocks: &[BlockMeta],
    base_layout: &DocLayout,
    source: &str,
    doc: &RenderDoc,
) -> Option<IncrementalPlan> {
    let bounds = pl_markdown::localized_edit_boundaries(base_source, source)?;
    let new_blocks = &doc.blocks;
    let prefix = old_blocks
        .iter()
        .take_while(|block| block.source.start < bounds.old_prefix_end)
        .count();
    let old_suffix_block = if bounds.old_suffix_start >= base_source.len() {
        old_blocks.len()
    } else {
        old_blocks
            .iter()
            .position(|block| block.source.start >= bounds.old_suffix_start)?
    };
    let new_suffix_block = if bounds.new_suffix_start >= source.len() {
        new_blocks.len()
    } else {
        new_blocks
            .iter()
            .position(|block| block.source.start >= bounds.new_suffix_start)?
    };
    let suffix = old_blocks.len() - old_suffix_block;
    // Only reuse geometry when both sides are anchored by real blocks; prepends and
    // appends interact with trailing blank lines and use a full layout instead.
    if prefix == 0
        || suffix == 0
        || prefix > old_suffix_block
        || suffix != new_blocks.len() - new_suffix_block
    {
        return None;
    }
    let old_gap = |index: usize| {
        let end = old_blocks[index].source.end.min(base_source.len());
        let next = old_blocks
            .get(index + 1)
            .map_or(base_source.len(), |block| block.source.start)
            .min(base_source.len());
        base_source.get(end..next).unwrap_or("")
    };
    let new_gap = |index: usize| {
        let end = new_blocks[index].source.end.min(source.len());
        let next = new_blocks
            .get(index + 1)
            .map_or(source.len(), |block| block.source.start)
            .min(source.len());
        source.get(end..next).unwrap_or("")
    };
    // Trailing blank-line gaps decide paragraph hard-break continuations and trailing
    // anchors, so a reused block must keep the same gap text; otherwise relayout it in the middle.
    let mut reusable_prefix = 0;
    while reusable_prefix < prefix {
        let index = reusable_prefix;
        if !blocks_compatible(&old_blocks[index], base_source, &new_blocks[index], source)
            || old_gap(index) != new_gap(index)
        {
            break;
        }
        reusable_prefix += 1;
    }
    let mut reusable_suffix = 0;
    while reusable_suffix < suffix {
        let old_index = old_blocks.len() - 1 - reusable_suffix;
        let new_index = new_blocks.len() - 1 - reusable_suffix;
        if !blocks_compatible(
            &old_blocks[old_index],
            base_source,
            &new_blocks[new_index],
            source,
        ) || old_gap(old_index) != new_gap(new_index)
        {
            break;
        }
        reusable_suffix += 1;
    }
    let prefix = reusable_prefix;
    let suffix = reusable_suffix;
    if prefix == 0
        || suffix == 0
        || prefix + suffix > old_blocks.len()
        || prefix + suffix > new_blocks.len()
    {
        return None;
    }
    let old_suffix_block = old_blocks.len() - suffix;
    let new_suffix_block = new_blocks.len() - suffix;
    let old_mid_start = old_blocks[prefix].source.start;
    let old_suffix_start = old_blocks[old_suffix_block].source.start;
    let new_suffix_start = new_blocks[new_suffix_block].source.start;
    if old_mid_start > old_suffix_start {
        return None;
    }
    let laid_y_at = |start: usize| {
        let index = base_layout
            .blocks
            .partition_point(|block| block.source.start < start);
        base_layout.blocks.get(index).map(|block| block.y)
    };
    let old_y_at_suffix = laid_y_at(old_suffix_start)?;
    let old_y_at_mid = laid_y_at(old_mid_start)?;
    if old_y_at_mid > old_y_at_suffix || old_y_at_suffix > base_layout.y_end {
        return None;
    }
    Some(IncrementalPlan {
        prefix,
        suffix,
        old_mid_start,
        old_suffix_start,
        new_suffix_start,
        old_y_at_mid,
        old_y_at_suffix,
        base_y_end: base_layout.y_end,
    })
}

/// Relayout the middle blocks of a plan; geometry is relative to `old_y_at_mid`.
fn layout_plan_middle(
    plan: &IncrementalPlan,
    req: &IncrementalLayoutRequest<'_>,
    measurer: &mut dyn TextMeasurer,
) -> DocLayout {
    let document_lines = DocumentLines::new(req.doc, req.source);
    let middle_blanks = document_lines
        .blanks()
        .iter()
        .copied()
        .filter(|blank| blank.offset >= plan.old_mid_start && blank.offset < plan.new_suffix_start)
        .collect::<Vec<_>>();
    let mut env = LayoutEnv {
        rect: req.rect,
        start_y: 0,
        image_dirs: req.image_dirs,
        allow_remote: req.allow_remote,
        collapsed: req.collapsed,
        pending_hard_break: req.pending_hard_break,
    };
    let mut middle = layout_blocks(
        &req.doc.blocks[plan.prefix..req.doc.blocks.len() - plan.suffix],
        req.source,
        &middle_blanks,
        &document_lines,
        req.doc.blocks.get(req.doc.blocks.len() - plan.suffix),
        &mut env,
        measurer,
    );
    shift_layout_y(&mut middle, plan.old_y_at_mid);
    middle
}

fn incremental_layout(
    base: IncrementalLayoutBase<'_>,
    req: IncrementalLayoutRequest<'_>,
    measurer: &mut dyn TextMeasurer,
) -> Option<DocLayout> {
    let plan = plan_incremental_edit(
        base.source,
        base.block_meta,
        base.layout,
        req.source,
        req.doc,
    )?;
    let (prefix_part, _) = LayoutPart::split_at(base.layout, plan.old_mid_start);
    let (_, mut suffix_part) = LayoutPart::split_at(base.layout, plan.old_suffix_start);

    let mut middle = layout_plan_middle(&plan, &req, measurer);
    let new_y_at_suffix = plan.old_y_at_mid + middle.height;

    suffix_part.rebase(
        plan.new_suffix_start as isize - plan.old_suffix_start as isize,
        new_y_at_suffix - plan.old_y_at_suffix,
    );
    let mut result = DocLayout::default();
    prefix_part.extend_into(&mut result);
    result.spans.append(&mut middle.spans);
    result.checkboxes.append(&mut middle.checkboxes);
    result.blocks.append(&mut middle.blocks);
    result.empty_line_hits.append(&mut middle.empty_line_hits);
    suffix_part.extend_into(&mut result);
    push_footnote_hits(&mut result);
    result.y_end = new_y_at_suffix + (plan.base_y_end - plan.old_y_at_suffix);
    result.height = (result.y_end - req.rect.y + 40).max(0);
    Some(result)
}

/// Apply an incremental edit directly to the previous layout instead of cloning it.
///
/// Long documents clone megabytes of per-character geometry on every keystroke when
/// composed through `incremental_layout`; editing the cached layout in place avoids that.
/// Spans, blocks, and hit regions are laid out in source order, so the middle range can
/// be located with binary search and spliced without touching prefix or suffix items.
fn incremental_layout_in_place(
    base_source: &str,
    base_block_meta: &[BlockMeta],
    layout: &mut DocLayout,
    req: &IncrementalLayoutRequest<'_>,
    measurer: &mut dyn TextMeasurer,
) -> bool {
    let Some(plan) =
        plan_incremental_edit(base_source, base_block_meta, layout, req.source, req.doc)
    else {
        return false;
    };
    let mut middle = layout_plan_middle(&plan, req, measurer);
    let new_y_at_suffix = plan.old_y_at_mid + middle.height;
    let source_shift = plan.new_suffix_start as isize - plan.old_suffix_start as isize;
    let y_shift = new_y_at_suffix - plan.old_y_at_suffix;

    let old_mid_start = plan.old_mid_start;
    let old_suffix_start = plan.old_suffix_start;
    // The inserted middle spans keep their freshly laid-out coordinates; only the
    // suffix beyond them is rebased to the shifted source and y positions.
    let (mid_lo, mid_hi) = (
        layout
            .spans
            .partition_point(|span| span.source.start < old_mid_start),
        layout
            .spans
            .partition_point(|span| span.source.start < old_suffix_start),
    );
    let middle_spans = std::mem::take(&mut middle.spans);
    let middle_span_count = middle_spans.len();
    layout.spans.splice(mid_lo..mid_hi, middle_spans);
    rebase_span_slice(
        &mut layout.spans[mid_lo + middle_span_count..],
        source_shift,
        y_shift,
    );

    let (mid_lo, mid_hi) = (
        layout
            .checkboxes
            .partition_point(|checkbox| checkbox.source < old_mid_start),
        layout
            .checkboxes
            .partition_point(|checkbox| checkbox.source < old_suffix_start),
    );
    let middle_checkboxes = std::mem::take(&mut middle.checkboxes);
    let middle_checkbox_count = middle_checkboxes.len();
    layout.checkboxes.splice(mid_lo..mid_hi, middle_checkboxes);
    rebase_checkbox_slice(
        &mut layout.checkboxes[mid_lo + middle_checkbox_count..],
        source_shift,
        y_shift,
    );

    let (mid_lo, mid_hi) = (
        layout
            .blocks
            .partition_point(|block| block.source.start < old_mid_start),
        layout
            .blocks
            .partition_point(|block| block.source.start < old_suffix_start),
    );
    let middle_blocks = std::mem::take(&mut middle.blocks);
    let middle_block_count = middle_blocks.len();
    layout.blocks.splice(mid_lo..mid_hi, middle_blocks);
    rebase_block_slice(
        &mut layout.blocks[mid_lo + middle_block_count..],
        source_shift,
        y_shift,
    );

    let (mid_lo, mid_hi) = (
        layout
            .empty_line_hits
            .partition_point(|hit| hit.offset < old_mid_start),
        layout
            .empty_line_hits
            .partition_point(|hit| hit.offset < old_suffix_start),
    );
    let middle_hits = std::mem::take(&mut middle.empty_line_hits);
    let middle_hit_count = middle_hits.len();
    layout.empty_line_hits.splice(mid_lo..mid_hi, middle_hits);
    rebase_hit_slice(
        &mut layout.empty_line_hits[mid_lo + middle_hit_count..],
        source_shift,
        y_shift,
    );

    layout.footnote_hits.clear();
    push_footnote_hits(layout);
    layout.y_end = new_y_at_suffix + (plan.base_y_end - plan.old_y_at_suffix);
    layout.height = (layout.y_end - req.rect.y + 40).max(0);
    true
}

#[derive(Debug, Clone)]
struct PieceChar {
    source: Range<usize>,
    width: f32,
}

#[derive(Debug, Clone)]
struct StyledChar {
    text: String,
    source: Range<usize>,
    width: f32,
    style: SpanStyle,
    color: Option<Color>,
    math: Option<MathLayout>,
}

#[derive(Debug, Clone)]
struct Piece {
    text: String,
    style: SpanStyle,
    source: Range<usize>,
    width: f32,
    color: Option<Color>,
    chars: Vec<PieceChar>,
    math: Option<MathLayout>,
}

impl Piece {
    fn from_char(character: &StyledChar) -> Self {
        Self {
            text: character.text.clone(),
            style: character.style,
            source: character.source.clone(),
            width: character.width,
            color: character.color,
            chars: vec![PieceChar {
                source: character.source.clone(),
                width: character.width,
            }],
            math: character.math.clone(),
        }
    }

    fn push(&mut self, character: &StyledChar) {
        self.text.push_str(&character.text);
        self.source.end = character.source.end;
        self.width += character.width;
        self.color = character.color;
        if character.math.is_some() {
            self.math = character.math.clone();
        }
        self.chars.push(PieceChar {
            source: character.source.clone(),
            width: character.width,
        });
    }
}

/// Whether the last visual line of a block is empty; after Enter the caret must land on that line.
fn ends_with_empty_line(lines: &[Vec<Piece>]) -> bool {
    lines.last().map_or(true, |line| line.is_empty())
}

/// pulldown-cmark emits no text for lines that contain only a quote marker, such as the second line in `> line1\n> \n> line2`.
#[derive(Debug, Clone, Copy)]
struct QuoteBlankLine {
    /// Offset of the line start, used to determine where to insert the blank line.
    start: usize,
    /// Offset just after the quote marker, which is where the caret sits after pressing Enter.
    end: usize,
}

/// Collect empty quote lines that belong to this quote block but produced no text, both inside the block and at its end.
///
/// The block's source range ends at the start of the first empty quote line; subsequent non-empty lines may still belong to the same quote block (as in
/// `> line1\n> \n> line2`), or the quote may already have ended. `DocumentLines` only
/// classifies lines without quote markers, so these lines must be added here as visual blank
/// lines; otherwise the following text would sit on the same line as the caret.
fn empty_quote_lines(block: &pl_markdown::RenderBlock, source: &str) -> Vec<QuoteBlankLine> {
    if !matches!(block.kind, BlockKind::Quote) {
        return Vec::new();
    }
    let content_end = match &block.content {
        BlockContent::Inlines(spans) => spans
            .last()
            .map(|span| span.source.end.min(source.len()))
            .unwrap_or(block.source.end),
        _ => block.source.end,
    };
    let mut offset = block.source.start.min(source.len());
    let mut result = Vec::new();
    while offset < source.len() {
        let line_end = source[offset..]
            .find('\n')
            .map(|index| offset + index)
            .unwrap_or(source.len());
        let line = source[offset..line_end].trim();
        let blank = line.contains('>') && line.chars().all(|c| c == '>' || c.is_whitespace());
        if blank {
            result.push(QuoteBlankLine {
                start: offset,
                end: line_end,
            });
        } else if offset >= content_end {
            break;
        }
        offset = if line_end < source.len() {
            line_end + 1
        } else {
            source.len()
        };
    }
    result
}

/// Number of trailing newlines at the end of a block that truly belong to an empty paragraph. A parent list item's source range includes the whole subtree,
/// so blank lines cannot be inferred from the internal newline count; only consecutive newlines immediately at the block's end are counted.
fn trailing_blank_lines(block: &pl_markdown::RenderBlock, source: &str) -> usize {
    let end = block.source.end.min(source.len());
    let mut consecutive: usize = 0;
    let mut after_lf = false;
    for byte in source[..end].bytes().rev() {
        match byte {
            b'\n' => {
                consecutive += 1;
                after_lf = true;
            }
            // In CRLF line endings, `\r` is immediately followed by `\n`; it must not break the count of consecutive newlines.
            b'\r' if after_lf => {}
            _ => break,
        }
    }
    consecutive.saturating_sub(1)
}

/// Lay out the document within the current content rectangle; `scroll_y` affects only the vertical coordinate.
pub fn layout(
    doc: &RenderDoc,
    source: &str,
    rect: RectI,
    scroll_y: i32,
    measurer: &mut dyn TextMeasurer,
) -> DocLayout {
    layout_with_details(doc, source, rect, scroll_y, measurer, &HashSet::new())
}

/// Same as `layout`, but collapses the contents of the specified `<details>` regions.
pub fn layout_with_details(
    doc: &RenderDoc,
    source: &str,
    rect: RectI,
    scroll_y: i32,
    measurer: &mut dyn TextMeasurer,
    collapsed: &HashSet<usize>,
) -> DocLayout {
    layout_with_images(
        doc,
        source,
        rect,
        scroll_y,
        measurer,
        &[],
        true,
        collapsed,
        None,
    )
}

/// An ATX marker counts as a heading only when followed by whitespace; with just 1–6 `#` characters it remains body text.
fn bare_heading_prefix(block: &pl_markdown::RenderBlock, source: &str) -> Option<Range<usize>> {
    if !matches!(block.kind, BlockKind::Heading(_)) {
        return None;
    }
    let start = block.source.start;
    let text = source.get(start..block.source.end.min(source.len()))?;
    let hashes = text.bytes().take_while(|byte| *byte == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &text[hashes..];
    if rest.is_empty() || rest == "\n" || rest == "\r\n" {
        Some(start..start + hashes)
    } else {
        None
    }
}

/// Byte offset where a heading's content begins, right after the ATX marker and its whitespace.
fn heading_content_start(block: &pl_markdown::RenderBlock, source: &str) -> Option<usize> {
    let start = block.source.start;
    let text = source.get(start..block.source.end.min(source.len()))?;
    let hashes = text.bytes().take_while(|byte| *byte == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let whitespace = text[hashes..]
        .bytes()
        .take_while(|byte| *byte == b' ' || *byte == b'\t')
        .count();
    Some(start + hashes + whitespace)
}

/// Lay out the document using the given image-search directory; the directory affects only image loading and height.
fn layout_with_images(
    doc: &RenderDoc,
    source: &str,
    rect: RectI,
    scroll_y: i32,
    measurer: &mut dyn TextMeasurer,
    image_dirs: &[PathBuf],
    allow_remote: bool,
    collapsed: &HashSet<usize>,
    pending_hard_break: Option<usize>,
) -> DocLayout {
    let start_y = rect.y + pl_core::WYSIWYG_TOP_PADDING - scroll_y;
    let document_lines = DocumentLines::new(doc, source);
    let mut env = LayoutEnv {
        rect,
        start_y,
        image_dirs,
        allow_remote,
        collapsed,
        pending_hard_break,
    };
    let mut result = layout_blocks(
        &doc.blocks,
        source,
        document_lines.blanks(),
        &document_lines,
        None,
        &mut env,
        measurer,
    );
    push_footnote_hits(&mut result);
    result.y_end = start_y + result.height;
    result.height = (result.y_end - rect.y + 40).max(0);
    result
}

/// Shared, immutable inputs for laying out a block range.
struct LayoutEnv<'a> {
    rect: RectI,
    start_y: i32,
    image_dirs: &'a [PathBuf],
    allow_remote: bool,
    collapsed: &'a HashSet<usize>,
    pending_hard_break: Option<usize>,
}

/// Whether the pending hard-break offset falls inside this block's source range or one of its
/// empty hard-break continuation lines.
fn pending_line_in_block(
    block: &pl_markdown::RenderBlock,
    source: &str,
    document_lines: &DocumentLines,
    pending: Option<usize>,
) -> bool {
    let Some(pending) = pending else {
        return false;
    };
    let end = block.source.end.min(source.len());
    (pending >= block.source.start && pending <= end)
        || document_lines
            .paragraph_continuations(block)
            .contains(&pending)
}

/// Split a piece into its part before and after `pending`, preserving styles and measured widths.
fn split_piece_at(piece: &Piece, pending: usize) -> (Option<Piece>, Option<Piece>) {
    if pending <= piece.source.start {
        return (None, Some(piece.clone()));
    }
    if pending >= piece.source.end {
        return (Some(piece.clone()), None);
    }
    let char_count = piece.chars.len();
    if piece.math.is_some() || piece.text.chars().count() != char_count {
        return (Some(piece.clone()), None);
    }
    let left_count = piece
        .chars
        .iter()
        .take_while(|character| character.source.end <= pending)
        .count();
    if left_count == 0 {
        return (None, Some(piece.clone()));
    }
    if left_count == char_count {
        return (Some(piece.clone()), None);
    }
    if piece.chars[left_count].source.start < pending {
        return (Some(piece.clone()), None);
    }
    let byte_split = piece
        .text
        .char_indices()
        .nth(left_count)
        .map_or(piece.text.len(), |(index, _)| index);
    let mut left = piece.clone();
    left.text = piece.text[..byte_split].to_owned();
    left.chars = piece.chars[..left_count].to_vec();
    left.width = left.chars.iter().map(|character| character.width).sum();
    left.source.end = pending;
    let mut right = piece.clone();
    right.text = piece.text[byte_split..].to_owned();
    right.chars = piece.chars[left_count..].to_vec();
    right.width = right.chars.iter().map(|character| character.width).sum();
    right.source.start = pending;
    (Some(left), Some(right))
}

/// Source range covered by the pieces of one visual line.
fn line_source_bounds(line: &[Piece]) -> Option<(usize, usize)> {
    let mut bounds: Option<(usize, usize)> = None;
    for piece in line {
        for character in &piece.chars {
            let (start, end) = (character.source.start, character.source.end);
            bounds = Some(match bounds {
                Some((previous_start, previous_end)) => {
                    (previous_start.min(start), previous_end.max(end))
                }
                None => (start, end),
            });
        }
    }
    bounds
}

/// Split the visual line at `pending`, returning the index of the newly inserted line.
fn split_lines_at_pending(lines: &mut Vec<Vec<Piece>>, pending: usize) -> Option<usize> {
    if lines.is_empty() {
        lines.push(Vec::new());
        return Some(0);
    }
    let mut previous: Option<(usize, usize)> = None;
    let mut target: Option<(usize, usize)> = None;
    for (index, line) in lines.iter().enumerate() {
        let Some((start, end)) = line_source_bounds(line) else {
            continue;
        };
        if pending < start {
            if let Some((previous_index, previous_end)) = previous {
                if pending <= previous_end {
                    target = Some((previous_index, previous_end));
                    break;
                }
            }
            target = Some((index, start));
            break;
        }
        if pending <= end {
            target = Some((index, pending));
            break;
        }
        previous = Some((index, end));
    }
    let (index, cut) = match target {
        Some(target) => target,
        None => match previous {
            Some(previous) => previous,
            None => {
                lines.push(Vec::new());
                return Some(lines.len() - 1);
            }
        },
    };
    let line = std::mem::take(&mut lines[index]);
    let mut before = Vec::new();
    let mut after = Vec::new();
    for piece in &line {
        let (left, right) = split_piece_at(piece, cut);
        if let Some(left) = left {
            before.push(left);
        }
        if let Some(right) = right {
            after.push(right);
        }
    }
    lines[index] = before;
    lines.insert(index + 1, after);
    Some(index + 1)
}

/// Record a visual-only hard-break caret at the start of `line_index`.
fn push_pending_caret(
    result: &mut DocLayout,
    x: i32,
    first_baseline: i32,
    line_height: i32,
    line_index: usize,
    pending_offset: usize,
    font_size: f32,
) {
    let baseline = first_baseline + line_index as i32 * line_height;
    push_caret_anchor(result, x, baseline, font_size, pending_offset);
    result.pending_caret = Some((
        pending_offset,
        CaretPoint {
            x,
            baseline,
            font_size,
        },
    ));
}

/// Add a visual-only line below an empty paragraph line where a pending Shift+Enter break sits.
fn push_pending_blank_line(result: &mut DocLayout, x: i32, y: &mut i32, pending_offset: usize) {
    let line_height = pl_theme::wysiwyg_line_height();
    push_pending_caret(
        result,
        x,
        *y + line_height - TEXT_BASELINE_INSET,
        line_height,
        0,
        pending_offset,
        pl_theme::body_font_size(),
    );
    *y += line_height + 6;
}

/// Lay out a contiguous range of blocks at `start_y`, with geometry relative to that origin.
fn layout_blocks(
    blocks: &[pl_markdown::RenderBlock],
    source: &str,
    blank_offsets: &[BlankLine],
    document_lines: &DocumentLines,
    next_after: Option<&pl_markdown::RenderBlock>,
    env: &mut LayoutEnv<'_>,
    measurer: &mut dyn TextMeasurer,
) -> DocLayout {
    let rect = env.rect;
    let start_y = env.start_y;
    let image_dirs = env.image_dirs;
    let allow_remote = env.allow_remote;
    let collapsed = env.collapsed;
    let mut result = DocLayout::default();
    let x = rect.x;
    let max_width = rect.width.max(80) as f32;
    let mut y = start_y;
    let mut blank_index = 0;
    // The pending break belongs to the innermost visible block that owns its line; parents of nested list items must not add a second line.
    let pending_owner = env.pending_hard_break.and_then(|pending| {
        blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| {
                !(!block.details_summary
                    && block
                        .details_start
                        .is_some_and(|start| collapsed.contains(&start)))
                    && pending_line_in_block(block, source, document_lines, Some(pending))
            })
            .max_by(|(_, left), (_, right)| {
                left.source
                    .start
                    .cmp(&right.source.start)
                    .then_with(|| right.source.end.cmp(&left.source.end))
            })
            .map(|(index, _)| index)
    });

    for (block_index, block) in blocks.iter().enumerate() {
        // A collapsed `<details>` keeps only its summary line; its content blocks take no part in layout or hit testing.
        if !block.details_summary
            && block
                .details_start
                .is_some_and(|start| collapsed.contains(&start))
        {
            continue;
        }
        while blank_index < blank_offsets.len()
            && blank_offsets[blank_index].offset < block.source.start
        {
            let blank = blank_offsets[blank_index];
            if blank.visible {
                push_empty_line(
                    &mut result,
                    x,
                    &mut y,
                    max_width.max(80.0) as i32,
                    blank,
                    source,
                    measurer,
                );
            } else {
                push_hidden_blank_anchor(&mut result, x, y, blank.offset);
            }
            if let Some(pending) = env
                .pending_hard_break
                .filter(|pending| *pending >= blank.offset && *pending <= blank.end)
            {
                push_pending_blank_line(&mut result, x, &mut y, pending);
            }
            blank_index += 1;
        }

        let block_y = y;
        let quote_indent = (block.quote_depth * QUOTE_INDENT as usize) as i32;
        let list_indent = match block.kind {
            BlockKind::ListItem { depth, .. } => (depth * LIST_INDENT as usize) as i32,
            _ => 0,
        };
        let details_indent = if block.details_start.is_some() {
            DETAILS_INDENT
        } else {
            0
        };
        let indent = quote_indent + list_indent + details_indent;
        let block_x = x + indent;
        let quote_bars = block
            .quote_groups
            .iter()
            .enumerate()
            .map(|(level, &group)| LaidQuoteBar {
                x: x + level as i32 * QUOTE_INDENT + 1,
                group,
            })
            .collect::<Vec<_>>();
        let block_width = (max_width - indent as f32).max(80.0);
        let mut visual = BlockVisual::Text;
        let mut grid = Vec::new();
        let mut row_lines = Vec::new();
        let mut cells = Vec::new();
        let mut table_width: Option<i32> = None;
        let mut image = None;
        let mut mermaid = None;
        let mut canvas = None;

        match &block.kind {
            BlockKind::Heading(level) => {
                let pending_here = env
                    .pending_hard_break
                    .filter(|_| pending_owner == Some(block_index));
                if let Some(prefix) = bare_heading_prefix(block, source) {
                    // No space typed yet: treat `#` as ordinary text and keep the caret at the body font size.
                    let font = pl_theme::body_font_size();
                    let line_height = pl_theme::wysiwyg_line_height();
                    let mut lines = vec![vec![piece_from_text(
                        &source[prefix.clone()],
                        prefix.start,
                        SpanStyle::PLAIN,
                        measurer,
                    )]];
                    let pending_split = pending_here.and_then(|pending| {
                        split_lines_at_pending(&mut lines, pending).map(|index| (pending, index))
                    });
                    for (index, line) in lines.iter().enumerate() {
                        push_pieces(
                            &mut result,
                            block_x,
                            y + (index as i32 + 1) * line_height - TEXT_BASELINE_INSET,
                            line,
                            font,
                        );
                    }
                    let trailing = if pending_split.is_some() {
                        0
                    } else {
                        document_lines.trailing_source_lines(block, source)
                    };
                    if trailing > 0 {
                        push_caret_anchor(
                            &mut result,
                            block_x,
                            block_y + (lines.len() + trailing) as i32 * line_height
                                - TEXT_BASELINE_INSET,
                            font,
                            block.source.end.min(source.len()),
                        );
                    }
                    if let Some((pending_offset, line_index)) = pending_split {
                        push_pending_caret(
                            &mut result,
                            block_x,
                            block_y + line_height - TEXT_BASELINE_INSET,
                            line_height,
                            line_index,
                            pending_offset,
                            font,
                        );
                    }
                    y += (lines.len() + trailing) as i32 * line_height + 6;
                } else {
                    let font = match level {
                        1 => HEADING_1_FONT_SIZE,
                        2 => 26.0,
                        3 => 22.0,
                        4 => 19.0,
                        _ => 17.0,
                    } * pl_theme::font_scale();
                    let mut lines = inlines(block, source, block_width, font, measurer, 0);
                    let pending_split = pending_here.and_then(|pending| {
                        split_lines_at_pending(&mut lines, pending).map(|index| (pending, index))
                    });
                    let line_height = (font + 10.0).round() as i32;
                    // An empty heading (for example right after typing `# `) still occupies one line so the caret has a landing spot.
                    let line_count = lines.len().max(1);
                    let first_baseline = block_y + line_height - TEXT_BASELINE_INSET;
                    for (index, line) in lines.iter().enumerate() {
                        push_pieces(
                            &mut result,
                            block_x,
                            first_baseline + index as i32 * line_height,
                            line,
                            font,
                        );
                    }
                    let trailing = if pending_split.is_some() {
                        0
                    } else {
                        document_lines.trailing_source_lines(block, source)
                    };
                    if trailing > 0 || ends_with_empty_line(&lines) {
                        push_caret_anchor(
                            &mut result,
                            block_x,
                            block_y + (line_count + trailing) as i32 * line_height
                                - TEXT_BASELINE_INSET,
                            font,
                            block.source.end,
                        );
                    }
                    // Anchor the heading's content start on its first line: once the trailing space activates the heading,
                    // the caret must take the heading's height and sit where the heading text will be typed, even if the
                    // block also swallows a following newline or blank line.
                    if let Some(content_start) = heading_content_start(block, source) {
                        push_caret_anchor(
                            &mut result,
                            block_x,
                            first_baseline,
                            font,
                            content_start,
                        );
                        if lines.iter().all(|line| line.is_empty()) {
                            result.empty_line_hits.push(EmptyLineHit {
                                y: block_y,
                                height: line_height,
                                offset: content_start,
                            });
                        }
                    }
                    if let Some((pending_offset, line_index)) = pending_split {
                        push_pending_caret(
                            &mut result,
                            block_x,
                            first_baseline,
                            line_height,
                            line_index,
                            pending_offset,
                            font,
                        );
                    }
                    y += line_count as i32 * line_height + 12;
                }
            }
            BlockKind::Paragraph | BlockKind::Html => {
                let pending_here = env
                    .pending_hard_break
                    .filter(|_| pending_owner == Some(block_index));
                let continuations = document_lines.paragraph_continuations(block);
                let pending_on_continuation = continuations
                    .iter()
                    .position(|&offset| Some(offset) == pending_here);
                let mut lines = inlines(
                    block,
                    source,
                    block_width,
                    pl_theme::body_font_size(),
                    measurer,
                    continuations.len(),
                );
                // A pending Shift+Enter on an empty continuation line adds one more visual line
                // below the continuation chain, rather than splitting an earlier text line.
                let pending_split = pending_here.and_then(|pending| {
                    if pending_on_continuation.is_some() {
                        lines.push(Vec::new());
                        Some((pending, lines.len() - 1))
                    } else {
                        split_lines_at_pending(&mut lines, pending).map(|index| (pending, index))
                    }
                });
                let line_height = pl_theme::wysiwyg_line_height();
                let paragraph_line_height = pl_theme::wysiwyg_paragraph_line_height();
                let first_baseline = block_y + line_height - TEXT_BASELINE_INSET;
                for (index, line) in lines.iter().enumerate() {
                    push_pieces(
                        &mut result,
                        block_x,
                        first_baseline + index as i32 * paragraph_line_height,
                        line,
                        pl_theme::body_font_size(),
                    );
                }
                // Empty in-paragraph lines (including whitespace-only hard-break lines and
                // trailing continuations) need zero-width caret anchors so the caret can land there.
                let empty_offsets = empty_line_offsets(block, source, continuations);
                let mut empty = empty_offsets.iter().copied();
                for (index, line) in lines.iter().enumerate() {
                    if line.is_empty() {
                        if let Some(offset) = empty.next() {
                            push_caret_anchor(
                                &mut result,
                                block_x,
                                first_baseline + index as i32 * paragraph_line_height,
                                pl_theme::body_font_size(),
                                offset,
                            );
                        }
                    }
                }
                let trailing = if !continuations.is_empty() || pending_split.is_some() {
                    0
                } else {
                    document_lines.trailing_source_lines(block, source)
                };
                if trailing > 0
                    || (continuations.is_empty()
                        && pending_split.is_none()
                        && ends_with_empty_line(&lines))
                {
                    let line_index = (lines.len() + trailing).saturating_sub(1);
                    push_caret_anchor(
                        &mut result,
                        block_x,
                        first_baseline + line_index as i32 * paragraph_line_height,
                        pl_theme::body_font_size(),
                        block.source.end,
                    );
                }
                if let Some((pending_offset, line_index)) = pending_split {
                    push_pending_caret(
                        &mut result,
                        block_x,
                        first_baseline,
                        paragraph_line_height,
                        line_index,
                        pending_offset,
                        pl_theme::body_font_size(),
                    );
                }
                // Keep the same gap from the last line to the following block as the block grid.
                y += line_height + lines.len().saturating_sub(1) as i32 * paragraph_line_height + 6;
            }
            BlockKind::ListItem {
                ordered,
                depth,
                index,
                checked,
            } => {
                let line_height = pl_theme::wysiwyg_line_height();
                let item_line_height = pl_theme::wysiwyg_paragraph_line_height();
                let first_baseline = block_y + line_height - TEXT_BASELINE_INSET;
                let marker_baseline = first_baseline;
                if let Some(checked) = checked {
                    result.checkboxes.push(LaidCheckbox {
                        rect: RectI::new(
                            block_x,
                            marker_baseline - TASK_BOX_SIZE + 2,
                            TASK_BOX_SIZE,
                            TASK_BOX_SIZE,
                        ),
                        checked: *checked,
                        source: block.source.start,
                    });
                } else {
                    let marker = if *ordered {
                        format!("{index}. ")
                    } else {
                        let glyph = UNORDERED_MARKERS[*depth % UNORDERED_MARKERS.len()];
                        format!("{glyph} ")
                    };
                    let marker_width = measurer.measure(&marker, pl_theme::body_font_size(), None);
                    result.spans.push(LaidSpan {
                        x: block_x,
                        baseline: marker_baseline,
                        width: marker_width,
                        font_size: pl_theme::body_font_size(),
                        source: block.source.start..block.source.start,
                        text: marker,
                        style: SpanStyle::PLAIN,
                        color: None,
                        chars: vec![LaidChar {
                            x: 0.0,
                            width: marker_width,
                            source: block.source.start..block.source.start,
                        }],
                        math: None,
                        hidden: false,
                    });
                }
                let pending_here = env
                    .pending_hard_break
                    .filter(|_| pending_owner == Some(block_index));
                let mut lines = inlines(
                    block,
                    source,
                    block_width - LIST_INDENT as f32,
                    pl_theme::body_font_size(),
                    measurer,
                    0,
                );
                let pending_split = pending_here.and_then(|pending| {
                    split_lines_at_pending(&mut lines, pending).map(|index| (pending, index))
                });
                for (line_index, line) in lines.iter().enumerate() {
                    push_pieces(
                        &mut result,
                        block_x + LIST_INDENT,
                        first_baseline + line_index as i32 * item_line_height,
                        line,
                        pl_theme::body_font_size(),
                    );
                }
                let trailing = if pending_split.is_some() {
                    0
                } else {
                    document_lines.trailing_source_lines(block, source)
                };
                // Trailing blank lines belonging to this item in the source have only two cases: separating another list, or acting as a paragraph separator.
                // The latter (for example a new paragraph after leaving a list) should be hidden like a blank line between ordinary paragraphs, taking no extra height.
                let next_block = blocks.get(block_index + 1).or(next_after);
                let followed_by_list = matches!(
                    next_block.map(|next| &next.kind),
                    Some(BlockKind::ListItem { .. })
                );
                // A parent item's source range includes its nested children and any blank line after them.
                // When the next rendered block starts inside that range, the trailing blank line belongs
                // to the document after the whole subtree, not to the parent item, so it must not add
                // a visual line before the children.
                let child_follows =
                    next_block.is_some_and(|next| next.source.start < block.source.end);
                let blank_lines = if followed_by_list && !child_follows {
                    trailing_blank_lines(block, source)
                } else {
                    0
                };
                // Consecutive list items use the same line spacing as lines inside one paragraph;
                // leaving a list restores the normal block gap to the following block.
                let y_advance = if followed_by_list {
                    lines.len() as i32 * item_line_height + blank_lines as i32 * line_height
                } else {
                    line_height + lines.len().saturating_sub(1) as i32 * item_line_height + 6
                };
                // A list block also counts paragraph separators in its source range. If the end-of-block anchor is placed using all trailing newlines,
                // it would land below the new paragraph, becoming a ghost caret position "after the previous list".
                let anchor_baseline = if !followed_by_list && trailing >= 2 {
                    block_y + y_advance + line_height - TEXT_BASELINE_INSET
                } else {
                    first_baseline
                        + (lines.len() + trailing).saturating_sub(1) as i32 * item_line_height
                };
                if trailing > 0 || ends_with_empty_line(&lines) {
                    push_caret_anchor(
                        &mut result,
                        block_x + LIST_INDENT,
                        anchor_baseline,
                        pl_theme::body_font_size(),
                        block.source.end,
                    );
                }
                if !followed_by_list && trailing >= 2 {
                    // A list block's source range swallows the blank lines left when exiting it. Add anchors at those line starts,
                    // otherwise a caret offset inside the block would have no span and would fall back to the end of the list text.
                    let end = block.source.end.min(source.len());
                    let last_text_end = match &block.content {
                        BlockContent::Inlines(spans) => spans
                            .last()
                            .map(|span| span.source.end.min(end))
                            .unwrap_or(block.source.start.min(end)),
                        _ => end,
                    };
                    for (index, character) in source[last_text_end..end].char_indices() {
                        if character == '\n' {
                            let line_start = last_text_end + index + 1;
                            if line_start < end {
                                push_caret_anchor(
                                    &mut result,
                                    x,
                                    anchor_baseline,
                                    pl_theme::body_font_size(),
                                    line_start,
                                );
                            }
                        }
                    }
                }
                if let Some((pending_offset, line_index)) = pending_split {
                    push_pending_caret(
                        &mut result,
                        block_x + LIST_INDENT,
                        first_baseline,
                        item_line_height,
                        line_index,
                        pending_offset,
                        pl_theme::body_font_size(),
                    );
                }
                y += y_advance;
            }
            BlockKind::Quote => {
                visual = BlockVisual::Quote;
                let pending_here = env
                    .pending_hard_break
                    .filter(|_| pending_owner == Some(block_index));
                let mut lines = inlines(
                    block,
                    source,
                    block_width - QUOTE_INDENT as f32,
                    pl_theme::body_font_size(),
                    measurer,
                    0,
                );
                // Empty quote lines have no text; insert them back into the visual lines in source order so that blank lines between inline quotes push
                // the following paragraph down, instead of only adding height at the block end and letting the caret overlap the next line.
                let blanks = empty_quote_lines(block, source);
                let mut anchors: Vec<Vec<usize>> = vec![Vec::new(); lines.len()];
                for (index, blank) in blanks.iter().enumerate() {
                    let before = lines
                        .iter()
                        .take_while(|line| {
                            line.first()
                                .map_or(false, |piece| piece.source.start < blank.start)
                        })
                        .count()
                        + index;
                    lines.insert(before, Vec::new());
                    anchors.insert(before, vec![blank.start, blank.end]);
                }
                let pending_split = pending_here.and_then(|pending| {
                    let index = split_lines_at_pending(&mut lines, pending)?;
                    anchors.insert(index.min(anchors.len()), Vec::new());
                    Some((pending, index))
                });
                for (index, line) in lines.iter().enumerate() {
                    let baseline = y + (index as i32 + 1) * pl_theme::wysiwyg_line_height()
                        - TEXT_BASELINE_INSET;
                    push_pieces(
                        &mut result,
                        block_x + QUOTE_INDENT,
                        baseline,
                        line,
                        pl_theme::body_font_size(),
                    );
                    for offset in &anchors[index] {
                        push_caret_anchor(
                            &mut result,
                            block_x + QUOTE_INDENT,
                            baseline,
                            pl_theme::body_font_size(),
                            *offset,
                        );
                    }
                    if let Some(&end) = anchors[index].last() {
                        // A blank line has no text line to hit, so record its own hit region, avoiding a fallback to the whole quote block's
                        // source.end (before the marker), which would insert typed text before `> `.
                        result.empty_line_hits.push(EmptyLineHit {
                            y: y + index as i32 * pl_theme::wysiwyg_line_height(),
                            height: pl_theme::wysiwyg_line_height() + 6,
                            offset: end,
                        });
                    }
                }
                let trailing = if pending_split.is_some() {
                    0
                } else {
                    document_lines.trailing_source_lines(block, source)
                };
                let blank_at_block_end = blanks.iter().any(|blank| blank.start == block.source.end);
                // The empty quote line already has an anchor for the block-end offset; do not add another ghost anchor near the next line.
                if !blank_at_block_end && (trailing > 0 || ends_with_empty_line(&lines)) {
                    push_caret_anchor(
                        &mut result,
                        block_x + QUOTE_INDENT,
                        block_y + (lines.len() + trailing) as i32 * pl_theme::wysiwyg_line_height()
                            - TEXT_BASELINE_INSET,
                        pl_theme::body_font_size(),
                        block.source.end,
                    );
                }
                if let Some((pending_offset, line_index)) = pending_split {
                    push_pending_caret(
                        &mut result,
                        block_x + QUOTE_INDENT,
                        block_y + pl_theme::wysiwyg_line_height() - TEXT_BASELINE_INSET,
                        pl_theme::wysiwyg_line_height(),
                        line_index,
                        pending_offset,
                        pl_theme::body_font_size(),
                    );
                }
                y += lines.len() as i32 * pl_theme::wysiwyg_line_height() + 8;
            }
            BlockKind::Code => {
                // A mermaid block renders as a diagram when its source parses; otherwise
                // it falls through to the ordinary code-block path below.
                if let BlockContent::Code { lang, lines } = &block.content {
                    if lang.eq_ignore_ascii_case(pl_canvas::FENCE_LANG) && !lines.is_empty() {
                        if let Ok(scene) = pl_canvas::from_block_lines(lines) {
                            visual = BlockVisual::Canvas;
                            let preview = pl_canvas::CanvasPreview::from_scene(
                                &scene,
                                (block_width as f32 - DIAGRAM_PADDING as f32 * 2.0).max(240.0),
                            );
                            let preview_height = preview.height.ceil() as i32;
                            canvas = Some(Arc::new(preview));
                            push_caret_anchor(
                                &mut result,
                                block_x + 10,
                                y + DIAGRAM_PADDING + pl_theme::wysiwyg_line_height()
                                    - TEXT_BASELINE_INSET,
                                pl_theme::body_font_size(),
                                block.source.start.min(source.len()),
                            );
                            y += DIAGRAM_PADDING * 2 + preview_height + 6;
                            result.blocks.push(LaidBlock {
                                y: block_y,
                                height: (y - block_y).max(1),
                                x: block_x,
                                width: block_width as i32,
                                visual,
                                grid,
                                row_lines,
                                cells,
                                image,
                                mermaid,
                                canvas,
                                quote_bars,
                                source: block.source.clone(),
                                details_start: block.details_start,
                                details_summary: block.details_summary,
                                details_collapsed: block
                                    .details_start
                                    .is_some_and(|start| collapsed.contains(&start)),
                            });
                            continue;
                        }
                    }
                    if lang.eq_ignore_ascii_case("mermaid") && !lines.is_empty() {
                        let diagram_source = lines.join("\n");
                        if let Ok(diagram) = pl_mermaid::render(
                            &diagram_source,
                            block_width,
                            pl_theme::body_font_size(),
                            measurer,
                            &mermaid_theme(),
                        ) {
                            visual = BlockVisual::Diagram;
                            let diagram_height = diagram.height.ceil() as i32;
                            mermaid = Some(Arc::new(diagram));
                            push_caret_anchor(
                                &mut result,
                                block_x + 10,
                                y + DIAGRAM_PADDING + pl_theme::wysiwyg_line_height()
                                    - TEXT_BASELINE_INSET,
                                pl_theme::body_font_size(),
                                block.source.start.min(source.len()),
                            );
                            y += DIAGRAM_PADDING * 2 + diagram_height + 6;
                            result.blocks.push(LaidBlock {
                                y: block_y,
                                height: (y - block_y).max(1),
                                x: block_x,
                                width: block_width as i32,
                                visual,
                                grid,
                                row_lines,
                                cells,
                                image,
                                mermaid,
                                canvas,
                                quote_bars,
                                source: block.source.clone(),
                                details_start: block.details_start,
                                details_summary: block.details_summary,
                                details_collapsed: block
                                    .details_start
                                    .is_some_and(|start| collapsed.contains(&start)),
                            });
                            continue;
                        }
                    }
                }
                visual = BlockVisual::Code;
                let pending_here = env
                    .pending_hard_break
                    .filter(|_| pending_owner == Some(block_index));
                let mut lines = code_pieces(block, source, measurer);
                let pending_split = pending_here.and_then(|pending| {
                    split_lines_at_pending(&mut lines, pending).map(|index| (pending, index))
                });
                let language_range = code_block_language_range(source, block.source.start);
                let first_span = result.spans.len();
                for (index, line) in lines.iter().enumerate() {
                    push_pieces(
                        &mut result,
                        block_x + 10,
                        y + 22 + index as i32 * CODE_LINE_HEIGHT,
                        line,
                        pl_theme::body_font_size(),
                    );
                }
                // The language is drawn by the selector in `document.rs`, but its spans remain
                // in the layout so offsets on the info line still map to a caret position.
                if let Some(range) = language_range {
                    for span in &mut result.spans[first_span..] {
                        if !span.source.is_empty()
                            && span.source.start >= range.start
                            && span.source.end <= range.end
                        {
                            span.hidden = true;
                        }
                    }
                }
                if let Some((pending_offset, line_index)) = pending_split {
                    push_pending_caret(
                        &mut result,
                        block_x + 10,
                        block_y + 22,
                        CODE_LINE_HEIGHT,
                        line_index,
                        pending_offset,
                        pl_theme::body_font_size(),
                    );
                }
                y += lines.len() as i32 * CODE_LINE_HEIGHT + 30;
            }
            BlockKind::Rule => {
                visual = BlockVisual::Rule;
                y += 26;
            }
            BlockKind::Table => {
                visual = BlockVisual::Table;
                let BlockContent::Table {
                    header,
                    header_sources,
                    rows,
                    row_sources,
                } = &block.content
                else {
                    y += 8;
                    continue;
                };
                let columns = header
                    .first()
                    .map(Vec::len)
                    .or_else(|| rows.first().map(Vec::len))
                    .unwrap_or(0);
                if columns == 0 {
                    y += 8;
                    continue;
                }
                let font = pl_theme::body_font_size();
                let cell_bounds = CaretBounds::new(font);
                let cell_baseline_offset =
                    (TABLE_ROW_HEIGHT - cell_bounds.height()).max(0) / 2 - cell_bounds.top;
                let mut widths = vec![0.0f32; columns];
                for row in header.iter().chain(rows.iter()) {
                    for (index, cell) in row.iter().enumerate().take(columns) {
                        let text: String = cell.iter().map(|span| span.text.as_str()).collect();
                        widths[index] = widths[index].max(measurer.measure(&text, font, None));
                    }
                }
                for width in &mut widths {
                    *width = (*width + TABLE_CELL_PADDING as f32 * 2.0).max(80.0);
                }
                let total: f32 = widths.iter().sum();
                if total > block_width {
                    let ratio = block_width / total;
                    for width in &mut widths {
                        *width *= ratio;
                    }
                }
                let mut boundary = 0;
                for width in &widths {
                    boundary += width.round().max(1.0) as i32;
                    grid.push(boundary);
                }
                table_width = Some(boundary);
                let mut row_y = y;
                row_lines.push(0);
                for (row_index, row) in header.iter().chain(rows.iter()).enumerate() {
                    let mut wrapped = Vec::with_capacity(columns);
                    for (index, cell) in row.iter().enumerate().take(columns) {
                        let cell_width =
                            (grid[index] - if index == 0 { 0 } else { grid[index - 1] }) as f32;
                        wrapped.push(wrap_spans(
                            cell,
                            source,
                            (cell_width - TABLE_CELL_PADDING as f32 * 2.0).max(1.0),
                            font,
                            measurer,
                        ));
                    }
                    let line_count = wrapped.iter().map(Vec::len).max().unwrap_or(1).max(1);
                    let row_height = line_count as i32 * TABLE_ROW_HEIGHT;
                    for (index, lines) in wrapped.iter().enumerate() {
                        let left = if index == 0 { 0 } else { grid[index - 1] };
                        let cell_x = block_x + left;
                        let cell_source = if row_index < header.len() {
                            header_sources
                                .get(row_index)
                                .and_then(|sources| sources.get(index))
                        } else {
                            row_sources
                                .get(row_index - header.len())
                                .and_then(|sources| sources.get(index))
                        }
                        .cloned()
                        .unwrap_or_else(|| block.source.clone());
                        let text_x = cell_x + TABLE_CELL_PADDING;
                        let content_height = lines.len().max(1) as i32 * TABLE_ROW_HEIGHT;
                        let baseline =
                            row_y + (row_height - content_height) / 2 + cell_baseline_offset;
                        let mut has_text = false;
                        for (line_index, line) in lines.iter().enumerate() {
                            has_text |= !line.is_empty();
                            push_pieces(
                                &mut result,
                                text_x,
                                baseline + line_index as i32 * TABLE_ROW_HEIGHT,
                                line,
                                font,
                            );
                        }
                        if !has_text {
                            push_caret_anchor(
                                &mut result,
                                text_x,
                                baseline,
                                font,
                                cell_source.start.min(source.len()),
                            );
                        }
                        cells.push(LaidTableCell {
                            rect: RectI::new(
                                cell_x,
                                row_y,
                                (grid[index] - left).max(1),
                                row_height,
                            ),
                            source: cell_source,
                        });
                    }
                    row_y += row_height;
                    row_lines.push(row_y - y);
                }
                y = row_y + TABLE_BOTTOM_GAP;
            }
            BlockKind::Image => {
                visual = BlockVisual::Image;
                let BlockContent::Image { alt, dest } = &block.content else {
                    y += 8;
                    continue;
                };
                image = crate::image_key(dest, image_dirs, allow_remote)
                    .and_then(|key| crate::cached_image_key(&key));
                let (_image_width, image_height) = image
                    .as_ref()
                    .map(|bitmap| image_draw_size(bitmap, block_width as i32))
                    .unwrap_or((0, 0));
                let alt_width = measurer.measure(alt, pl_theme::body_font_size(), None);
                result.spans.push(LaidSpan {
                    x: block_x + 10,
                    baseline: y + image_height + 18,
                    width: alt_width,
                    font_size: pl_theme::body_font_size(),
                    source: block.source.clone(),
                    text: alt.clone(),
                    style: SpanStyle::PLAIN,
                    color: None,
                    chars: vec![LaidChar {
                        x: 0.0,
                        width: alt_width,
                        source: block.source.clone(),
                    }],
                    math: None,
                    hidden: false,
                });
                y += if image.is_some() {
                    image_height + 30
                } else {
                    56
                };
            }
            BlockKind::Math => {
                let BlockContent::Math { tex } = &block.content else {
                    y += 8;
                    continue;
                };
                let font = pl_theme::body_font_size() * 1.15;
                let math = pl_math::layout_display(tex, font, measurer);
                let ascent = math.ascent.ceil() as i32;
                let descent = math.descent.ceil() as i32;
                let baseline = y + ascent + 12;
                let x = block_x + ((block_width - math.width) * 0.5).max(0.0).round() as i32;
                result.spans.push(LaidSpan {
                    x,
                    baseline,
                    width: math.width,
                    font_size: font,
                    source: block.source.clone(),
                    text: tex.clone(),
                    style: SpanStyle::PLAIN,
                    color: None,
                    chars: vec![LaidChar {
                        x: 0.0,
                        width: math.width,
                        source: block.source.clone(),
                    }],
                    math: Some(math),
                    hidden: false,
                });
                push_caret_anchor(
                    &mut result,
                    x,
                    baseline,
                    font,
                    block.source.end.min(source.len()),
                );
                y += ascent + descent + 24;
            }
        }

        result.blocks.push(LaidBlock {
            y: block_y,
            height: (y - block_y).max(1),
            x: block_x,
            width: table_width.unwrap_or(block_width as i32),
            visual,
            grid,
            row_lines,
            cells,
            image,
            mermaid,
            canvas,
            quote_bars,
            source: block.source.clone(),
            details_start: block.details_start,
            details_summary: block.details_summary,
            details_collapsed: block
                .details_start
                .is_some_and(|start| collapsed.contains(&start)),
        });
    }

    // CommonMark does not parse blank lines into blocks; the editor lays out only empty paragraphs as visible lines, keeping a caret anchor for paragraph separators.
    while blank_index < blank_offsets.len() {
        let blank = blank_offsets[blank_index];
        if blank.visible {
            push_empty_line(
                &mut result,
                x,
                &mut y,
                max_width.max(80.0) as i32,
                blank,
                source,
                measurer,
            );
        } else {
            push_hidden_blank_anchor(&mut result, x, y, blank.offset);
        }
        if let Some(pending) = env
            .pending_hard_break
            .filter(|pending| *pending >= blank.offset && *pending <= blank.end)
        {
            push_pending_blank_line(&mut result, x, &mut y, pending);
        }
        blank_index += 1;
    }

    result.height = (y - start_y).max(0);
    result
}

/// Footnote references and definition labels act as jump links between the two.
fn push_footnote_hits(result: &mut DocLayout) {
    let line_height = pl_theme::wysiwyg_line_height();
    let paragraph_line_height = pl_theme::wysiwyg_paragraph_line_height();
    for span in &result.spans {
        let (Some(role), Some(target)) = (span.style.footnote, span.style.footnote_target) else {
            continue;
        };
        let step = if span.font_size <= pl_theme::body_font_size() + 1.0 {
            paragraph_line_height
        } else {
            line_height
        };
        let rect = RectI::new(
            span.x,
            span.baseline - step + TEXT_BASELINE_INSET,
            span.width.max(4.0).ceil() as i32,
            step,
        );
        result
            .footnote_hits
            .push(FootnoteHit { rect, target, role });
    }
}

/// Render one Mermaid diagram layout into draw commands. Shape coordinates are relative
/// to the diagram box origin `(origin_x, origin_y)`; fills are emitted in model order
/// (pie slices and legend swatches before their labels), and text labels are centered
/// on their anchor x using the live text measurer.
fn draw_mermaid_diagram(
    frame: &mut Frame,
    origin_x: i32,
    origin_y: i32,
    diagram: &pl_mermaid::MermaidLayout,
    measurer: &mut dyn TextMeasurer,
) {
    let offset_x = origin_x as f32;
    let offset_y = origin_y as f32;
    let offset_points = |points: &[(f32, f32)]| -> Vec<(f32, f32)> {
        points
            .iter()
            .map(|(x, y)| (x + offset_x, y + offset_y))
            .collect()
    };
    for shape in &diagram.shapes {
        match shape {
            pl_mermaid::Shape::Rect {
                x,
                y,
                width,
                height,
                radius,
                fill,
                stroke,
                thickness,
            } => {
                let rect = RectI::new(
                    (offset_x + x).round() as i32,
                    (offset_y + y).round() as i32,
                    width.round().max(1.0) as i32,
                    height.round().max(1.0) as i32,
                );
                if let Some(color) = fill {
                    frame.round_rect(rect, radius.round().max(0.0) as i32, *color);
                }
                if let Some(color) = stroke {
                    let (x0, y0) = (rect.x as f32, rect.y as f32);
                    let (x1, y1) = (rect.right() as f32, rect.bottom() as f32);
                    for ((ax, ay), (bx, by)) in [
                        ((x0, y0), (x1, y0)),
                        ((x1, y0), (x1, y1)),
                        ((x1, y1), (x0, y1)),
                        ((x0, y1), (x0, y0)),
                    ] {
                        frame.smooth_line(ax, ay, bx, by, *thickness, *color);
                    }
                }
            }
            pl_mermaid::Shape::Ellipse { .. }
            | pl_mermaid::Shape::Diamond { .. }
            | pl_mermaid::Shape::Polygon { .. } => {
                if let (Some(points), Some(color)) = (shape.fill_points(), shape_fill(shape)) {
                    frame.fill_polygon(&offset_points(&points), color);
                }
                if let Some(color) = shape_stroke(shape) {
                    for ((x0, y0), (x1, y1)) in shape.stroke_segments() {
                        frame.smooth_line(
                            x0 + offset_x,
                            y0 + offset_y,
                            x1 + offset_x,
                            y1 + offset_y,
                            shape_thickness(shape),
                            color,
                        );
                    }
                }
            }
            pl_mermaid::Shape::Polyline {
                points,
                thickness,
                dash,
                color,
                arrow,
            } => {
                let points = offset_points(points);
                for ((x0, y0), (x1, y1)) in dash_segments(&points, *dash) {
                    frame.smooth_line(x0, y0, x1, y1, *thickness, *color);
                }
                draw_arrow_head(frame, &points, *arrow, *color);
            }
        }
    }
    for label in &diagram.texts {
        let width = measurer.measure(&label.text, label.font_size, None);
        let x = (offset_x + label.x - width / 2.0).round() as i32;
        let baseline = (offset_y + label.baseline).round() as i32;
        frame.text_styled(
            x,
            baseline,
            label.text.clone(),
            label.font_size,
            label.color,
            None,
            if label.bold { BOLD_WEIGHT } else { 0 },
            false,
        );
    }
}

/// Interior fill color of a diagram shape.
fn shape_fill(shape: &pl_mermaid::Shape) -> Option<Color> {
    match shape {
        pl_mermaid::Shape::Rect { fill, .. }
        | pl_mermaid::Shape::Ellipse { fill, .. }
        | pl_mermaid::Shape::Diamond { fill, .. }
        | pl_mermaid::Shape::Polygon { fill, .. } => *fill,
        pl_mermaid::Shape::Polyline { .. } => None,
    }
}

/// Outline color of a diagram shape.
fn shape_stroke(shape: &pl_mermaid::Shape) -> Option<Color> {
    match shape {
        pl_mermaid::Shape::Rect { stroke, .. }
        | pl_mermaid::Shape::Ellipse { stroke, .. }
        | pl_mermaid::Shape::Diamond { stroke, .. }
        | pl_mermaid::Shape::Polygon { stroke, .. } => *stroke,
        pl_mermaid::Shape::Polyline { .. } => None,
    }
}

/// Stroke thickness of a fillable diagram shape.
fn shape_thickness(shape: &pl_mermaid::Shape) -> f32 {
    match shape {
        pl_mermaid::Shape::Rect { thickness, .. }
        | pl_mermaid::Shape::Ellipse { thickness, .. }
        | pl_mermaid::Shape::Diamond { thickness, .. }
        | pl_mermaid::Shape::Polygon { thickness, .. } => *thickness,
        pl_mermaid::Shape::Polyline { .. } => 1.4,
    }
}

/// Split a polyline into stroke segments; dashed lines are cut into dash/gap pieces.
fn dash_segments(points: &[(f32, f32)], dash: Option<(f32, f32)>) -> Vec<((f32, f32), (f32, f32))> {
    let Some((dash_length, gap_length)) = dash else {
        return points
            .windows(2)
            .map(|window| (window[0], window[1]))
            .collect();
    };
    let mut segments = Vec::new();
    for window in points.windows(2) {
        let (ax, ay) = window[0];
        let (bx, by) = window[1];
        let length = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt();
        if length < 0.01 {
            continue;
        }
        let unit = ((bx - ax) / length, (by - ay) / length);
        let mut walked = 0.0f32;
        let mut drawing = true;
        while walked < length {
            let piece = (length - walked).min(if drawing { dash_length } else { gap_length });
            let start = (ax + unit.0 * walked, ay + unit.1 * walked);
            let end = (
                ax + unit.0 * (walked + piece),
                ay + unit.1 * (walked + piece),
            );
            if drawing {
                segments.push((start, end));
            }
            walked += piece;
            drawing = !drawing;
        }
    }
    segments
}

/// Draw an arrow head at the last point of a polyline, oriented along its final segment.
fn draw_arrow_head(
    frame: &mut Frame,
    points: &[(f32, f32)],
    arrow: pl_mermaid::ArrowHead,
    color: Color,
) {
    let Some((tail, tip)) =
        (points.len() >= 2).then(|| (points[points.len() - 2], points[points.len() - 1]))
    else {
        return;
    };
    let mut dir = (tip.0 - tail.0, tip.1 - tail.1);
    let length = (dir.0.powi(2) + dir.1.powi(2)).sqrt();
    if length < 0.01 {
        return;
    }
    dir = (dir.0 / length, dir.1 / length);
    let perp = (-dir.1, dir.0);
    let head = 8.0f32;
    let half = 3.5f32;
    match arrow {
        pl_mermaid::ArrowHead::None => {}
        pl_mermaid::ArrowHead::Normal => {
            let base = (tip.0 - dir.0 * head, tip.1 - dir.1 * head);
            frame.fill_polygon(
                &[
                    tip,
                    (base.0 + perp.0 * half, base.1 + perp.1 * half),
                    (base.0 - perp.0 * half, base.1 - perp.1 * half),
                ],
                color,
            );
        }
        pl_mermaid::ArrowHead::Open => {
            let base = (tip.0 - dir.0 * head, tip.1 - dir.1 * head);
            frame.smooth_line(
                tip.0,
                tip.1,
                base.0 + perp.0 * half,
                base.1 + perp.1 * half,
                1.4,
                color,
            );
            frame.smooth_line(
                tip.0,
                tip.1,
                base.0 - perp.0 * half,
                base.1 - perp.1 * half,
                1.4,
                color,
            );
        }
        pl_mermaid::ArrowHead::Cross => {
            frame.smooth_line(
                tip.0 - dir.0 * 4.0 + perp.0 * 4.0,
                tip.1 - dir.1 * 4.0 + perp.1 * 4.0,
                tip.0 + dir.0 * 4.0 - perp.0 * 4.0,
                tip.1 + dir.1 * 4.0 - perp.1 * 4.0,
                1.6,
                color,
            );
            frame.smooth_line(
                tip.0 - dir.0 * 4.0 - perp.0 * 4.0,
                tip.1 - dir.1 * 4.0 - perp.1 * 4.0,
                tip.0 + dir.0 * 4.0 + perp.0 * 4.0,
                tip.1 + dir.1 * 4.0 + perp.1 * 4.0,
                1.6,
                color,
            );
        }
        pl_mermaid::ArrowHead::Circle => {
            let segments = 14;
            let points: Vec<(f32, f32)> = (0..segments)
                .map(|index| {
                    let angle = std::f32::consts::TAU * index as f32 / segments as f32;
                    (tip.0 + 3.2 * angle.cos(), tip.1 + 3.2 * angle.sin())
                })
                .collect();
            frame.fill_polygon(&points, color);
        }
    }
}

/// Images are shown at their original size; they are scaled down proportionally when exceeding the available width or maximum height, never scaled up.
fn image_draw_size(image: &RgbaImage, available_width: i32) -> (i32, i32) {
    let natural_width = image.width.max(1) as f32;
    let natural_height = image.height.max(1) as f32;
    let scale = (available_width.max(1) as f32 / natural_width)
        .min(IMAGE_MAX_HEIGHT as f32 / natural_height)
        .min(1.0);
    (
        (natural_width * scale).round().max(1.0) as i32,
        (natural_height * scale).round().max(1.0) as i32,
    )
}

/// Zero-width caret anchor: allows the caret to be placed on blank lines and empty content blocks.
fn push_caret_anchor(result: &mut DocLayout, x: i32, baseline: i32, font_size: f32, offset: usize) {
    result.spans.push(LaidSpan {
        x,
        baseline,
        width: 0.0,
        font_size,
        source: offset..offset,
        text: String::new(),
        style: SpanStyle::PLAIN,
        color: None,
        chars: vec![LaidChar {
            x: 0.0,
            width: 0.0,
            source: offset..offset,
        }],
        math: None,
        hidden: false,
    });
}

/// A paragraph separator takes no height but still provides a caret anchor for its source offset, so the caret never lands where there is no anchor.
fn push_hidden_blank_anchor(result: &mut DocLayout, x: i32, y: i32, offset: usize) {
    push_caret_anchor(
        result,
        x,
        y + pl_theme::wysiwyg_line_height() - TEXT_BASELINE_INSET,
        pl_theme::body_font_size(),
        offset,
    );
}

/// Append a blank line: the zero-width character provides the caret anchor, and the block provides hit testing and content height.
fn push_empty_line(
    result: &mut DocLayout,
    x: i32,
    y: &mut i32,
    width: i32,
    blank: BlankLine,
    source: &str,
    measurer: &mut dyn TextMeasurer,
) {
    let baseline = *y + pl_theme::wysiwyg_line_height() - TEXT_BASELINE_INSET;
    // If a blank line contains real spaces, emit characters so the caret can stop at the end of those spaces.
    if blank.end > blank.offset {
        if let Some(text) = source.get(blank.offset..blank.end) {
            let piece = piece_from_text(text, blank.offset, SpanStyle::PLAIN, measurer);
            push_pieces(result, x, baseline, &[piece], pl_theme::body_font_size());
        }
    }
    push_caret_anchor(
        result,
        x,
        baseline,
        pl_theme::body_font_size(),
        blank.offset,
    );
    result.blocks.push(LaidBlock {
        y: *y,
        height: pl_theme::wysiwyg_line_height() + 6,
        x,
        width,
        visual: BlockVisual::Text,
        grid: Vec::new(),
        row_lines: Vec::new(),
        cells: Vec::new(),
        image: None,
        mermaid: None,
        canvas: None,
        quote_bars: Vec::new(),
        source: blank.offset..blank.offset,
        details_start: None,
        details_summary: false,
        details_collapsed: false,
    });
    *y += pl_theme::wysiwyg_line_height() + 6;
}

/// Start offsets of blank source lines inside `block` plus its trailing hard-break continuation
/// lines, in source order, used to anchor zero-width carets on empty visual lines.
fn empty_line_offsets(
    block: &pl_markdown::RenderBlock,
    source: &str,
    continuations: &[usize],
) -> Vec<usize> {
    let start = block.source.start.min(source.len());
    let end = block.source.end.min(source.len());
    let inside = &source[start..end];
    let mut offsets: Vec<usize> = pl_core::source_lines::lines(inside)
        .filter(|line| line.is_blank(inside) && line.start < inside.len())
        .map(|line| start + line.start)
        .collect();
    offsets.extend_from_slice(continuations);
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

/// The parser drops trailing spaces from inline spans, but those bytes still belong to the block's source.
/// Emit matching zero-width styled characters so the caret can land after the spaces (otherwise no character can be hit).
fn append_trailing_space_pieces(
    lines: &mut Vec<Vec<Piece>>,
    block: &pl_markdown::RenderBlock,
    source: &str,
    font: f32,
    measurer: &mut dyn TextMeasurer,
) {
    let BlockContent::Inlines(spans) = &block.content else {
        return;
    };
    if spans.is_empty() {
        return;
    }
    let end = block.source.end.min(source.len());
    let covered = lines
        .iter()
        .flatten()
        .filter_map(|piece| piece.chars.last().map(|ch| ch.source.end))
        .max()
        .unwrap_or(block.source.start);
    if covered >= end {
        return;
    }
    let tail = &source[covered..end];
    let space_bytes = tail
        .bytes()
        .take_while(|byte| *byte == b' ' || *byte == b'\t')
        .count();
    if space_bytes == 0 {
        return;
    }
    let Some(last_line) = lines.last_mut() else {
        return;
    };
    let mut chars = Vec::new();
    for (index, ch) in tail[..space_bytes].char_indices() {
        let text = ch.to_string();
        chars.push(StyledChar {
            text,
            source: covered + index..covered + index + ch.len_utf8(),
            width: measurer.measure(&ch.to_string(), font, None),
            style: SpanStyle::PLAIN,
            color: None,
            math: None,
        });
    }
    last_line.extend(group_chars(&chars));
}

fn inlines(
    block: &pl_markdown::RenderBlock,
    source: &str,
    max_width: f32,
    font: f32,
    measurer: &mut dyn TextMeasurer,
    continuation_count: usize,
) -> Vec<Vec<Piece>> {
    let mut lines = match &block.content {
        BlockContent::Inlines(spans) => wrap_spans(spans, source, max_width, font, measurer),
        BlockContent::Code { lang, lines } => {
            let mut text = if lang.is_empty() {
                String::new()
            } else {
                format!("{lang}\n")
            };
            for line in lines {
                text.push_str(line);
                text.push('\n');
            }
            let span = InlineSpan {
                text,
                style: SpanStyle {
                    code: true,
                    ..SpanStyle::PLAIN
                },
                source: block.source.clone(),
                emoji: false,
                footnote_label: None,
            };
            wrap_spans(&[span], source, max_width, font, measurer)
        }
        _ => Vec::new(),
    };
    append_trailing_space_pieces(&mut lines, block, source, font, measurer);
    // A soft wrap immediately followed by a blank line at the end of a block is only a paragraph separator and takes no visual line; empty paragraphs are handled by blank-line layout.
    if matches!(&block.content, BlockContent::Inlines(_))
        && source
            .get(block.source.end..)
            .map_or(false, |rest| rest.starts_with('\n'))
        && ends_with_empty_line(&lines)
    {
        lines.pop();
    }
    for _ in 0..continuation_count {
        lines.push(Vec::new());
    }
    lines
}

/// Offset of the fence marker after leading whitespace and blockquote markers, plus the
/// remainder of the line. Fences nested in blockquotes open like `` > ```rust ``.
fn fence_prefix_offset(line: &str) -> Option<(usize, &str)> {
    let mut offset = 0usize;
    loop {
        let rest = line[offset..].trim_start();
        offset += line[offset..].len() - rest.len();
        if rest.starts_with("```") || rest.starts_with("~~~") {
            return Some((offset, rest));
        }
        // A blockquote marker is `>` optionally followed by one space or tab.
        let after_marker = rest.strip_prefix('>')?;
        offset += 1;
        let after_space = after_marker
            .strip_prefix(|marker: char| marker == ' ' || marker == '\t')
            .unwrap_or(after_marker);
        offset += after_marker.len() - after_space.len();
    }
}

/// Byte range of the info string on a fenced code block's opening line.
pub fn code_block_language_range(source: &str, block_start: usize) -> Option<Range<usize>> {
    let start = block_start.min(source.len());
    let line_start = source[..start].rfind('\n').map_or(0, |index| index + 1);
    let line_end = source[line_start..]
        .find('\n')
        .map_or(source.len(), |index| line_start + index);
    let line = &source[line_start..line_end];
    let (marker_offset, _) = fence_prefix_offset(line)?;
    let info_start = line_start + marker_offset + 3;
    let info = &source[info_start..line_end];
    Some(info_start..info_start + info.trim_end().len())
}

/// Display language of a fenced code block; blocks without an info string use `text`.
pub fn code_block_language(source: &str, block_start: usize) -> Option<String> {
    let range = code_block_language_range(source, block_start)?;
    let language = source[range]
        .split_whitespace()
        .next()
        .unwrap_or("text")
        .to_owned();
    Some(language)
}

/// Plain text of a fenced code block, excluding the fence lines and language info string.
pub fn code_block_text(source: &str, block_start: usize) -> Option<String> {
    let range = code_block_language_range(source, block_start)?;
    let line_start = source[..range.start]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let opening_end = source[line_start..]
        .find('\n')
        .map_or(source.len(), |index| line_start + index);
    let opening = &source[line_start..opening_end];
    let (_, fence) = fence_prefix_offset(opening)?;
    let marker = if fence.starts_with("~~~") {
        "~~~"
    } else {
        "```"
    };
    let body_start = (opening_end + 1).min(source.len());
    let mut body_end = source.len();
    let mut offset = body_start;
    while offset <= source.len() {
        let line_end = source[offset..]
            .find('\n')
            .map_or(source.len(), |index| offset + index);
        let line = &source[offset..line_end];
        let closing = fence_prefix_offset(line)
            .is_some_and(|(_, fence)| fence.starts_with(marker) && fence[3..].trim().is_empty());
        if closing {
            body_end = offset;
            break;
        }
        if line_end == source.len() {
            break;
        }
        offset = line_end + 1;
    }
    let body = source.get(body_start..body_end)?;
    let text = body
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .map(strip_quote_markers)
        .collect::<Vec<_>>()
        .join("\n");
    Some(text.trim_end_matches('\n').to_owned())
}

/// Strip leading whitespace and blockquote markers (`> `) from a source line nested in a quote.
fn strip_quote_markers(line: &str) -> &str {
    let mut rest = line;
    loop {
        let trimmed = rest.trim_start();
        let Some(after_marker) = trimmed.strip_prefix('>') else {
            return trimmed;
        };
        rest = after_marker
            .strip_prefix(|marker: char| marker == ' ' || marker == '\t')
            .unwrap_or(after_marker);
    }
}

fn code_pieces(
    block: &pl_markdown::RenderBlock,
    source: &str,
    measurer: &mut dyn TextMeasurer,
) -> Vec<Vec<Piece>> {
    let BlockContent::Code { lang, lines } = &block.content else {
        return Vec::new();
    };
    let style = SpanStyle {
        code: true,
        ..SpanStyle::PLAIN
    };
    let mut result = Vec::new();
    if !lang.is_empty() {
        let offset = block.source.start + locate_text(source, &block.source, lang);
        result.push(vec![piece_from_text(lang, offset, style, measurer)]);
    }
    // Highlight the whole block at once so multi-line strings and block comments can carry their lexical state across lines.
    let tokens = highlight(&lines.join("\n"), lang);
    let mut line_start = 0;
    for line in lines {
        let offset = block.source.start + locate_text(source, &block.source, line);
        let colors = colors_for_line(&tokens, line_start, line.len());
        result.push(pieces_from_text(line, offset, style, measurer, &colors));
        line_start += line.len() + 1;
    }
    result
}

fn piece_from_text(
    text: &str,
    offset: usize,
    style: SpanStyle,
    measurer: &mut dyn TextMeasurer,
) -> Piece {
    pieces_from_text(text, offset, style, measurer, &[])
        .into_iter()
        .next()
        .unwrap_or(Piece {
            text: String::new(),
            style,
            source: offset..offset,
            width: 0.0,
            color: None,
            chars: Vec::new(),
            math: None,
        })
}

/// Split consecutive characters where the color changes; adjacent characters of the same token are merged into one text draw command.
fn pieces_from_text(
    text: &str,
    offset: usize,
    style: SpanStyle,
    measurer: &mut dyn TextMeasurer,
    colors: &[Option<Color>],
) -> Vec<Piece> {
    let mut result = Vec::new();
    let mut piece: Option<Piece> = None;
    for (index, ch) in text.char_indices() {
        let color = colors.get(index).copied().flatten();
        if piece
            .as_ref()
            .map_or(false, |existing| existing.color != color)
        {
            if let Some(finished) = piece.take() {
                result.push(finished);
            }
        }
        let character = StyledChar {
            text: ch.to_string(),
            source: offset + index..offset + index + ch.len_utf8(),
            width: measurer.measure(&ch.to_string(), pl_theme::body_font_size(), None),
            style,
            color,
            math: None,
        };
        if let Some(existing) = piece.as_mut() {
            existing.push(&character);
        } else {
            piece = Some(Piece::from_char(&character));
        }
    }
    if let Some(finished) = piece {
        result.push(finished);
    }
    result
}

fn wrap_spans(
    spans: &[InlineSpan],
    source: &str,
    max_width: f32,
    font: f32,
    measurer: &mut dyn TextMeasurer,
) -> Vec<Vec<Piece>> {
    let mut paragraphs: Vec<Vec<StyledChar>> = vec![Vec::new()];
    for span in spans {
        if span.style.math {
            let math = pl_math::layout(&span.text, font, measurer);
            let width = math.width;
            paragraphs
                .last_mut()
                .expect("paragraph exists")
                .push(StyledChar {
                    text: span.text.clone(),
                    source: span.source.clone(),
                    width,
                    style: span.style,
                    color: None,
                    math: Some(math),
                });
            continue;
        }
        let base = if span.emoji {
            span.source.start
        } else {
            span.source.start + locate_text(source, &span.source, &span.text)
        };
        for (index, character) in span.text.char_indices() {
            if character == '\n' || character == '\r' {
                paragraphs.push(Vec::new());
                continue;
            }
            let text = character.to_string();
            let width = measurer.measure(&text, effective_font_size(font, span.style), None);
            let char_source = if span.emoji {
                if index == 0 {
                    span.source.clone()
                } else {
                    span.source.end..span.source.end
                }
            } else {
                base + index..base + index + character.len_utf8()
            };
            let color = span
                .style
                .color
                .map(|color| Color::new(color.r, color.g, color.b, color.a));
            paragraphs
                .last_mut()
                .expect("paragraph exists")
                .push(StyledChar {
                    text,
                    source: char_source,
                    width,
                    style: span.style,
                    color,
                    math: None,
                });
        }
    }

    let mut lines = Vec::new();
    for paragraph in paragraphs {
        let mut current = paragraph;
        loop {
            let width: f32 = current.iter().map(|character| character.width).sum();
            if width <= max_width || current.len() <= 1 {
                lines.push(group_chars(&current));
                break;
            }
            let split = split_index(&current, max_width);
            let tail = current.split_off(split);
            lines.push(group_chars(&current));
            current = tail;
        }
    }
    lines
}

fn group_chars(chars: &[StyledChar]) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    for character in chars {
        let append = pieces.last().map_or(false, |piece| {
            piece.math.is_none()
                && piece.style == character.style
                && piece.color == character.color
                && piece.source.end == character.source.start
        });
        if append {
            pieces.last_mut().expect("piece exists").push(character);
        } else {
            pieces.push(Piece::from_char(character));
        }
    }
    pieces
}

fn split_index(chars: &[StyledChar], max_width: f32) -> usize {
    let mut width = 0.0f32;
    let mut last_fit_break = 0usize;
    for (index, character) in chars.iter().enumerate() {
        if width + character.width > max_width {
            break;
        }
        width += character.width;
        if is_break_after(&character.text) {
            last_fit_break = index + 1;
        }
    }
    if last_fit_break > 0 {
        return last_fit_break;
    }

    let mut width = 0.0f32;
    let mut fit = 0usize;
    for (index, character) in chars.iter().enumerate() {
        if width + character.width > max_width {
            break;
        }
        width += character.width;
        fit = index + 1;
    }
    fit.clamp(1, chars.len().saturating_sub(1)).max(1)
}

fn is_break_after(text: &str) -> bool {
    text.chars().next().map_or(false, |character| {
        character.is_whitespace()
            || matches!(
                character as u32,
                0x2014..=0x2015 | 0x3000..=0x303f | 0x3400..=0x9fff | 0xf900..=0xfaff | 0xff00..=0xffef
            )
    })
}

fn push_pieces(result: &mut DocLayout, x: i32, baseline: i32, pieces: &[Piece], base_font: f32) {
    let mut advance = 0.0f32;
    for piece in pieces {
        let mut char_x = 0.0f32;
        let mut chars = Vec::with_capacity(piece.chars.len());
        for character in &piece.chars {
            chars.push(LaidChar {
                x: char_x,
                width: character.width,
                source: character.source.clone(),
            });
            char_x += character.width;
        }
        result.spans.push(LaidSpan {
            x: x + advance.round() as i32,
            baseline: baseline + style_baseline_offset(piece.style, base_font),
            width: piece.width,
            font_size: effective_font_size(base_font, piece.style),
            source: piece.source.clone(),
            text: piece.text.clone(),
            style: piece.style,
            color: piece.color,
            chars,
            math: piece.math.clone(),
            hidden: false,
        });
        advance += piece.width;
    }
}

fn effective_font_size(base: f32, style: SpanStyle) -> f32 {
    let mut size = if style.sub || style.sup {
        base * 0.72
    } else {
        base
    };
    if style.bold && style.weight == 0 {
        size += 0.5;
    }
    size
}

/// Offsets of HTML subscript and superscript relative to the normal baseline: subscripts sink, superscripts rise.
fn style_baseline_offset(style: SpanStyle, base: f32) -> i32 {
    if style.sub {
        (base * 0.22).round() as i32
    } else if style.sup {
        -(base * 0.30).round() as i32
    } else {
        0
    }
}

fn style_color(style: SpanStyle) -> Color {
    if let Some(color) = style.color {
        Color::new(color.r, color.g, color.b, color.a)
    } else if style.link {
        pl_theme::LINK
    } else if style.code {
        pl_theme::CODE
    } else if style.bold {
        pl_theme::TEXT
    } else {
        pl_theme::TEXT_SECONDARY
    }
}

/// Draw backgrounds over positioned glyphs for a source byte range; selection and search hits share the same geometry.
fn highlight_ranges(
    frame: &mut Frame,
    layout: &DocLayout,
    ranges: &[(usize, usize)],
    color: Color,
    y_offset: i32,
    visible_top: i32,
    visible_bottom: i32,
    insert: Option<PreeditInsert>,
) {
    let source_len = layout
        .spans
        .iter()
        .map(|span| span.source.end)
        .chain(layout.blocks.iter().map(|block| block.source.end))
        .max()
        .unwrap_or(0);
    let hl_ranges: Vec<HighlightRange> = ranges
        .iter()
        .map(|&(start, end)| HighlightRange { start, end, color })
        .collect();
    // Collect spans sharing the same vertical band so contiguous text across styled runs is
    // painted as one unbroken highlight instead of leaving seams at rounded span boundaries.
    let mut bands: Vec<((i32, i32), Vec<HighlightSpan>)> = Vec::new();
    for span in &layout.spans {
        if span.hidden {
            continue;
        }
        let baseline = span.baseline + y_offset;
        if baseline < visible_top || baseline > visible_bottom {
            continue;
        }
        let bounds = CaretBounds::text_band(span.font_size);
        if span.width <= 0.0 {
            // A blank line is a zero-width anchor: when the range covers that offset, draw a space-wide background so the selection is visible.
            let width = (span.font_size * 0.5).round().max(4.0) as i32;
            for character in &span.chars {
                if character.source.start != character.source.end {
                    continue;
                }
                let offset = character.source.start;
                let covered = ranges.iter().any(|&(start, end)| {
                    end > start
                        && start <= offset
                        && (offset < end || (offset == source_len && offset == end))
                });
                if !covered {
                    continue;
                }
                let shift = insert.map_or(0, |insert| insert.shift_for_char(span.baseline, offset));
                frame.rect(
                    RectI::new(
                        span.x + character.x.round() as i32 + shift,
                        baseline + bounds.top,
                        width,
                        bounds.height(),
                    ),
                    color,
                );
            }
            continue;
        }
        if span.text.is_empty() {
            continue;
        }
        let hl_spans: Vec<HighlightSpan> = span
            .chars
            .iter()
            .filter(|character| {
                character.width > 0.0 && character.source.start < character.source.end
            })
            .map(|character| HighlightSpan {
                x: span.x as f32
                    + character.x
                    + insert.map_or(0, |insert| {
                        insert.shift_for_char(span.baseline, character.source.end)
                    }) as f32,
                width: character.width,
                start: character.source.start,
                end: character.source.end,
            })
            .collect();
        let band = (baseline + bounds.top, bounds.height());
        if let Some((_, group)) = bands
            .iter_mut()
            .find(|((y, height), _)| (*y, *height) == band)
        {
            group.extend(hl_spans);
        } else {
            bands.push((band, hl_spans));
        }
    }
    for ((y, height), hl_spans) in bands {
        paint_highlight_spans(frame, &hl_spans, &hl_ranges, y, height, 0.0);
    }
}

/// Draw task-list checkboxes: reuse the icon system's high-resolution rasterization to avoid jagged edges from hard-edged primitives.
fn draw_checkbox(frame: &mut Frame, checkbox: LaidCheckbox) {
    let rect = checkbox.rect;
    let (icon, color) = if checkbox.checked {
        (pl_ui::icons::Icon::TaskChecked, pl_theme::TASK_CHECKED)
    } else {
        (pl_ui::icons::Icon::TaskUnchecked, pl_theme::TASK_BORDER)
    };
    pl_ui::icons::draw(frame, icon, rect.x, rect.y, rect.width, color);
}

/// Merge adjacent blockquote bars: join them into one only when they belong to the same quote container and the blocks touch end-to-start.
fn quote_bar_segments(layout: &DocLayout, y_offset: i32) -> Vec<(i32, i32, i32)> {
    let mut segments: Vec<(i32, i32, i32)> = Vec::new();
    let mut active: HashMap<usize, usize> = HashMap::new();
    let mut previous: Option<&LaidBlock> = None;
    for block in &layout.blocks {
        let top = block.y + y_offset;
        let bottom = top + block.height;
        let adjacent = previous
            .map(|last| last.y + last.height == block.y)
            .unwrap_or(false);
        let mut current_groups = Vec::new();
        for (level, bar) in block.quote_bars.iter().enumerate() {
            let connects = adjacent
                && previous
                    .and_then(|last| last.quote_bars.get(level))
                    .map(|last| last.group == bar.group)
                    .unwrap_or(false);
            if connects {
                if let Some(&index) = active.get(&bar.group) {
                    segments[index].2 = segments[index].2.max(bottom);
                } else {
                    active.insert(bar.group, segments.len());
                    segments.push((bar.x, top, bottom));
                }
            } else {
                active.insert(bar.group, segments.len());
                segments.push((bar.x, top, bottom));
            }
            current_groups.push(bar.group);
        }
        active.retain(|group, _| current_groups.contains(group));
        previous = Some(block);
    }
    segments
        .into_iter()
        .map(|(x, top, bottom)| (x, top + QUOTE_BAR_INSET, bottom - QUOTE_BAR_INSET))
        .collect()
}

/// Inline IME preedit insertion point on one visual line. Characters after `offset` on
/// `baseline` shift right by `width` while composing, so preedit text does not overlap them.
#[derive(Debug, Clone, Copy)]
struct PreeditInsert {
    offset: usize,
    baseline: i32,
    width: i32,
}

impl PreeditInsert {
    fn on_same_line(&self, baseline: i32) -> bool {
        (baseline - self.baseline).abs() <= (pl_theme::body_font_size() * 0.4).round() as i32
    }

    fn shift_for_char(&self, baseline: i32, char_end: usize) -> i32 {
        if self.on_same_line(baseline) && char_end > self.offset {
            self.width
        } else {
            0
        }
    }

    /// Index of the first character of `span` at or after the insertion point, or `None`
    /// when no character of the span needs shifting.
    fn split_char_index(&self, span: &LaidSpan) -> Option<usize> {
        if !self.on_same_line(span.baseline) || span.chars.is_empty() {
            return None;
        }
        let split = span
            .chars
            .partition_point(|character| character.source.end <= self.offset);
        (split < span.chars.len()).then_some(split)
    }
}

/// Byte offset in `span.text` corresponding to the first `count` characters.
fn span_text_byte_at(span: &LaidSpan, count: usize) -> usize {
    span.text
        .char_indices()
        .nth(count)
        .map_or(span.text.len(), |(index, _)| index)
}

/// Draw the document into a Frame using the unscrolled layout. `y_offset` is the vertical translation caused by scrolling;
/// Blocks and spans outside the viewport produce no draw commands, avoiding full re-shaping of long documents every frame.
pub fn draw(
    frame: &mut Frame,
    layout: &DocLayout,
    rect: RectI,
    y_offset: i32,
    cursor: Option<usize>,
    preedit: &str,
    selection: Option<(usize, usize)>,
    search_matches: &[(usize, usize)],
    measurer: &mut dyn TextMeasurer,
) {
    let insert = cursor.filter(|_| !preedit.is_empty()).and_then(|offset| {
        let point = offset_to_point(layout, offset)?;
        Some(PreeditInsert {
            offset,
            baseline: point.baseline,
            width: measurer.measure(preedit, point.font_size, None).round() as i32,
        })
    });
    let visible_top = rect.y - 40;
    let visible_bottom = rect.bottom() + 40;
    for &(bar_x, top, bottom) in &quote_bar_segments(layout, y_offset) {
        if bottom < visible_top || top > visible_bottom {
            continue;
        }
        frame.line(bar_x, top, bar_x, bottom, 2, pl_theme::QUOTE);
    }
    for block in &layout.blocks {
        let block_y = block.y + y_offset;
        if block_y + block.height < visible_top || block_y > visible_bottom {
            continue;
        }
        let width = block.width.max(80);
        if block.details_summary {
            let glyph = if block.details_collapsed {
                "▸"
            } else {
                "▾"
            };
            frame.text_styled(
                block.x - DETAILS_INDENT + 2,
                block_y + pl_theme::wysiwyg_line_height() - TEXT_BASELINE_INSET,
                glyph,
                pl_theme::body_font_size(),
                pl_theme::TEXT_MUTED,
                None,
                0,
                false,
            );
        }
        match block.visual {
            BlockVisual::Code => {
                frame.round_rect(
                    RectI::new(block.x, block_y, width, block.height),
                    4,
                    pl_theme::CODE_BLOCK_BG,
                );
            }
            BlockVisual::Diagram => {
                frame.round_rect(
                    RectI::new(block.x, block_y, width, block.height),
                    4,
                    pl_theme::CODE_BLOCK_BG,
                );
                if let Some(diagram) = &block.mermaid {
                    draw_mermaid_diagram(
                        frame,
                        block.x + DIAGRAM_PADDING,
                        block_y + DIAGRAM_PADDING,
                        diagram,
                        measurer,
                    );
                }
            }
            BlockVisual::Canvas => {
                frame.round_rect(
                    RectI::new(block.x, block_y, width, block.height),
                    4,
                    pl_theme::CODE_BLOCK_BG,
                );
                if let Some(preview) = &block.canvas {
                    let dark = pl_theme::current_theme() == pl_theme::Theme::Dark;
                    pl_canvas::draw_preview(
                        frame,
                        preview,
                        RectI::new(
                            block.x + DIAGRAM_PADDING,
                            block_y + DIAGRAM_PADDING,
                            preview.width as i32,
                            preview.height as i32,
                        ),
                        measurer,
                        dark,
                    );
                }
            }
            BlockVisual::Quote => {}
            BlockVisual::Rule => {
                frame.line(
                    block.x,
                    block_y + 10,
                    block.x + width,
                    block_y + 10,
                    1,
                    pl_theme::BORDER,
                );
            }
            BlockVisual::Table => {
                let table_height = block
                    .row_lines
                    .last()
                    .copied()
                    .unwrap_or(block.height - TABLE_BOTTOM_GAP);
                frame.rect(
                    RectI::new(block.x, block_y, width, table_height),
                    pl_theme::CODE_BLOCK_BG,
                );
                let mut left = block.x;
                for boundary in block.grid.iter().map(|boundary| block.x + *boundary) {
                    frame.line(
                        left,
                        block_y,
                        left,
                        block_y + table_height,
                        1,
                        pl_theme::TABLE_GRID,
                    );
                    left = boundary;
                }
                frame.line(
                    left,
                    block_y,
                    left,
                    block_y + table_height,
                    1,
                    pl_theme::TABLE_GRID,
                );
                for offset in &block.row_lines {
                    let line_y = block_y + *offset;
                    frame.line(
                        block.x,
                        line_y,
                        block.x + width,
                        line_y,
                        1,
                        pl_theme::TABLE_GRID,
                    );
                }
            }
            BlockVisual::Image => {
                if let Some(image) = &block.image {
                    let (image_width, image_height) = image_draw_size(image, width);
                    frame.round_rect(
                        RectI::new(block.x, block_y, image_width + 8, image_height + 8),
                        4,
                        pl_theme::IMAGE_PLACEHOLDER,
                    );
                    frame.image_scaled(
                        block.x + 4,
                        block_y + 4,
                        image_width,
                        image_height,
                        Arc::clone(image),
                    );
                } else {
                    frame.round_rect(
                        RectI::new(block.x, block_y, width.min(rect.width), 56),
                        4,
                        pl_theme::IMAGE_PLACEHOLDER,
                    );
                }
            }
            BlockVisual::Text => {}
        }
    }

    // Draw HTML inline backgrounds before the selection so selecting text does not hide the highlight background.
    for span in &layout.spans {
        if span.hidden {
            continue;
        }
        let Some(background) = span.style.background else {
            continue;
        };
        let baseline = span.baseline + y_offset;
        if span.text.is_empty() || baseline < visible_top || baseline > visible_bottom {
            continue;
        }
        let bounds = CaretBounds::text_band(span.font_size);
        let shift = insert
            .filter(|insert| {
                insert.on_same_line(span.baseline) && span.source.start >= insert.offset
            })
            .map_or(0, |insert| insert.width);
        frame.rect(
            RectI::new(
                span.x + shift,
                baseline + bounds.top,
                span.width.round().max(1.0) as i32,
                bounds.height(),
            ),
            Color::new(background.r, background.g, background.b, background.a),
        );
    }

    // As in the source view: draw the hit background first, then overlay the current selection to highlight the jump target.
    highlight_ranges(
        frame,
        layout,
        search_matches,
        pl_theme::SEARCH_HIGHLIGHT,
        y_offset,
        visible_top,
        visible_bottom,
        insert,
    );
    if let Some((start, end)) = selection {
        highlight_ranges(
            frame,
            layout,
            &[(start, end)],
            pl_theme::SELECTION_DIM,
            y_offset,
            visible_top,
            visible_bottom,
            insert,
        );
    }

    for checkbox in &layout.checkboxes {
        let mut shifted = *checkbox;
        shifted.rect.y += y_offset;
        if shifted.rect.bottom() < visible_top || shifted.rect.y > visible_bottom {
            continue;
        }
        draw_checkbox(frame, shifted);
    }

    for span in &layout.spans {
        if span.hidden {
            continue;
        }
        let baseline = span.baseline + y_offset;
        if baseline < visible_top || baseline > visible_bottom {
            continue;
        }
        let color = span.color.unwrap_or_else(|| style_color(span.style));
        let shift = insert
            .filter(|insert| {
                insert.on_same_line(span.baseline) && span.source.start >= insert.offset
            })
            .map_or(0, |insert| insert.width);
        if let Some(math) = &span.math {
            for glyph in &math.glyphs {
                frame.math_text(
                    span.x + shift + glyph.x.round() as i32,
                    baseline + glyph.baseline.round() as i32,
                    glyph.text.clone(),
                    glyph.font_size,
                    color,
                    glyph.italic,
                );
            }
            for stroke in &math.strokes {
                frame.smooth_line(
                    span.x as f32 + shift as f32 + stroke.x0,
                    baseline as f32 + stroke.y0,
                    span.x as f32 + shift as f32 + stroke.x1,
                    baseline as f32 + stroke.y1,
                    stroke.thickness,
                    color,
                );
            }
            for rule in &math.rules {
                frame.rect(
                    RectI::new(
                        span.x + shift + rule.x.round() as i32,
                        baseline + rule.y.round() as i32,
                        (rule.w.round() as i32).max(1),
                        (rule.h.round() as i32).max(1),
                    ),
                    color,
                );
            }
            continue;
        }
        if span.text.is_empty() {
            continue;
        }
        let split = insert.and_then(|insert| insert.split_char_index(span));
        let runs: Vec<(i32, &str, f32)> = match split {
            Some(split_char) => {
                let shift = insert.map_or(0, |insert| insert.width);
                let split_byte = span_text_byte_at(span, split_char);
                let before_width: f32 = span.chars[..split_char].iter().map(|ch| ch.width).sum();
                let after_width: f32 = span.chars[split_char..].iter().map(|ch| ch.width).sum();
                vec![
                    (span.x, &span.text[..split_byte], before_width),
                    (
                        span.x + before_width.round() as i32 + shift,
                        &span.text[split_byte..],
                        after_width,
                    ),
                ]
            }
            None => vec![(span.x + shift, span.text.as_str(), span.width)],
        };
        let weight = if span.style.weight > 0 {
            span.style.weight
        } else if span.style.bold {
            BOLD_WEIGHT
        } else {
            0
        };
        for (x, run_text, run_width) in runs {
            if run_text.is_empty() {
                continue;
            }
            frame.text_styled(
                x,
                baseline,
                run_text.to_owned(),
                span.font_size,
                color,
                None,
                weight,
                span.style.italic,
            );
            if span.style.underline {
                frame.line(
                    x,
                    baseline + 2,
                    x + run_width as i32,
                    baseline + 2,
                    1,
                    color,
                );
            }
            if span.style.strike {
                frame.line(
                    x,
                    baseline - 4,
                    x + run_width as i32,
                    baseline - 4,
                    1,
                    pl_theme::TEXT_MUTED,
                );
            }
        }
    }

    if let Some(point) = cursor.and_then(|offset| offset_to_point(layout, offset)) {
        let baseline = point.baseline + y_offset;
        let preedit_width = insert.map_or(0, |insert| insert.width);
        if !preedit.is_empty() {
            frame.text(
                point.x,
                baseline,
                preedit.to_owned(),
                point.font_size,
                pl_theme::ACCENT,
                None,
            );
        }
        let bounds = CaretBounds::text_band(point.font_size);
        let caret_top = baseline + bounds.top;
        caret_with_ime(
            frame,
            point.x + preedit_width,
            caret_top,
            baseline + bounds.bottom,
            bounds.height(),
            pl_theme::CURSOR,
        );
    }
}

#[derive(Debug, Clone, Copy)]
struct LineHitBounds {
    baseline: i32,
    min_baseline: i32,
    max_baseline: i32,
    font_size: f32,
    top: i32,
    bottom: i32,
    left: i32,
    right: i32,
    start: usize,
    end: usize,
    /// Last zero-width caret anchor on a line without text, used for blank-line hits.
    anchor: Option<usize>,
}

/// Merge spans of the same visual line, providing clamping bounds for clicks beyond the end or start of a line.
/// Inline `<sub>`/`<sup>` shift the baseline by up to ~0.3 × font size; grouping spans within
/// 0.6 × the line's font size keeps them on one visual line, while adjacent lines are farther apart.
/// Zero-width caret anchors share their line's bounds or form a hittable line of their own for blank lines.
///
/// Spans far above or below the queried `y` contribute nothing to the nearest line, so their
/// per-character bounds work is skipped; when no span is near `y` the full scan runs instead.
fn line_hit_bounds(layout: &DocLayout, y: i32) -> Vec<LineHitBounds> {
    const HIT_WINDOW: i32 = 128;
    const NEAR_LINE_LIMIT: i32 = 64;
    let lines = line_hit_bounds_where(layout, |baseline| (baseline - y).abs() <= HIT_WINDOW);
    match line_at_y(&lines, y) {
        // The nearest line's own spans sit within ±18 px of its baseline, so its merged
        // bounds are complete; anything farther may straddle the window edge.
        Some(line) if (line.baseline - y).abs() <= NEAR_LINE_LIMIT => lines,
        _ => line_hit_bounds_where(layout, |_| true),
    }
}

fn line_hit_bounds_where(layout: &DocLayout, near: impl Fn(i32) -> bool) -> Vec<LineHitBounds> {
    let mut lines: Vec<LineHitBounds> = Vec::new();
    for span in &layout.spans {
        if !near(span.baseline) {
            continue;
        }
        let bounds = CaretBounds::new(span.font_size);
        let right = span
            .chars
            .last()
            .map(|character| span.x + (character.x + character.width).round() as i32)
            .unwrap_or(span.x);
        let line = if let Some(line) = lines.iter_mut().rev().find(|line| {
            let tolerance = (line.font_size.max(span.font_size) * 0.6).round().max(4.0) as i32;
            (span.baseline - line.baseline).abs() <= tolerance
        }) {
            line
        } else {
            lines.push(LineHitBounds {
                baseline: span.baseline,
                min_baseline: span.baseline,
                max_baseline: span.baseline,
                font_size: span.font_size,
                top: i32::MAX,
                bottom: i32::MIN,
                left: i32::MAX,
                right: i32::MIN,
                start: usize::MAX,
                end: 0,
                anchor: None,
            });
            lines.last_mut().expect("line pushed")
        };
        line.font_size = line.font_size.max(span.font_size);
        line.min_baseline = line.min_baseline.min(span.baseline);
        line.max_baseline = line.max_baseline.max(span.baseline);
        line.top = line.top.min(span.baseline + bounds.top - 1);
        line.bottom = line.bottom.max(span.baseline + bounds.bottom + 1);
        if span.width > 0.0 && !span.text.is_empty() {
            line.left = line.left.min(span.x);
            line.right = line.right.max(right);
            for character in &span.chars {
                if character.width <= 0.0 {
                    continue;
                }
                line.start = line.start.min(character.source.start);
                line.end = line.end.max(character.source.end);
            }
        }
        for character in &span.chars {
            if character.width > 0.0 || character.source.start != character.source.end {
                continue;
            }
            let x = span.x + character.x.round() as i32;
            line.left = line.left.min(x);
            line.right = line.right.max(x);
            // A hidden separator anchor and the visible paragraph anchor can share a baseline;
            // the later anchor represents the paragraph being hit, matching `offset_to_point`.
            line.anchor = Some(character.source.start);
        }
    }
    for line in &mut lines {
        if line.left == i32::MAX {
            line.left = 0;
            line.right = 0;
        }
        if line.start == usize::MAX {
            let offset = line.anchor.unwrap_or(0);
            line.start = offset;
            line.end = offset;
        }
    }
    lines
}

/// Resolve a y coordinate to the closest visual line, so the gap between two lines maps
/// monotonically to the adjacent line instead of falling through to a coarse block boundary.
fn line_at_y(lines: &[LineHitBounds], y: i32) -> Option<&LineHitBounds> {
    lines.iter().min_by_key(|line| {
        let outside = if y < line.top {
            line.top - y
        } else if y > line.bottom {
            y - line.bottom
        } else {
            0
        };
        (outside, (y - line.baseline).abs())
    })
}

/// Map an x coordinate within a visual line to the closest character boundary.
fn line_offset_at_x(
    layout: &DocLayout,
    source: &str,
    line: &LineHitBounds,
    x: i32,
) -> Option<usize> {
    if x <= line.left {
        return Some(line.start.min(source.len()));
    }
    if x >= line.right {
        return Some(line.end.min(source.len()));
    }
    for span in &layout.spans {
        if span.baseline < line.min_baseline
            || span.baseline > line.max_baseline
            || span.width <= 0.0
            || span.text.is_empty()
        {
            continue;
        }
        for character in &span.chars {
            if character.width <= 0.0 {
                continue;
            }
            let x1 = span.x + character.x.round() as i32;
            let x2 = span.x + (character.x + character.width).round() as i32;
            if x < x1 || x > x2 {
                continue;
            }
            let ratio = ((x - x1) as f32 / (x2 - x1).max(1) as f32).clamp(0.0, 1.0);
            let mut offset = character.source.start
                + ((character.source.end - character.source.start) as f32 * ratio).round() as usize;
            while offset > character.source.start && !source.is_char_boundary(offset) {
                offset -= 1;
            }
            return Some(offset.min(source.len()));
        }
    }
    Some(line.end.min(source.len()))
}

/// Map clicks inside a table cell (including whitespace outside the text) to that cell's source offset.
fn table_cell_hit_offset(
    layout: &DocLayout,
    source: &str,
    cell: &LaidTableCell,
    point: (i32, i32),
) -> Option<usize> {
    let spans: Vec<&LaidSpan> = layout
        .spans
        .iter()
        .filter(|span| {
            span.x >= cell.rect.x
                && span.x <= cell.rect.right()
                && span.baseline >= cell.rect.y
                && span.baseline <= cell.rect.bottom()
        })
        .collect();
    if spans.is_empty() {
        return Some(cell.source.start.min(source.len()));
    }
    let mut baselines: Vec<i32> = spans.iter().map(|span| span.baseline).collect();
    baselines.sort_unstable();
    baselines.dedup();
    let baseline = baselines
        .into_iter()
        .min_by_key(|baseline| (point.1 - *baseline).abs())
        .expect("at least one baseline");
    let line: Vec<&LaidSpan> = spans
        .into_iter()
        .filter(|span| span.baseline == baseline)
        .collect();
    let mut left = cell.rect.x + TABLE_CELL_PADDING;
    let mut right = left;
    let mut start = usize::MAX;
    let mut end = 0usize;
    for span in &line {
        left = left.min(span.x);
        let span_right = span
            .chars
            .last()
            .map(|character| span.x + (character.x + character.width).round() as i32)
            .unwrap_or(span.x);
        right = right.max(span_right);
        for character in &span.chars {
            if character.width <= 0.0 {
                continue;
            }
            start = start.min(character.source.start);
            end = end.max(character.source.end);
        }
    }
    if start == usize::MAX {
        return Some(cell.source.start.min(source.len()));
    }
    if point.0 <= left {
        return Some(start.min(source.len()));
    }
    if point.0 >= right {
        return Some(end.min(source.len()));
    }
    for span in line {
        for character in &span.chars {
            if character.width <= 0.0 {
                continue;
            }
            let x1 = span.x + character.x.round() as i32;
            let x2 = span.x + (character.x + character.width).round() as i32;
            if point.0 < x1 || point.0 > x2 {
                continue;
            }
            let ratio = ((point.0 - x1) as f32 / (x2 - x1).max(1) as f32).clamp(0.0, 1.0);
            let mut offset = character.source.start
                + ((character.source.end - character.source.start) as f32 * ratio).round() as usize;
            while offset > character.source.start && !source.is_char_boundary(offset) {
                offset -= 1;
            }
            return Some(offset.min(source.len()));
        }
    }
    Some(end.min(source.len()))
}

/// Map click coordinates to a source byte offset, locating the character boundary by the character position within the span.
pub fn hit_to_offset(layout: &DocLayout, source: &str, point: (i32, i32)) -> Option<usize> {
    for block in &layout.blocks {
        if block.visual != BlockVisual::Table {
            continue;
        }
        for cell in &block.cells {
            if point.0 >= cell.rect.x
                && point.0 < cell.rect.right()
                && point.1 >= cell.rect.y
                && point.1 < cell.rect.bottom()
            {
                return table_cell_hit_offset(layout, source, cell, point);
            }
        }
    }
    // Empty headings and empty quote lines have dedicated regions for their zero-width anchors; keep them ahead of nearest-line resolution.
    if let Some(hit) = layout
        .empty_line_hits
        .iter()
        .find(|hit| point.1 >= hit.y && point.1 < hit.y + hit.height)
    {
        return Some(hit.offset);
    }
    let lines = line_hit_bounds(layout, point.1);
    if let Some(line) = line_at_y(&lines, point.1) {
        return line_offset_at_x(layout, source, line, point.0);
    }
    layout.blocks.last().map(|block| block.source.end)
}

/// Map a source byte offset to a draw position and font size, used for the caret and pre-edit text.
///
/// Spans outside the offset's source range are skipped without touching their characters:
/// on long documents the full per-character walk ran on every frame.
pub fn offset_to_point(layout: &DocLayout, offset: usize) -> Option<CaretPoint> {
    if let Some((pending_offset, point)) = layout.pending_caret {
        if pending_offset == offset {
            return Some(point);
        }
    }
    let mut fallback = None;
    let mut anchor = None;
    for span in &layout.spans {
        if span.source.end < offset {
            // Every character lies before the offset; only the last one can be the fallback.
            if let Some(character) = span.chars.last() {
                fallback = Some(CaretPoint {
                    x: span.x + (character.x + character.width).round() as i32,
                    baseline: span.baseline,
                    font_size: span.font_size,
                });
            }
            continue;
        }
        if span.source.start > offset {
            continue;
        }
        for character in &span.chars {
            if character.source.start <= offset && offset <= character.source.end {
                if character.source.start == character.source.end {
                    // Zero-width caret anchors can overlap at the same point: the block-end anchor and the following empty paragraph's anchor.
                    // The anchor later in layout order represents the later paragraph and should be hit first,
                    // otherwise the caret would stop at the list text's indentation after leaving a list.
                    anchor = Some(CaretPoint {
                        x: span.x + (character.x + character.width).round() as i32,
                        baseline: span.baseline,
                        font_size: span.font_size,
                    });
                } else {
                    let char_len = character.source.end - character.source.start;
                    let advance = (offset - character.source.start) as f32 / char_len as f32
                        * character.width;
                    return Some(CaretPoint {
                        x: span.x + (character.x + advance).round() as i32,
                        baseline: span.baseline,
                        font_size: span.font_size,
                    });
                }
            }
            if character.source.end < offset {
                fallback = Some(CaretPoint {
                    x: span.x + (character.x + character.width).round() as i32,
                    baseline: span.baseline,
                    font_size: span.font_size,
                });
            }
        }
    }
    anchor.or(fallback).or_else(|| {
        layout.blocks.first().map(|block| CaretPoint {
            x: block.x,
            baseline: block.y + 16,
            font_size: pl_theme::body_font_size(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rr_frame::DrawCommand;

    fn assert_incremental_layout_parity(before: &str, after: &str) -> bool {
        let rect = RectI::new(12, 20, 520, 400);
        let collapsed = HashSet::new();
        let old_doc = pl_markdown::parse(before);
        let new_doc = pl_markdown::parse(after);
        let mut measurer = rr_text::ApproxMeasurer;
        let old_layout = layout(&old_doc, before, rect, 0, &mut measurer);
        let expected = layout(&new_doc, after, rect, 0, &mut measurer);
        let block_meta: Vec<BlockMeta> = old_doc
            .blocks
            .iter()
            .map(|block| BlockMeta {
                source: block.source.clone(),
                quote_groups: block.quote_groups.clone(),
            })
            .collect();
        let request = IncrementalLayoutRequest {
            doc: &new_doc,
            source: after,
            rect,
            image_dirs: &[],
            allow_remote: true,
            collapsed: &collapsed,
            pending_hard_break: None,
        };
        let Some(actual) = incremental_layout(
            IncrementalLayoutBase {
                source: before,
                block_meta: &block_meta,
                layout: &old_layout,
            },
            request,
            &mut measurer,
        ) else {
            return false;
        };
        assert_layout_matches(&actual, &expected, after);
        // The in-place variant must produce exactly the same geometry.
        let mut owned = old_layout.clone();
        let in_place_request = IncrementalLayoutRequest {
            doc: &new_doc,
            source: after,
            rect,
            image_dirs: &[],
            allow_remote: true,
            collapsed: &collapsed,
            pending_hard_break: None,
        };
        assert!(
            incremental_layout_in_place(
                before,
                &block_meta,
                &mut owned,
                &in_place_request,
                &mut measurer
            ),
            "in-place layout declined for {after:?}"
        );
        assert_layout_matches(&owned, &expected, after);
        true
    }

    fn assert_layout_matches(actual: &DocLayout, expected: &DocLayout, after: &str) {
        assert_eq!(
            actual.height, expected.height,
            "height mismatch for {after:?}"
        );
        assert_eq!(actual.y_end, expected.y_end, "y_end mismatch for {after:?}");
        assert_eq!(
            actual.spans.len(),
            expected.spans.len(),
            "span count mismatch for {after:?}\nactual={:?}\nexpected={:?}",
            actual
                .spans
                .iter()
                .map(|s| (s.source.clone(), s.text.clone(), s.baseline, s.x))
                .collect::<Vec<_>>(),
            expected
                .spans
                .iter()
                .map(|s| (s.source.clone(), s.text.clone(), s.baseline, s.x))
                .collect::<Vec<_>>()
        );
        for (index, (left, right)) in actual.spans.iter().zip(expected.spans.iter()).enumerate() {
            assert_eq!(left.x, right.x, "span x at {index}");
            assert_eq!(left.baseline, right.baseline, "span baseline at {index}");
            assert_eq!(left.width, right.width, "span width at {index}");
            assert_eq!(left.font_size, right.font_size, "span font at {index}");
            assert_eq!(left.source, right.source, "span source at {index}");
            assert_eq!(left.text, right.text, "span text at {index}");
            assert_eq!(left.chars.len(), right.chars.len(), "char count at {index}");
            for (a, b) in left.chars.iter().zip(right.chars.iter()) {
                assert_eq!(a.x, b.x, "char x at {index}");
                assert_eq!(a.width, b.width, "char width at {index}");
                assert_eq!(a.source, b.source, "char source at {index}");
            }
        }
        assert_eq!(
            actual.blocks.len(),
            expected.blocks.len(),
            "block count mismatch"
        );
        for (index, (left, right)) in actual.blocks.iter().zip(expected.blocks.iter()).enumerate() {
            assert_eq!(left.y, right.y, "block y at {index}");
            assert_eq!(left.height, right.height, "block height at {index}");
            assert_eq!(left.x, right.x, "block x at {index}");
            assert_eq!(left.width, right.width, "block width at {index}");
            assert_eq!(left.source, right.source, "block source at {index}");
        }
        assert_eq!(actual.empty_line_hits.len(), expected.empty_line_hits.len());
        for (left, right) in actual
            .empty_line_hits
            .iter()
            .zip(expected.empty_line_hits.iter())
        {
            assert_eq!(*left, *right);
        }
        assert_eq!(actual.checkboxes.len(), expected.checkboxes.len());
        for (left, right) in actual.checkboxes.iter().zip(expected.checkboxes.iter()) {
            assert_eq!(left.rect, right.rect);
            assert_eq!(left.source, right.source);
        }
    }

    #[test]
    fn incremental_layout_matches_full_layout_for_local_edits() {
        let base = "# Title\n\nFirst paragraph with **bold** text.\n\nSecond paragraph.\n\n# End\n\nFinal paragraph.\n";
        let mut reused = 0;
        reused += usize::from(assert_incremental_layout_parity(
            base,
            &base.replace("First paragraph", "Changed paragraph"),
        ));
        reused += usize::from(assert_incremental_layout_parity(
            base,
            &base.replace(
                "Second paragraph.",
                "Much longer second paragraph with additional words.",
            ),
        ));
        assert_incremental_layout_parity(base, &format!("{base}\n\nAppended paragraph.\n"));
        reused += usize::from(assert_incremental_layout_parity(
            base,
            &base.replace("Second paragraph.", "日本語の段落 🎉"),
        ));
        reused += usize::from(assert_incremental_layout_parity(
            base,
            &base.replace("\n\nSecond paragraph.", ""),
        ));
        assert!(reused >= 4, "expected most local edits to reuse layout");
    }

    #[test]
    fn incremental_layout_matches_full_layout_with_lists_tables_and_quotes() {
        let base = concat!(
            "# Heading\n\n",
            "Intro paragraph.\n\n",
            "- first item\n- second item\n\n",
            "| Path | Purpose |\n| --- | --- |\n| `a.md` | Index |\n\n",
            "> Tip: keep notes short.\n\n",
            "## Next\n\n",
            "Closing paragraph.\n",
        );
        assert!(assert_incremental_layout_parity(
            base,
            &base.replace("Intro paragraph", "Updated intro paragraph"),
        ));
        assert!(assert_incremental_layout_parity(
            base,
            &base.replace("keep notes short", "keep notes organized"),
        ));
        assert!(assert_incremental_layout_parity(
            base,
            &base.replace("`a.md`", "`c.md`"),
        ));
    }

    #[test]
    fn emoji_piece_maps_back_to_shortcode_source() {
        let source = "Hi :smile:!";
        let doc = pl_markdown::parse(source);
        let BlockContent::Inlines(spans) = &doc.blocks[0].content else {
            panic!("inline spans expected");
        };
        let lines = wrap_spans(spans, source, 400.0, 16.0, &mut rr_text::ApproxMeasurer);
        let piece = lines
            .iter()
            .flatten()
            .find(|piece| piece.text.contains('😄'))
            .expect("emoji piece");
        let shortcode = source.find(":smile:").expect("shortcode");
        assert!(piece
            .chars
            .iter()
            .any(|character| character.source == (shortcode..shortcode + 7)));
    }

    #[test]
    fn table_geometry_uses_only_real_columns() {
        let source = "| A | B |\n| - | - |\n| 1 | 2 |\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let block = laid
            .blocks
            .iter()
            .find(|block| block.visual == BlockVisual::Table)
            .expect("table block");
        assert_eq!(block.grid.len(), 2);
        assert_eq!(block.width, *block.grid.last().unwrap());
        assert!(block.width < 600);
        assert_eq!(
            block.row_lines,
            vec![0, TABLE_ROW_HEIGHT, TABLE_ROW_HEIGHT * 2]
        );

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            RectI::new(0, 0, 600, 400),
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let right = block.x + block.width;
        let lines: Vec<(i32, i32)> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Line { x0, x1, .. } => Some((*x0, *x1)),
                _ => None,
            })
            .collect();
        assert!(lines.iter().all(|(x0, x1)| *x0 <= right && *x1 <= right));
        assert!(lines.iter().any(|(_, x1)| *x1 == right));
    }

    #[test]
    fn in_place_layout_matches_full_layout_on_long_document() {
        let before = (0..120)
            .map(|index| format!("Paragraph {index} with some body text for stress testing.\n"))
            .collect::<Vec<_>>()
            .join("\n");
        let after = before.replace(
            "Paragraph 60 with some",
            "Paragraph 60 rewritten and longer",
        );
        assert!(assert_incremental_layout_parity(&before, &after));
    }

    #[test]
    fn empty_line_selection_draws_visible_rect() {
        let source = "first\n\n\n\nsecond\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        // The visible empty paragraph falls on the second line of a run of blank lines, not the last one.
        let blank = source.find("\n\n\n\n").expect("blank run") + 2;
        assert!(laid
            .blocks
            .iter()
            .any(|block| block.source == (blank..blank)));
        let anchor = laid
            .spans
            .iter()
            .find(|span| {
                span.source == (blank..blank)
                    && span
                        .chars
                        .iter()
                        .any(|character| character.source == (blank..blank))
            })
            .expect("empty line anchor");

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            RectI::new(0, 0, 600, 400),
            0,
            None,
            "",
            Some((blank, blank + 1)),
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let selection_rects: Vec<_> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::SELECTION_DIM => {
                    Some(*rect)
                }
                _ => None,
            })
            .collect();
        let bounds = CaretBounds::text_band(anchor.font_size);
        assert!(selection_rects.iter().any(|rect| {
            rect.x == anchor.x && rect.width >= 4 && rect.y == anchor.baseline + bounds.top
        }));
    }

    #[test]
    fn selection_highlight_is_unbroken_across_styled_spans() {
        let source = "Plain **bold** and *italic* text\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            RectI::new(0, 0, 600, 400),
            0,
            None,
            "",
            Some((0, source.len() - 1)),
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let first = laid
            .spans
            .iter()
            .find(|span| !span.hidden && !span.text.is_empty())
            .expect("text span");
        let band_y = first.baseline + CaretBounds::text_band(first.font_size).top;
        let rects: Vec<_> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::FillRect { rect, color }
                    if *color == pl_theme::SELECTION_DIM && rect.y == band_y =>
                {
                    Some(*rect)
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            rects.len(),
            1,
            "adjacent styled spans must produce one unbroken selection rect"
        );
        assert!(rects[0].width > 100);
    }

    #[test]
    fn trailing_empty_line_selection_draws_visible_rect() {
        let source = "first\n\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let blank = source.len();
        let anchor = laid
            .spans
            .iter()
            .find(|span| {
                span.source == (blank..blank)
                    && span
                        .chars
                        .iter()
                        .any(|character| character.source == (blank..blank))
            })
            .expect("trailing empty line anchor");

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            RectI::new(0, 0, 600, 400),
            0,
            None,
            "",
            Some((blank - 1, blank)),
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let selection_rects: Vec<_> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::SELECTION_DIM => {
                    Some(*rect)
                }
                _ => None,
            })
            .collect();
        let bounds = CaretBounds::text_band(anchor.font_size);
        assert!(selection_rects.iter().any(|rect| {
            rect.x == anchor.x && rect.width >= 4 && rect.y == anchor.baseline + bounds.top
        }));
    }

    #[test]
    fn wrapped_table_cell_expands_its_row() {
        let source = concat!(
            "| Col A | Col B |\n",
            "| - | - |\n",
            "| 1 | This is a sufficiently long table cell content string used to trigger automatic wrapping and make this row taller |\n",
        );
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 260, 800), 0, &mut measurer);
        let block = laid
            .blocks
            .iter()
            .find(|block| block.visual == BlockVisual::Table)
            .expect("table block");
        assert_eq!(block.row_lines.len(), 3);
        assert!(block.row_lines[2] - block.row_lines[1] > TABLE_ROW_HEIGHT);
        assert!(laid
            .spans
            .iter()
            .any(|span| span.baseline >= block.y + TABLE_ROW_HEIGHT * 2));
    }

    #[test]
    fn clicking_table_cell_blank_area_keeps_caret_in_cell() {
        let source = "| A | B |\n| - | - |\n| 1 | 2 |\n\nfollowing paragraph\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let table = laid
            .blocks
            .iter()
            .find(|block| block.visual == BlockVisual::Table)
            .expect("table block");
        let one = source.find('1').expect("cell text");
        let cell = table
            .cells
            .iter()
            .find(|cell| cell.source.start <= one && one < cell.source.end)
            .expect("cell containing 1");

        for point in [
            (cell.rect.right() - 1, cell.rect.y + TABLE_ROW_HEIGHT / 2),
            (cell.rect.x + cell.rect.width / 2, cell.rect.bottom() - 2),
        ] {
            let offset = hit_to_offset(&laid, source, point).expect("cell hit");
            assert!(offset > cell.source.start && offset <= cell.source.end);
            assert!(offset < table.source.end);
            let caret = offset_to_point(&laid, offset).expect("caret point");
            assert!(caret.x >= cell.rect.x && caret.x <= cell.rect.right());
            assert!(caret.baseline >= cell.rect.y && caret.baseline <= cell.rect.bottom());
        }
    }

    #[test]
    fn clicking_empty_table_cell_keeps_caret_in_cell() {
        let source = "| A | B |\n| - | - |\n| 1 |  |\n\nfollowing paragraph\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let table = laid
            .blocks
            .iter()
            .find(|block| block.visual == BlockVisual::Table)
            .expect("table block");
        let cell = table
            .cells
            .iter()
            .find(|cell| source[cell.source.clone()].trim().is_empty())
            .expect("empty cell");
        let point = (
            cell.rect.x + cell.rect.width / 2,
            cell.rect.y + TABLE_ROW_HEIGHT / 2,
        );

        let offset = hit_to_offset(&laid, source, point).expect("empty cell hit");
        assert!(cell.source.start <= offset && offset <= cell.source.end);
        assert!(offset < table.source.end);
        let caret = offset_to_point(&laid, offset).expect("caret point");
        assert!(caret.x >= cell.rect.x && caret.x <= cell.rect.right());
        assert!(caret.baseline >= cell.rect.y && caret.baseline <= cell.rect.bottom());
    }

    #[test]
    fn table_cell_text_is_vertically_centered_in_its_row() {
        let source = concat!(
            "| S | L |\n",
            "| - | - |\n",
            "| S | This is a sufficiently long table cell content string used to trigger automatic wrapping and make this row taller |\n",
        );
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 260, 800), 0, &mut measurer);
        let table = laid
            .blocks
            .iter()
            .find(|block| block.visual == BlockVisual::Table)
            .expect("table block");
        assert_eq!(table.cells.len(), 4);
        let short = &table.cells[2];
        let long = &table.cells[3];
        let spans_in = |cell: &LaidTableCell| {
            laid.spans
                .iter()
                .filter(|span| {
                    span.x >= cell.rect.x
                        && span.x < cell.rect.right()
                        && span.baseline >= cell.rect.y
                        && span.baseline < cell.rect.bottom()
                })
                .collect::<Vec<_>>()
        };
        let short_spans = spans_in(short);
        let long_spans = spans_in(long);
        assert_eq!(short_spans.len(), 1);
        assert!(long_spans.len() > 1);

        let short_baseline = short_spans[0].baseline;
        let long_top = long_spans.iter().map(|span| span.baseline).min().unwrap();
        let long_bottom = long_spans.iter().map(|span| span.baseline).max().unwrap();
        assert_eq!(short_baseline, (long_top + long_bottom) / 2);
        assert!(short_baseline > short.rect.y + TABLE_ROW_HEIGHT);
    }

    #[test]
    fn local_image_block_draws_decoded_bitmap() {
        crate::clear_image_cache();
        let dir = std::env::temp_dir().join(format!("plumark-preview-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("pixel.png");
        let bytes = rr_image::encode_png(
            2,
            2,
            &[
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
            ],
        )
        .expect("png encode");
        std::fs::write(&file, bytes).expect("test image");
        let path = file.to_string_lossy().replace('\\', "/");
        let source = format!("![pixel]({path})");
        let doc = pl_markdown::parse(&source);
        let layout = layout_with_images(
            &doc,
            &source,
            RectI::new(0, 0, 600, 400),
            0,
            &mut rr_text::ApproxMeasurer,
            &[],
            true,
            &HashSet::new(),
            None,
        );
        let block = layout
            .blocks
            .iter()
            .find(|block| block.visual == BlockVisual::Image)
            .expect("image block");
        assert_eq!(block.image.as_ref().map(|image| image.width), Some(2));

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &layout,
            RectI::new(0, 0, 600, 400),
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        assert!(frame.commands.iter().any(|command| matches!(
            command,
            DrawCommand::Image {
                width: 2,
                height: 2,
                ..
            }
        )));

        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&dir);
        crate::clear_image_cache();
    }

    #[derive(Default)]
    struct CountingMeasurer {
        calls: usize,
    }

    impl TextMeasurer for CountingMeasurer {
        fn measure(&mut self, text: &str, font_size: f32, font_id: Option<rr_core::FontId>) -> f32 {
            self.calls += 1;
            rr_text::ApproxMeasurer.measure(text, font_size, font_id)
        }
    }

    #[test]
    fn layout_records_spans_with_source_offsets() {
        let source = "**important**";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        assert!(laid.spans.iter().any(|span| span.text.contains("import")));
        assert!(laid.height > 0);
    }

    #[test]
    fn blockquote_text_shares_block_with_quote_bar() {
        let source = "> Notes are kept in memory for this demo.";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);

        assert_eq!(laid.blocks.len(), 1);
        let block = &laid.blocks[0];
        assert_eq!(block.visual, BlockVisual::Quote);
        let span = laid
            .spans
            .iter()
            .find(|span| span.text.contains("Notes"))
            .expect("blockquote text span");
        assert!(span.x > block.x);
        assert!(span.baseline > block.y);
        assert!(span.baseline < block.y + block.height);
    }

    #[test]
    fn nested_blockquotes_draw_one_bar_per_depth() {
        let source = "> level 1\n>\n> > level 2\n>\n> > > level 3\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let quotes: Vec<&LaidBlock> = laid
            .blocks
            .iter()
            .filter(|block| block.visual == BlockVisual::Quote)
            .collect();
        assert_eq!(quotes.len(), 3);
        assert_eq!(
            quotes
                .iter()
                .map(|block| block.quote_bars.len())
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert!(quotes[0].x < quotes[1].x && quotes[1].x < quotes[2].x);

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            RectI::new(0, 0, 600, 400),
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let verticals: Vec<(i32, i32, i32)> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Line {
                    x0,
                    x1,
                    y0,
                    y1,
                    color,
                    ..
                } if x0 == x1 && *color == pl_theme::QUOTE => Some((*x0, *y0, *y1)),
                _ => None,
            })
            .collect();
        for (index, block) in quotes.iter().enumerate() {
            for bar in &block.quote_bars {
                let has_bar = verticals.iter().any(|&(x, y0, y1)| {
                    x == bar.x
                        && y0 <= block.y + QUOTE_BAR_INSET
                        && y1 >= block.y + block.height - QUOTE_BAR_INSET
                });
                assert!(has_bar, "missing quote bar at {}", bar.x);
                if let Some(previous) = index.checked_sub(1).map(|i| quotes[i]) {
                    if previous.quote_bars.contains(bar) {
                        assert_eq!(
                            previous.y + previous.height,
                            block.y,
                            "quote blocks should touch"
                        );
                        assert!(
                            verticals.iter().any(|&(x, y0, y1)| {
                                x == bar.x
                                    && y0 <= previous.y + QUOTE_BAR_INSET
                                    && y1 >= block.y + block.height - QUOTE_BAR_INSET
                            }),
                            "bar {} should span both quote blocks",
                            bar.x
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn repeated_quotes_do_not_connect_across_paragraphs() {
        let source = "> first paragraph.\n\n> second paragraph.\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let quotes: Vec<&LaidBlock> = laid
            .blocks
            .iter()
            .filter(|block| block.visual == BlockVisual::Quote)
            .collect();
        assert_eq!(quotes.len(), 2);
        assert_ne!(quotes[0].quote_bars[0].group, quotes[1].quote_bars[0].group);
        assert_eq!(quotes[0].y + quotes[0].height, quotes[1].y);

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            RectI::new(0, 0, 600, 400),
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let bar = quotes[0].quote_bars[0];
        let ends: Vec<(i32, i32)> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Line {
                    x0,
                    x1,
                    y0,
                    y1,
                    color,
                    ..
                } if x0 == x1 && *x0 == bar.x && *color == pl_theme::QUOTE => Some((*y0, *y1)),
                _ => None,
            })
            .collect();
        assert_eq!(
            ends,
            vec![
                (
                    quotes[0].y + QUOTE_BAR_INSET,
                    quotes[0].y + quotes[0].height - QUOTE_BAR_INSET,
                ),
                (
                    quotes[1].y + QUOTE_BAR_INSET,
                    quotes[1].y + quotes[1].height - QUOTE_BAR_INSET,
                ),
            ]
        );
    }

    #[test]
    fn paragraph_break_stops_bar_but_nesting_continues() {
        let source = concat!(
            "> This is a level-one quote.\n\n",
            "> This is a level-one quote.\n",
            ">\n",
            "> > This is a nested level-two quote.\n",
            "> >\n",
            "> > > This is a nested level-three quote.\n",
        );
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let quotes: Vec<&LaidBlock> = laid
            .blocks
            .iter()
            .filter(|block| block.visual == BlockVisual::Quote)
            .collect();
        assert_eq!(quotes.len(), 4);
        let groups: Vec<Vec<usize>> = quotes
            .iter()
            .map(|block| block.quote_bars.iter().map(|bar| bar.group).collect())
            .collect();
        assert_ne!(groups[0][0], groups[1][0]);
        assert_eq!(groups[1][0], groups[2][0]);
        assert_eq!(groups[2][0], groups[3][0]);
        assert_eq!(groups[2][1], groups[3][1]);

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            RectI::new(0, 0, 600, 400),
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let bar_x = quotes[1].quote_bars[0].x;
        let segments: Vec<(i32, i32)> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Line {
                    x0,
                    x1,
                    y0,
                    y1,
                    color,
                    ..
                } if x0 == x1 && *x0 == bar_x && *color == pl_theme::QUOTE => Some((*y0, *y1)),
                _ => None,
            })
            .collect();
        assert_eq!(
            segments,
            vec![
                (
                    quotes[0].y + QUOTE_BAR_INSET,
                    quotes[0].y + quotes[0].height - QUOTE_BAR_INSET,
                ),
                (
                    quotes[1].y + QUOTE_BAR_INSET,
                    quotes[3].y + quotes[3].height - QUOTE_BAR_INSET,
                ),
            ]
        );
    }

    #[test]
    fn adjacent_characters_share_one_draw_run() {
        let source = "text";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let run = laid.spans.iter().find(|span| span.text == "text").unwrap();
        assert_eq!(run.chars.len(), 4);
    }

    #[test]
    fn word_wrap_keeps_latin_words_intact() {
        let source = "abcd efgh ijkl mnop";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 50, 400), 0, &mut measurer);
        let lines: Vec<&str> = laid.spans.iter().map(|span| span.text.trim()).collect();
        assert_eq!(lines, vec!["abcd efgh", "ijkl mnop"]);
    }

    #[test]
    fn hit_and_offset_roundtrip() {
        let source = "text";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let run = laid.spans.iter().find(|span| span.text == "text").unwrap();
        let first = run.chars.first().unwrap();
        let point = (run.x + first.x.round() as i32 + 1, run.baseline);
        assert_eq!(
            hit_to_offset(&laid, source, point),
            Some(first.source.start)
        );
        assert!(offset_to_point(&laid, first.source.start).is_some());
    }

    #[test]
    fn caret_bounds_scale_with_font_size() {
        let body = CaretBounds::new(pl_theme::body_font_size());
        let heading = CaretBounds::new(24.0);
        assert!(heading.height() > body.height());
        assert!(heading.top < body.top);
        assert!(heading.bottom > body.bottom);
    }

    #[test]
    fn preedit_moves_caret_and_ime_anchor_past_composing_text() {
        let source = "hello\n";
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 400);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, rect, 0, &mut measurer);
        let caret = offset_to_point(&laid, 2).expect("caret point");
        let composing = "nd";
        let composing_width = measurer.measure(composing, caret.font_size, None);

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            Some(2),
            composing,
            None,
            &[],
            &mut measurer,
        );

        let expected = caret.x + composing_width.round() as i32;
        let caret_rect = frame
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::CURSOR => Some(*rect),
                _ => None,
            })
            .expect("caret rect");
        assert_eq!(caret_rect.x, expected);
        assert_eq!(frame.ime_cursor.expect("IME anchor").x, expected);
        assert!(frame.commands.iter().any(|command| matches!(
            command,
            DrawCommand::Text { text, color, .. }
                if text == composing && *color == pl_theme::ACCENT
        )));
    }

    #[test]
    fn preedit_inserts_inline_without_overlapping_trailing_text() {
        let source = "hello\n";
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 400);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, rect, 0, &mut measurer);
        let caret = offset_to_point(&laid, 2).expect("caret point");
        let composing = "nd";
        let composing_width = measurer.measure(composing, caret.font_size, None).round() as i32;

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            Some(2),
            composing,
            None,
            &[],
            &mut measurer,
        );

        let at = |value: &str| {
            frame
                .commands
                .iter()
                .find_map(|command| match command {
                    DrawCommand::Text { text, x, .. } if text == value => Some(*x),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing text run {value:?}"))
        };
        assert_eq!(at("he"), laid.spans[0].x);
        assert_eq!(at(composing), caret.x);
        assert_eq!(at("llo"), caret.x + composing_width);
        let caret_rect = frame
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::CURSOR => Some(*rect),
                _ => None,
            })
            .expect("caret rect");
        assert_eq!(caret_rect.x, caret.x + composing_width);
    }

    #[test]
    fn caret_height_matches_selection_background() {
        for (source, offset, selection, font_size) in [
            ("Body text\n", 2, (0, 4), pl_theme::body_font_size()),
            ("# Heading\n", 2, (2, 9), HEADING_1_FONT_SIZE),
        ] {
            let doc = pl_markdown::parse(source);
            let mut measurer = rr_text::ApproxMeasurer;
            let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
            let mut frame = Frame::new();
            draw(
                &mut frame,
                &laid,
                RectI::new(0, 0, 600, 400),
                0,
                Some(offset),
                "",
                Some(selection),
                &[],
                &mut rr_text::ApproxMeasurer,
            );
            let background = frame
                .commands
                .iter()
                .find_map(|command| match command {
                    DrawCommand::FillRect { rect, color } if *color == pl_theme::SELECTION_DIM => {
                        Some(*rect)
                    }
                    _ => None,
                })
                .expect("selection background");
            let caret = frame
                .commands
                .iter()
                .find_map(|command| match command {
                    DrawCommand::FillRect { rect, color } if *color == pl_theme::CURSOR => {
                        Some(*rect)
                    }
                    _ => None,
                })
                .expect("caret rect");
            assert_eq!(
                (caret.y, caret.height),
                (background.y, background.height),
                "caret must match the {font_size}px text background"
            );
            let ime = frame.ime_cursor.expect("IME anchor");
            assert_eq!(ime.y, background.y);
            assert_eq!(ime.height, background.height);
        }
    }

    #[test]
    fn html_inline_background_matches_caret_band() {
        let source = "<span style=\"background-color: yellow;\">yellow text</span>\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let offset = source.find("yellow text").expect("inline text");
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            RectI::new(0, 0, 600, 400),
            0,
            Some(offset),
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let background = frame
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == Color::rgb(255, 255, 0) => {
                    Some(*rect)
                }
                _ => None,
            })
            .expect("HTML inline background");
        let caret = frame
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *color == pl_theme::CURSOR => Some(*rect),
                _ => None,
            })
            .expect("caret rect");
        assert_eq!((caret.y, caret.height), (background.y, background.height));
        assert_eq!(
            frame.ime_cursor,
            Some(RectI::new(caret.x, background.y, 1, background.height))
        );
    }

    #[test]
    fn caret_point_uses_current_span_font_size() {
        let source = "# Title\n\nBody";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let heading = laid
            .spans
            .iter()
            .find(|span| span.text.contains("Title"))
            .unwrap();
        let body = laid
            .spans
            .iter()
            .find(|span| span.text.contains("Body"))
            .unwrap();
        let heading_offset = heading.chars.first().unwrap().source.start;
        let body_offset = body.chars.first().unwrap().source.start;

        assert_eq!(
            offset_to_point(&laid, heading_offset).unwrap().font_size,
            HEADING_1_FONT_SIZE
        );
        assert_eq!(
            offset_to_point(&laid, body_offset).unwrap().font_size,
            pl_theme::body_font_size()
        );
        assert_eq!(
            hit_to_offset(
                &laid,
                source,
                (
                    heading.x + 1,
                    heading.baseline + CaretBounds::new(24.0).top + 1
                )
            ),
            Some(heading_offset)
        );
    }

    #[test]
    fn bare_hash_prefix_keeps_body_caret_until_space() {
        for source in ["#", "##", "###"] {
            let doc = pl_markdown::parse(source);
            let mut measurer = rr_text::ApproxMeasurer;
            let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
            assert!(
                laid.spans.iter().any(|span| {
                    span.text == source && span.font_size == pl_theme::body_font_size()
                }),
                "expected literal {source}"
            );
            let caret = offset_to_point(&laid, source.len()).expect("caret at line end");
            assert_eq!(
                caret.font_size,
                pl_theme::body_font_size(),
                "source: {source}"
            );
        }

        for source in ["# ", "## "] {
            let doc = pl_markdown::parse(source);
            let mut measurer = rr_text::ApproxMeasurer;
            let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
            let caret = offset_to_point(&laid, source.len()).expect("caret after space");
            assert!(
                caret.font_size > pl_theme::body_font_size(),
                "source: {source}"
            );
        }
    }

    #[test]
    fn layout_cache_reuses_measurement_for_same_key() {
        let source = "text";
        let markdown = MarkdownCache::new();
        let cache = LayoutCache::new();
        let rect = RectI::new(0, 0, 600, 400);
        let mut measurer = CountingMeasurer::default();

        let first = cache.get_or_layout(0, 1, source, rect, &markdown, &mut measurer);
        let after_first = measurer.calls;
        assert!(after_first > 0);

        let second = cache.get_or_layout(0, 1, source, rect, &markdown, &mut measurer);
        assert_eq!(measurer.calls, after_first);
        assert_eq!(second.height, first.height);

        let revised = cache.get_or_layout(0, 2, source, rect, &markdown, &mut measurer);
        assert!(measurer.calls > after_first);
        assert_eq!(revised.height, first.height);
    }

    #[test]
    fn layout_cache_reuses_unchanged_blocks_after_edit() {
        let before = "# Title\n\nFirst paragraph with **bold** text.\n\nSecond paragraph.\n\n# End\n\nFinal paragraph.\n";
        let after = before.replace("First paragraph", "Changed paragraph");
        let rect = RectI::new(0, 0, 600, 400);
        let markdown = MarkdownCache::new();
        let incremental = LayoutCache::new();
        let mut incremental_measurer = CountingMeasurer::default();
        incremental.get_or_layout(0, 1, before, rect, &markdown, &mut incremental_measurer);
        let before_edit = incremental_measurer.calls;
        let reused =
            incremental.get_or_layout(0, 2, &after, rect, &markdown, &mut incremental_measurer);

        let fresh = LayoutCache::new();
        let mut fresh_measurer = CountingMeasurer::default();
        let full = fresh.get_or_layout(1, 1, &after, rect, &markdown, &mut fresh_measurer);

        assert!(incremental_measurer.calls - before_edit < fresh_measurer.calls);
        assert_eq!(reused.height, full.height);
        assert_eq!(reused.spans.len(), full.spans.len());
        for (left, right) in reused.spans.iter().zip(full.spans.iter()) {
            assert_eq!(left.source, right.source);
            assert_eq!(left.baseline, right.baseline);
            assert_eq!(left.x, right.x);
            assert_eq!(left.text, right.text);
        }
    }

    #[test]
    fn draw_skips_spans_outside_viewport() {
        let source = (0..80)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let doc = pl_markdown::parse(&source);
        let rect = RectI::new(0, 0, 600, 200);
        let laid = layout(&doc, &source, rect, 0, &mut rr_text::ApproxMeasurer);
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let drawn = frame
            .commands
            .iter()
            .filter(|command| matches!(command, DrawCommand::Text { .. }))
            .count();
        assert!(
            drawn > 0,
            "there should be text commands inside the viewport"
        );
        assert!(
            drawn < laid.spans.len(),
            "spans outside the viewport should not generate draw commands"
        );
    }

    #[test]
    fn draw_passes_bold_style_to_text_commands() {
        let source = "plain **bold** text";
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 200);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );

        let has_bold = frame.commands.iter().any(|command| {
            matches!(
                command,
                DrawCommand::Text { text, weight, .. } if text.contains("bold") && *weight == BOLD_WEIGHT
            )
        });
        let has_regular = frame.commands.iter().any(|command| {
            matches!(
                command,
                DrawCommand::Text { text, weight, .. } if text.contains("plain") && *weight == 0
            )
        });
        assert!(has_bold, "bold span should emit a bold text command");
        assert!(has_regular, "plain span should not be marked bold");
    }

    #[test]
    fn only_h1_to_h3_are_bold_with_swash_embolden_weights() {
        let source = "# One\n## Two\n### Three\n#### Four\n##### Five\n###### Six\n";
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 400);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );

        let mut weights = Vec::new();
        for title in ["One", "Two", "Three", "Four", "Five", "Six"] {
            let weight = frame
                .commands
                .iter()
                .find_map(|command| match command {
                    DrawCommand::Text { text, weight, .. } if text == title => Some(*weight),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("heading {title} should emit a text command"));
            weights.push(weight);
        }
        assert_eq!(weights, vec![9, 8, 7, 0, 0, 0]);
        assert!(
            weights[..3]
                .iter()
                .all(|weight| rr_text::uses_swash_embolden(*weight)),
            "H1..=H3 should use swash outline emboldening weights: {weights:?}"
        );
    }

    #[test]
    fn draw_passes_italic_style_to_text_commands() {
        let source = "plain *italic* text";
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 200);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );

        let has_italic = frame.commands.iter().any(|command| {
            matches!(
                command,
                DrawCommand::Text {
                    text,
                    italic: true,
                    ..
                } if text.contains("italic")
            )
        });
        let has_regular = frame.commands.iter().any(|command| {
            matches!(
                command,
                DrawCommand::Text {
                    text,
                    italic: false,
                    ..
                } if text.contains("plain")
            )
        });
        assert!(has_italic, "italic span should emit an italic text command");
        assert!(has_regular, "plain span should not be marked italic");
    }

    #[test]
    fn inline_math_layouts_and_draws_glyphs() {
        let source = "Equation $E = mc^2$ holds";
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 200);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        let math = laid
            .spans
            .iter()
            .find(|span| span.math.is_some())
            .expect("math span");
        assert_eq!(&source[math.source.clone()], "$E = mc^2$");
        assert!(math.width > 0.0);
        assert!(
            math.chars.len() == 1,
            "the whole formula maps back to its source range"
        );

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let has_glyph = frame.commands.iter().any(
            |command| matches!(command, DrawCommand::Text { text, math: true, .. } if text == "E"),
        );
        assert!(
            has_glyph,
            "formula glyphs should emit draw commands with the math font"
        );
    }

    #[test]
    fn math_variables_are_italic_math_glyphs() {
        let source = "$E = mc^2$";
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 200);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );

        let variable = frame.commands.iter().find_map(|command| match command {
            DrawCommand::Text {
                text,
                math: true,
                italic,
                ..
            } if text == "m" => Some(*italic),
            _ => None,
        });
        assert_eq!(
            variable,
            Some(true),
            "formula variables should use serif italic glyphs"
        );

        let operator = frame.commands.iter().find_map(|command| match command {
            DrawCommand::Text {
                text,
                math: true,
                italic,
                ..
            } if text == "=" => Some(*italic),
            _ => None,
        });
        assert_eq!(
            operator,
            Some(false),
            "formula operators should use serif upright glyphs"
        );
    }

    #[test]
    fn greek_math_variables_draw_as_italic_math_glyphs() {
        let source = "$\\alpha + \\omega = \\sum$";
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 200);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );

        let alpha_italic = frame.commands.iter().find_map(|command| match command {
            DrawCommand::Text {
                text,
                math: true,
                italic,
                ..
            } if text == "α" => Some(*italic),
            _ => None,
        });
        assert_eq!(
            alpha_italic,
            Some(true),
            "Greek letters should be drawn with serif italic"
        );

        let sum_italic = frame.commands.iter().find_map(|command| match command {
            DrawCommand::Text {
                text,
                math: true,
                italic,
                ..
            } if text == "∑" => Some(*italic),
            _ => None,
        });
        assert_eq!(
            sum_italic,
            Some(false),
            "large operators should stay upright"
        );
    }

    #[test]
    fn display_math_emits_rule_and_taller_block() {
        let source = "$$\n\\frac{a+b}{c+d}\n$$\n";
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 400);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        let math_block = laid
            .blocks
            .iter()
            .find(|block| block.source.start == 0)
            .expect("math block");
        assert!(
            math_block.height > pl_theme::wysiwyg_line_height(),
            "a block formula should be taller than a normal line"
        );
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let has_rule = frame
            .commands
            .iter()
            .any(|command| matches!(command, DrawCommand::FillRect { .. }));
        assert!(has_rule, "the fraction bar should emit a rectangle command");
    }

    #[test]
    fn html_sub_sup_shrink_font_and_shift_baseline() {
        let source = "H<sub>2</sub>O E = mc<sup>2</sup>";
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 200);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        let plain = laid
            .spans
            .iter()
            .find(|span| span.text == "H")
            .expect("plain span");
        let sub = laid
            .spans
            .iter()
            .find(|span| span.style.sub)
            .expect("sub span");
        let sup = laid
            .spans
            .iter()
            .find(|span| span.style.sup)
            .expect("sup span");
        assert!(sub.font_size < plain.font_size);
        assert!(sup.font_size < plain.font_size);
        assert!(sub.baseline > plain.baseline, "subscript should sit lower");
        assert!(
            sup.baseline < plain.baseline,
            "superscript should sit higher"
        );
    }

    #[test]
    fn html_span_colors_and_backgrounds_reach_draw_commands() {
        let source = concat!(
            "<span style=\"color: red;\">red text</span>\n",
            "<span style=\"background-color: yellow;\">yellow background text</span>\n",
        );
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 200);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );

        let red = frame.commands.iter().any(|command| {
            matches!(
                command,
                DrawCommand::Text { text, color, .. }
                    if text.contains("red text") && *color == Color::rgb(255, 0, 0)
            )
        });
        assert!(red, "CSS color should reach the text draw command");
        let yellow = frame.commands.iter().any(|command| {
            matches!(
                command,
                DrawCommand::FillRect { color, .. } if *color == Color::rgb(255, 255, 0)
            )
        });
        assert!(yellow, "CSS background-color should draw a background");
    }

    #[test]
    fn crlf_html_layout_keeps_char_boundaries() {
        let source = concat!(
            "<div>\r\n",
            "  <p>This is an HTML paragraph. </p>\r\n",
            "</div>\r\n",
        );
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 400);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        assert!(laid.height > 0);
        for span in &laid.spans {
            assert!(
                source.is_char_boundary(span.source.start),
                "span start {:?} {:?}",
                span.source,
                span.text
            );
            assert!(
                source.is_char_boundary(span.source.end),
                "span end {:?} {:?}",
                span.source,
                span.text
            );
        }
    }

    #[test]
    fn collapsed_details_hides_content_and_draws_triangle() {
        let source = concat!(
            "<details>\n",
            "  <summary>Expand title</summary>\n",
            "  content one\n",
            "  content two\n",
            "</details>\n",
        );
        let doc = pl_markdown::parse(source);
        let start = source.find("<details>").unwrap();
        let rect = RectI::new(0, 0, 600, 400);
        let expanded = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        let collapsed_set = HashSet::from([start]);
        let collapsed = layout_with_details(
            &doc,
            source,
            rect,
            0,
            &mut rr_text::ApproxMeasurer,
            &collapsed_set,
        );
        assert!(expanded.blocks.len() > collapsed.blocks.len());
        assert!(collapsed
            .blocks
            .iter()
            .any(|block| block.details_summary && block.details_collapsed));
        assert!(collapsed
            .spans
            .iter()
            .any(|span| span.text.contains("Expand title")));
        assert!(!collapsed
            .spans
            .iter()
            .any(|span| span.text.contains("content one")));

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &collapsed,
            rect,
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let triangle = frame
            .commands
            .iter()
            .any(|command| matches!(command, DrawCommand::Text { text, .. } if text == "▸"));
        assert!(
            triangle,
            "collapsed state should draw a right-pointing triangle"
        );
    }

    #[test]
    fn html_table_draws_grid_and_cells() {
        let source = concat!(
            "<table><tr><th>Name</th><th>Type</th></tr>",
            "<tr><td>HTML</td><td>markup language</td></tr></table>",
        );
        let doc = pl_markdown::parse(source);
        assert!(doc
            .blocks
            .iter()
            .any(|block| block.kind == BlockKind::Table));
        let rect = RectI::new(0, 0, 600, 300);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);
        let table = laid
            .blocks
            .iter()
            .find(|block| block.visual == BlockVisual::Table)
            .expect("table visual");
        assert_eq!(table.grid.len(), 2);
        assert_eq!(table.cells.len(), 4);
    }

    #[test]
    fn code_block_uses_limn_token_colors() {
        let source = "```rust\nfn main() { let n = 42; } // note\n```";
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(0, 0, 600, 400);
        let laid = layout(&doc, source, rect, 0, &mut rr_text::ApproxMeasurer);

        let colored: Vec<&LaidSpan> = laid
            .spans
            .iter()
            .filter(|span| span.text != "rust" && span.color.is_some())
            .collect();
        let code: String = colored.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(code, "fn main() { let n = 42; } // note");
        let mut colors: Vec<Color> = Vec::new();
        for span in &colored {
            let color = span.color.unwrap();
            if !colors.contains(&color) {
                colors.push(color);
            }
        }
        assert!(
            colors.len() >= 3,
            "keywords, numbers, and comments should use different colors"
        );

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            rect,
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let keyword_color = frame.commands.iter().find_map(|command| match command {
            DrawCommand::Text { text, color, .. } if text == "fn" => Some(*color),
            _ => None,
        });
        assert!(keyword_color.is_some_and(|color| color != pl_theme::CODE));
        assert!(
            laid.spans
                .iter()
                .any(|span| span.text == "rust" && span.hidden),
            "language text must stay mapped but be replaced by the selector"
        );
    }

    #[test]
    fn code_block_info_can_be_read_and_copied() {
        let source = "```rust title=demo\nfn main() {}\n```\n";
        let start = source.find("```").unwrap();
        let range = code_block_language_range(source, start).expect("language range");
        assert_eq!(&source[range.clone()], "rust title=demo");
        assert_eq!(code_block_language(source, start).as_deref(), Some("rust"));
        assert_eq!(
            code_block_text(source, start).as_deref(),
            Some("fn main() {}")
        );

        let untagged = "```\nline one\nline two\n```";
        let start = untagged.find("```").unwrap();
        assert_eq!(
            code_block_language(untagged, start).as_deref(),
            Some("text")
        );
        assert_eq!(
            code_block_text(untagged, start).as_deref(),
            Some("line one\nline two")
        );

        // The quoted fence sits after earlier document text, so the info range must be
        // resolved in absolute coordinates, not relative to the fence line.
        let quoted = "before Markdown\n\n> ```javascript\n> console.log(\"hi\");\n> ```\nafter\n";
        let start = quoted.find("```").unwrap();
        let range = code_block_language_range(quoted, start).expect("quoted language range");
        assert_eq!(&quoted[range.clone()], "javascript");
        assert_eq!(
            code_block_language(quoted, start).as_deref(),
            Some("javascript")
        );
        assert_eq!(
            code_block_text(quoted, start).as_deref(),
            Some("console.log(\"hi\");")
        );
    }

    #[test]
    fn trailing_newline_adds_visual_line_and_caret_anchor() {
        let source = "body\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let body = laid
            .spans
            .iter()
            .find(|span| span.text == "body")
            .expect("body span");
        let caret = offset_to_point(&laid, source.len()).expect("trailing caret anchor");

        assert!(caret.baseline > body.baseline);
        assert_eq!(laid.blocks.last().unwrap().source.end, source.len());
    }

    #[test]
    fn empty_document_has_caret_anchor() {
        let doc = pl_markdown::parse("");
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, "", RectI::new(0, 0, 600, 400), 0, &mut measurer);

        assert_eq!(laid.blocks.len(), 1);
        assert!(offset_to_point(&laid, 0).unwrap().baseline > 0);
    }

    #[test]
    fn paragraph_separator_is_hidden_but_keeps_caret_anchor() {
        let source = "a\n\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);

        assert_eq!(laid.blocks.len(), 2);
        let separator = offset_to_point(&laid, 2).expect("separator caret anchor");
        let paragraph = offset_to_point(&laid, 3).expect("new paragraph caret anchor");
        assert_eq!(separator.baseline, paragraph.baseline);
        let body = laid
            .spans
            .iter()
            .find(|span| span.text == "a")
            .expect("body span");
        assert!(paragraph.baseline > body.baseline);
    }

    #[test]
    fn trailing_spaces_before_single_separator_add_in_paragraph_line() {
        let source = "段落5\n\nd      \n\n段落6";
        let layout = laid(source);
        let baseline = |text: &str| {
            layout
                .spans
                .iter()
                .find(|span| span.text == text)
                .unwrap_or_else(|| panic!("missing span: {text}"))
                .baseline
        };
        let gap = pl_theme::wysiwyg_line_height() + 6;
        assert_eq!(baseline("d") - baseline("段落5"), gap);
        assert_eq!(
            baseline("段落6") - baseline("d"),
            pl_theme::wysiwyg_paragraph_line_height() + gap,
            "the empty hard-break line stays inside the paragraph"
        );
    }

    #[test]
    fn hard_break_at_paragraph_end_keeps_empty_line_for_caret() {
        let source = "段落6  \n\n\n段落7";
        let layout = laid(source);
        let first = layout
            .spans
            .iter()
            .find(|span| span.text == "段落6")
            .expect("first paragraph");
        let next = layout
            .spans
            .iter()
            .find(|span| span.text == "段落7")
            .expect("next paragraph");
        let caret = offset_to_point(&layout, "段落6  \n".len()).expect("continuation caret");

        assert_eq!(
            caret.baseline,
            first.baseline + pl_theme::wysiwyg_paragraph_line_height()
        );
        assert_eq!(caret.x, first.x);
        assert!(
            caret.baseline < next.baseline,
            "continuation line must stay above the next paragraph"
        );
        let typed = laid("段落6  \nX\n\n段落7");
        let typed_caret = offset_to_point(&typed, "段落6  \nX".len()).expect("typed caret");
        assert_eq!(typed_caret.baseline, caret.baseline);
    }

    #[test]
    fn hard_break_at_document_end_keeps_single_continuation_line() {
        let source = "abc  \n";
        let laid = laid(source);
        let first = laid
            .spans
            .iter()
            .find(|span| span.text == "abc")
            .expect("paragraph");
        let caret = offset_to_point(&laid, source.len()).expect("continuation caret");

        assert_eq!(
            caret.baseline,
            first.baseline + pl_theme::wysiwyg_paragraph_line_height()
        );
    }

    #[test]
    fn pending_hard_break_matches_typed_layout_without_editing_source() {
        for (source, pending_offset, typed) in [
            ("段落6\n\n段落7", "段落6".len(), "段落6  \nX\n\n段落7"),
            ("行1\n行2", "行1".len(), "行1  \nX\n行2"),
            ("行1\n行2", "行1\n行2".len(), "行1\n行2  \nX"),
            ("行1\n行2abc", "行1\n行2".len(), "行1\n行2  \nXabc"),
            ("hello world", "hello".len(), "hello  \nX world"),
        ] {
            let doc = pl_markdown::parse(source);
            let rect = RectI::new(0, 0, 600, 400);
            let mut measurer = rr_text::ApproxMeasurer;
            let plain = layout(&doc, source, rect, 0, &mut measurer);
            let with_pending = layout_with_images(
                &doc,
                source,
                rect,
                0,
                &mut measurer,
                &[],
                true,
                &HashSet::new(),
                Some(pending_offset),
            );
            let typed_layout = laid(typed);
            let typed_offset = typed.find('X').unwrap();

            let pending_caret =
                offset_to_point(&with_pending, pending_offset).expect("pending caret");
            let typed_caret = offset_to_point(&typed_layout, typed_offset).expect("typed caret");
            assert_eq!(
                pending_caret.baseline, typed_caret.baseline,
                "{source:?} @ {pending_offset}"
            );
            assert_eq!(
                pending_caret.x, typed_caret.x,
                "{source:?} @ {pending_offset}"
            );
            let plain_caret = offset_to_point(&plain, pending_offset).expect("plain caret");
            assert!(pending_caret.baseline > plain_caret.baseline, "{source:?}");
            assert_eq!(
                with_pending.height, typed_layout.height,
                "pending height must match the typed layout for {source:?} @ {pending_offset}"
            );
        }
    }

    #[test]
    fn consecutive_hard_break_pending_carets_advance_one_in_paragraph_line() {
        let rect = RectI::new(0, 0, 600, 400);
        let mut measurer = rr_text::ApproxMeasurer;
        // Source and pending caret offsets produced by pressing Shift+Enter three times at
        // the end of "行1" in "行1\n\n行2".
        for (source, pending) in [
            ("行1\n\n行2", "行1".len()),
            ("行1  \n\n\n行2", "行1  \n".len()),
            ("行1  \n  \n\n\n行2", "行1  \n  \n".len()),
        ] {
            let doc = pl_markdown::parse(source);
            let layout = layout_with_images(
                &doc,
                source,
                rect,
                0,
                &mut measurer,
                &[],
                true,
                &HashSet::new(),
                Some(pending),
            );
            let caret = offset_to_point(&layout, pending).expect("pending caret");
            let first = layout
                .spans
                .iter()
                .find(|span| span.text == "行1")
                .expect("first line");
            let expected_line = match source {
                "行1\n\n行2" => 1,
                "行1  \n\n\n行2" => 2,
                _ => 3,
            };
            assert_eq!(
                caret.x, first.x,
                "pending caret must stay at the paragraph indent: {source:?}"
            );
            assert_eq!(
                caret.baseline,
                first.baseline + expected_line * pl_theme::wysiwyg_paragraph_line_height(),
                "source {source:?} pending {pending}"
            );
            assert_eq!(
                layout.pending_caret.map(|(offset, _)| offset),
                Some(pending)
            );
        }
    }

    #[test]
    fn typed_hard_break_chain_keeps_empty_and_text_lines_in_one_paragraph() {
        let source = "行1  \n  \n  \nX\n\n行2";
        let layout = laid(source);
        let baseline = |text: &str| {
            layout
                .spans
                .iter()
                .find(|span| span.text == text)
                .unwrap_or_else(|| panic!("missing span: {text}"))
                .baseline
        };
        let empty = offset_to_point(&layout, "行1  \n".len()).expect("first empty line caret");
        let empty2 =
            offset_to_point(&layout, "行1  \n  \n".len()).expect("second empty line caret");
        let step = pl_theme::wysiwyg_paragraph_line_height();
        assert_eq!(empty.baseline, baseline("行1") + step);
        assert_eq!(empty2.baseline, empty.baseline + step);
        assert_eq!(baseline("X"), empty2.baseline + step);
        assert_eq!(
            baseline("行2") - baseline("X"),
            pl_theme::wysiwyg_line_height() + 6,
            "the next paragraph keeps the normal paragraph gap"
        );
    }

    #[test]
    fn pending_hard_break_moves_caret_in_list_quote_heading_and_empty_line() {
        let rect = RectI::new(0, 0, 600, 400);
        let mut measurer = rr_text::ApproxMeasurer;
        for (source, pending) in [
            ("- item", "- item".len()),
            ("- item", "- it".len()),
            ("> quote", "> quote".len()),
            ("> quote", "> qu".len()),
            ("# head", "# head".len()),
            ("", 0usize),
        ] {
            let doc = pl_markdown::parse(source);
            let plain = layout(&doc, source, rect, 0, &mut measurer);
            let with_pending = layout_with_images(
                &doc,
                source,
                rect,
                0,
                &mut measurer,
                &[],
                true,
                &HashSet::new(),
                Some(pending),
            );
            let pending_caret = offset_to_point(&with_pending, pending).expect("pending caret");
            let plain_caret = offset_to_point(&plain, pending).expect("plain caret");
            assert!(
                pending_caret.baseline > plain_caret.baseline,
                "source {source:?} pending {pending}"
            );
            assert_eq!(
                with_pending.pending_caret.map(|(offset, _)| offset),
                Some(pending),
                "source {source:?} pending {pending}"
            );
            assert!(
                with_pending.height > plain.height,
                "source {source:?} pending {pending}"
            );
        }
    }

    #[test]
    fn hard_break_stays_in_the_same_paragraph() {
        let source = "first line  \nsecond line";
        let laid = laid(source);
        assert_eq!(laid.blocks.len(), 1);
        let first = caret_baseline(source, 0);
        let second = caret_baseline(source, source.find("second line").unwrap());
        assert!(second > first);
    }

    #[test]
    fn lines_within_one_paragraph_are_tighter_than_paragraph_gap() {
        let source = "first line  \nsecond line\n\nnext paragraph";
        let laid = laid(source);
        let baseline = |text: &str| {
            laid.spans
                .iter()
                .find(|span| span.text.contains(text))
                .unwrap_or_else(|| panic!("missing span: {text}"))
                .baseline
        };
        let inside = baseline("second line") - baseline("first line");
        let between = baseline("next paragraph") - baseline("second line");
        assert_eq!(inside, pl_theme::wysiwyg_paragraph_line_height());
        assert_eq!(
            between,
            pl_theme::wysiwyg_line_height() + 6,
            "paragraph separation should stay on the block grid"
        );
        assert!(inside < between);
    }

    #[test]
    fn unordered_list_markers_vary_by_depth() {
        let source = "- apple\n  - red orange\n    - small mandarin\n      - level four";
        let laid = laid(source);
        let markers = laid
            .spans
            .iter()
            .filter(|span| span.source.is_empty() && !span.text.is_empty())
            .map(|span| span.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(markers, ["• ", "◦ ", "▪ ", "• "]);
    }

    #[test]
    fn list_item_gaps_match_paragraph_line_spacing() {
        let paragraph = "first line  \nsecond line";
        let paragraph_layout = laid(paragraph);
        let paragraph_baseline = |text: &str| {
            paragraph_layout
                .spans
                .iter()
                .find(|span| span.text.contains(text))
                .unwrap_or_else(|| panic!("missing span: {text}"))
                .baseline
        };
        let expected = paragraph_baseline("second line") - paragraph_baseline("first line");

        for source in [
            "- one\n- two\n- three",
            "1. one\n2. two\n3. three",
            "- [ ] one\n- [x] two\n- [ ] three",
        ] {
            let list_layout = laid(source);
            let baseline = |text: &str| {
                list_layout
                    .spans
                    .iter()
                    .find(|span| span.text == text)
                    .unwrap_or_else(|| panic!("missing span: {text}"))
                    .baseline
            };
            assert_eq!(
                baseline("two") - baseline("one"),
                expected,
                "list item spacing should match paragraph line spacing for {source:?}"
            );
            assert_eq!(
                baseline("three") - baseline("two"),
                expected,
                "list item spacing should match paragraph line spacing for {source:?}"
            );
        }
    }

    #[test]
    fn separate_unordered_lists_keep_a_visual_gap() {
        let source = "* item A\r\n* item B\r\n\r\n+ item C\r\n+ item D\r\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let baseline = |text: &str| {
            laid.spans
                .iter()
                .find(|span| span.text == text)
                .unwrap_or_else(|| panic!("missing span: {text}"))
                .baseline
        };
        let gap_inside = baseline("item B") - baseline("item A");
        let gap_between = baseline("item C") - baseline("item B");
        assert!(
            gap_between > gap_inside,
            "gap between separate lists should exceed gap inside one list: {gap_inside} vs {gap_between}"
        );
    }

    #[test]
    fn nested_list_parent_does_not_gain_blank_line_height() {
        let source =
            "- apple\n- banana\n- orange\n  - red orange\n  - sweet orange\n    - small sweet orange\n    - large sweet orange\n- grapes\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let baseline = |text: &str| {
            laid.spans
                .iter()
                .find(|span| span.text == text)
                .unwrap_or_else(|| panic!("missing span: {text}"))
                .baseline
        };
        let sibling_gap = baseline("banana") - baseline("apple");
        let parent_to_child_gap = baseline("red orange") - baseline("orange");
        assert_eq!(
            parent_to_child_gap, sibling_gap,
            "nested children should follow the parent with normal item spacing"
        );
    }

    #[test]
    fn nested_list_after_blank_line_keeps_parent_spacing() {
        let source = "1. Ordered item one\n2. Ordered item two\n   - Nested item\n   - Another nested item\n\n- [x] A completed task\n";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        let baseline = |text: &str| {
            laid.spans
                .iter()
                .find(|span| span.text == text)
                .unwrap_or_else(|| panic!("missing span: {text}"))
                .baseline
        };
        let sibling_gap = baseline("Ordered item two") - baseline("Ordered item one");
        let parent_to_child_gap = baseline("Nested item") - baseline("Ordered item two");
        assert_eq!(
            parent_to_child_gap, sibling_gap,
            "a blank line after a nested subtree must not add a line before its first child"
        );
    }

    #[test]
    fn list_marker_and_first_line_share_baseline() {
        let source = "- Block-based editing";
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);

        assert_eq!(laid.blocks.len(), 1);
        let marker = laid
            .spans
            .iter()
            .find(|span| span.text == "• ")
            .expect("bullet marker");
        let text = laid
            .spans
            .iter()
            .find(|span| span.text.contains("Block-based"))
            .expect("item text");
        assert_eq!(marker.baseline, text.baseline);
        assert!(text.x > marker.x);
    }

    fn caret_baseline(source: &str, offset: usize) -> i32 {
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
        offset_to_point(&laid, offset)
            .expect("caret anchor")
            .baseline
    }

    #[test]
    fn caret_advances_past_trailing_space() {
        let source = "body ";
        let laid = laid(source);
        let caret = offset_to_point(&laid, source.len()).expect("caret after space");
        let before = offset_to_point(&laid, "body".len()).expect("caret before space");
        assert!(
            caret.x > before.x,
            "caret should advance past the trailing space: {} vs {}",
            caret.x,
            before.x
        );
    }

    #[test]
    fn caret_advances_past_space_only_line() {
        let source = " ";
        let laid = laid(source);
        let start = offset_to_point(&laid, 0).expect("caret at start");
        let end = offset_to_point(&laid, source.len()).expect("caret after space");
        assert!(
            end.x > start.x,
            "caret should advance past the space: {} vs {}",
            end.x,
            start.x
        );
    }

    #[test]
    fn paragraph_after_list_uses_normal_paragraph_spacing() {
        let source = "- list item\n\nnew paragraph";
        let list_layout = laid(source);
        let baseline = |text: &str| {
            list_layout
                .spans
                .iter()
                .find(|span| span.text == text)
                .unwrap_or_else(|| panic!("missing span: {text}"))
                .baseline
        };
        let list_gap = baseline("new paragraph") - baseline("list item");

        let plain = "first paragraph\n\nsecond paragraph";
        let plain_laid = laid(plain);
        let plain_baseline = |text: &str| {
            plain_laid
                .spans
                .iter()
                .find(|span| span.text == text)
                .unwrap_or_else(|| panic!("missing span: {text}"))
                .baseline
        };
        let paragraph_gap = plain_baseline("second paragraph") - plain_baseline("first paragraph");

        assert_eq!(
            list_gap, paragraph_gap,
            "paragraph after a list should not carry an extra blank line of spacing: {list_gap} vs {paragraph_gap}"
        );
    }

    #[test]
    fn caret_after_empty_list_exit_starts_at_paragraph_origin() {
        let source = "- item\n\n";
        let laid = laid(source);
        let point = offset_to_point(&laid, source.len()).expect("caret anchor");
        assert_eq!(
            point.x, 0,
            "caret should sit at the new paragraph's left edge"
        );
    }

    #[test]
    fn list_trailing_blank_offsets_keep_paragraph_anchors() {
        let source = "* list item\n\n\nnext paragraph";
        let laid = laid(source);
        let separator = offset_to_point(&laid, 12).expect("separator anchor");
        let blank_paragraph = offset_to_point(&laid, 13).expect("blank paragraph anchor");
        let paragraph = laid
            .spans
            .iter()
            .find(|span| span.text == "next paragraph")
            .expect("following paragraph");

        assert_eq!(separator.x, 0);
        assert_eq!(blank_paragraph.x, paragraph.x);
        assert_eq!(blank_paragraph.baseline, paragraph.baseline);
    }

    #[test]
    fn list_trailing_anchor_stays_on_new_paragraph_line() {
        let source = "* list item\n\n";
        let laid = laid(source);
        let baselines: Vec<_> = laid
            .spans
            .iter()
            .filter(|span| span.source == (source.len()..source.len()))
            .map(|span| span.baseline)
            .collect();
        assert!(
            baselines.len() >= 2,
            "list end and new paragraph should both provide anchors"
        );
        assert!(
            baselines.windows(2).all(|pair| pair[0] == pair[1]),
            "list trailing anchor must not sit below the new paragraph: {baselines:?}"
        );
    }

    #[test]
    fn interior_blank_line_is_a_hidden_paragraph_separator() {
        let source = "a\n\nb";
        let first = caret_baseline(source, 1);
        let separator = caret_baseline(source, 2);
        let last = caret_baseline(source, 3);
        assert_eq!(separator, last);
        assert!(last > first);
    }

    #[test]
    fn ordered_list_enter_places_caret_on_new_item() {
        let source = "1. first\n2. ";
        let first = caret_baseline(source, source.find("first").unwrap());
        let caret = caret_baseline(source, source.len());
        assert!(caret > first);
    }

    #[test]
    fn quote_enter_places_caret_on_new_quote_line() {
        let source = "> quote\n> ";
        let first = caret_baseline(source, source.find("quote").unwrap());
        let caret = caret_baseline(source, source.len());
        assert!(caret > first);
    }

    #[test]
    fn quote_trailing_line_takes_height_and_extends_bar() {
        let source = "> quote\n> \nnext paragraph";
        let laid = laid(source);
        let quote = &laid.blocks[0];
        let following = &laid.blocks[1];
        assert_eq!(quote.visual, BlockVisual::Quote);
        assert!(
            quote.height >= 2 * pl_theme::wysiwyg_line_height(),
            "empty quote line must take vertical space: {}",
            quote.height
        );
        assert_eq!(quote.y + quote.height, following.y);

        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            RectI::new(0, 0, 600, 400),
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );
        let bar = quote.quote_bars[0];
        let covers = frame.commands.iter().any(|command| match command {
            DrawCommand::Line {
                x0,
                x1,
                y0,
                y1,
                color,
                ..
            } => {
                x0 == x1
                    && *x0 == bar.x
                    && *color == pl_theme::QUOTE
                    && *y0 <= quote.y + QUOTE_BAR_INSET
                    && *y1 >= quote.y + quote.height - QUOTE_BAR_INSET
            }
            _ => false,
        });
        assert!(covers, "quote bar must extend onto the empty line");
    }

    #[test]
    fn quote_exit_blank_line_pushes_following_paragraph_down() {
        let source = "> quote\n\nnext paragraph";
        let laid = laid(source);
        assert_eq!(laid.blocks.len(), 3);
        let quote = &laid.blocks[0];
        let blank = &laid.blocks[1];
        let paragraph = &laid.blocks[2];
        assert_eq!(quote.visual, BlockVisual::Quote);
        assert!(blank.y > quote.y);
        assert!(paragraph.y > blank.y);

        let blank_offset = source.find('\n').unwrap() + 1;
        let paragraph_offset = source.find("next paragraph").unwrap();
        let blank_caret = offset_to_point(&laid, blank_offset).expect("blank caret anchor");
        let paragraph_caret =
            offset_to_point(&laid, paragraph_offset).expect("paragraph caret anchor");
        assert!(blank_caret.baseline < paragraph_caret.baseline);
    }

    #[test]
    fn quote_exit_does_not_pull_following_paragraph_up() {
        let before_exit = laid("> quote\n> \nnext paragraph");
        let after_exit = laid("> quote\n\nnext paragraph");
        let before = before_exit.blocks.last().expect("paragraph before exit");
        let after = after_exit.blocks.last().expect("paragraph after exit");
        assert!(
            after.y >= before.y,
            "exiting the empty quote line must not pull the next paragraph onto the caret"
        );
    }

    #[test]
    fn nested_quote_exit_blank_line_pushes_following_paragraph_down() {
        let source = "> > level 2\n\nnext paragraph";
        let laid = laid(source);
        assert_eq!(laid.blocks.len(), 3);
        assert_eq!(laid.blocks[0].quote_bars.len(), 2);
        assert!(laid.blocks[2].y > laid.blocks[1].y);
    }

    #[test]
    fn nested_quote_trailing_line_takes_height() {
        let source = "> > level 2\n> > \nnext paragraph";
        let laid = laid(source);
        let quote = &laid.blocks[0];
        assert_eq!(quote.quote_bars.len(), 2);
        assert!(
            quote.height >= 2 * pl_theme::wysiwyg_line_height(),
            "empty nested quote line must take vertical space: {}",
            quote.height
        );
        assert_eq!(quote.y + quote.height, laid.blocks[1].y);
    }

    #[test]
    fn deleting_dedicated_hard_break_line_relayouts_paragraph() {
        let dedicated = "有\n\n段落3  \n\n\n在在在\n\n段落4";
        let single = "有\n\n段落3  \n\n在在在\n\n段落4";
        assert!(assert_incremental_layout_parity(dedicated, single));
        assert!(assert_incremental_layout_parity(single, dedicated));
    }

    #[test]
    fn task_list_enter_places_caret_on_new_item() {
        let source = "- [ ] task\n- [ ] ";
        let first = caret_baseline(source, source.find("task").unwrap());
        let caret = caret_baseline(source, source.len());
        assert!(caret > first);
    }

    #[test]
    fn repeated_ordered_enter_advances_each_item() {
        let source = "1. a\n2. b\n3. ";
        let first = caret_baseline(source, source.find("a").unwrap());
        let second = caret_baseline(source, source.find("b").unwrap());
        let caret = caret_baseline(source, source.len());
        assert!(second > first);
        assert!(caret > second);
    }

    fn laid(source: &str) -> DocLayout {
        let doc = pl_markdown::parse(source);
        let mut measurer = rr_text::ApproxMeasurer;
        layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer)
    }

    #[test]
    fn empty_quote_line_between_text_pushes_following_line_down() {
        let source = "> line 1\n> \n> line 2";
        let laid = laid(source);
        let quote = &laid.blocks[0];
        assert_eq!(quote.visual, BlockVisual::Quote);
        assert!(quote.height >= 3 * pl_theme::wysiwyg_line_height());

        let blank_start = source.find("> \n").expect("empty quote marker") + 1;
        let caret = caret_baseline(source, blank_start + 1);
        let following = caret_baseline(source, source.find("line 2").expect("following line"));
        assert_eq!(
            caret,
            quote.y + 2 * pl_theme::wysiwyg_line_height() - TEXT_BASELINE_INSET
        );
        assert_eq!(
            following,
            quote.y + 3 * pl_theme::wysiwyg_line_height() - TEXT_BASELINE_INSET
        );
        assert!(caret < following);
    }

    #[test]
    fn nested_empty_quote_line_between_text_pushes_following_line_down() {
        let source = "> > level2 first\n> > \n> > level2 second";
        let caret = caret_baseline(
            source,
            source.find("> > \n").expect("empty nested quote") + 4,
        );
        let following = caret_baseline(
            source,
            source.find("level2 second").expect("following line"),
        );
        assert!(caret < following);
    }

    #[test]
    fn enter_between_two_quote_paragraphs_keeps_caret_on_new_quote_line() {
        let source = "> quote para 1\n> \n\n> quote para 2";
        let blank_start = source.find("> \n").expect("new quote line");
        let blank_end = blank_start + 2;
        let blank_start_baseline = caret_baseline(source, blank_start);
        let blank_end_baseline = caret_baseline(source, blank_end);
        let following_baseline = caret_baseline(source, source.find("quote para 2").unwrap());
        assert_eq!(blank_start_baseline, blank_end_baseline);
        assert!(blank_end_baseline < following_baseline);
    }

    #[test]
    fn clicking_empty_quote_line_places_caret_after_marker() {
        let source = "> line 1\n> \n> line 2";
        let laid = laid(source);
        let caret = offset_to_point(&laid, source.find("> \n").unwrap() + 2).unwrap();
        let hit = hit_to_offset(&laid, source, (caret.x, caret.baseline - 5));
        assert_eq!(hit, Some(source.find("> \n").unwrap() + 2));
    }

    #[test]
    fn multiple_empty_quote_lines_each_take_a_visual_line() {
        let source = "> line 1\n> \n> line 2\n> \n> line 3";
        let laid = laid(source);
        assert!(laid.blocks[0].height >= 5 * pl_theme::wysiwyg_line_height());
        let first = caret_baseline(source, source.find("> \n").expect("first blank") + 2);
        let second = caret_baseline(source, source.rfind("> \n").expect("second blank") + 2);
        let third = caret_baseline(source, source.find("line 3").expect("last line"));
        assert!(first < second && second < third);
    }

    #[test]
    fn bare_marker_without_space_renders_as_text_instead_of_bullet() {
        let plain = laid("-");
        assert!(!plain.spans.iter().any(|span| span.text.contains('•')));
        assert!(plain.spans.iter().any(|span| span.text == "-"));

        let list = laid("- ");
        assert!(list.spans.iter().any(|span| span.text.contains('•')));
    }

    #[test]
    fn task_list_uses_checkbox_geometry_instead_of_glyphs() {
        let source = "- [x] checked\n- [ ] unchecked";
        let laid = laid(source);

        assert_eq!(laid.checkboxes.len(), 2);
        assert!(laid.checkboxes[0].checked);
        assert!(!laid.checkboxes[1].checked);
        assert_eq!(laid.checkboxes[0].source, 0);
        assert_eq!(laid.checkboxes[1].source, source.find("- [ ]").unwrap());
        assert!(!laid
            .spans
            .iter()
            .any(|span| span.text.contains('☑') || span.text.contains('☐')));

        let checked = laid
            .spans
            .iter()
            .find(|span| span.text == "checked")
            .expect("checked label");
        assert!(checked.x >= laid.checkboxes[0].rect.x + laid.checkboxes[0].rect.width);
        assert_eq!(
            checked.baseline - laid.checkboxes[0].rect.y,
            TASK_BOX_SIZE - 2
        );
    }

    #[test]
    fn task_checkboxes_draw_as_antialiased_icons() {
        let laid = laid("- [x] checked\n- [ ] unchecked");
        let mut frame = Frame::new();
        draw(
            &mut frame,
            &laid,
            RectI::new(0, 0, 600, 400),
            0,
            None,
            "",
            None,
            &[],
            &mut rr_text::ApproxMeasurer,
        );

        let images: Vec<_> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Image { width, height, .. }
                    if *width == TASK_BOX_SIZE && *height == TASK_BOX_SIZE =>
                {
                    Some((*width, *height))
                }
                _ => None,
            })
            .collect();
        assert_eq!(images.len(), 2);
    }

    #[test]
    fn click_right_of_line_end_stays_on_that_line() {
        let source = "first line\nsecond line";
        let laid = laid(source);
        let span = laid
            .spans
            .iter()
            .find(|span| span.text.contains("first line"))
            .expect("first line span");
        let point = (span.x + span.width.round() as i32 + 80, span.baseline);
        assert_eq!(
            hit_to_offset(&laid, source, point),
            Some(source.find('\n').unwrap())
        );
    }

    #[test]
    fn click_right_of_last_line_stays_at_end() {
        let source = "only line";
        let laid = laid(source);
        let span = laid
            .spans
            .iter()
            .find(|span| span.text.contains("only line"))
            .expect("line span");
        let point = (span.x + span.width.round() as i32 + 80, span.baseline);
        assert_eq!(hit_to_offset(&laid, source, point), Some(source.len()));
    }

    #[test]
    fn click_right_of_list_item_stays_on_item() {
        let source = "- task\n- next";
        let laid = laid(source);
        let span = laid
            .spans
            .iter()
            .find(|span| span.text.contains("task"))
            .expect("item text span");
        let point = (span.x + span.width.round() as i32 + 80, span.baseline);
        assert_eq!(
            hit_to_offset(&laid, source, point),
            Some(source.find('\n').unwrap())
        );
    }

    #[test]
    fn click_left_of_line_start_stays_at_start() {
        let source = "first line";
        let laid = laid(source);
        let span = laid
            .spans
            .iter()
            .find(|span| span.text.contains("first line"))
            .expect("line span");
        let point = (span.x - 50, span.baseline);
        assert_eq!(hit_to_offset(&laid, source, point), Some(0));
    }

    #[test]
    fn click_empty_paragraph_lands_on_second_blank_line() {
        let source = "A\n\n\n\nB";
        let laid = laid(source);
        let second_blank = source.find("\n\n\n\n").unwrap() + 2;
        let empty_block = laid
            .blocks
            .iter()
            .find(|block| block.source == (second_blank..second_blank))
            .expect("visible empty paragraph block");
        let point = (empty_block.x + 5, empty_block.y + empty_block.height / 2);
        assert_eq!(hit_to_offset(&laid, source, point), Some(second_blank));
    }

    #[test]
    fn click_empty_paragraphs_use_second_and_fourth_blank_lines() {
        let source = "A\n\n\n\n\n\nB";
        let laid = laid(source);
        let run = source.find("\n\n\n\n\n\n").unwrap();
        let expected: Vec<usize> = [run + 2, run + 4].to_vec();
        let mut empty_blocks: Vec<_> = laid
            .blocks
            .iter()
            .filter(|block| block.source.start == block.source.end)
            .filter(|block| block.source.start > run && block.source.end < source.len())
            .collect();
        empty_blocks.sort_by_key(|block| block.y);
        let offsets: Vec<Option<usize>> = empty_blocks
            .iter()
            .map(|block| hit_to_offset(&laid, source, (block.x + 5, block.y + block.height / 2)))
            .collect();
        assert_eq!(offsets, expected.into_iter().map(Some).collect::<Vec<_>>());
    }

    #[test]
    fn heading_marker_space_places_caret_at_heading_text_origin() {
        for (source, content_start, expected_font) in [
            ("# ", 2, HEADING_1_FONT_SIZE),
            ("## ", 3, 26.0),
            ("# \n", 2, HEADING_1_FONT_SIZE),
            ("# \nBody", 2, HEADING_1_FONT_SIZE),
            ("# \n\nBody", 2, HEADING_1_FONT_SIZE),
            ("#   \nBody", 4, HEADING_1_FONT_SIZE),
            ("##  \nBody", 4, 26.0),
            ("> # \nBody", 4, HEADING_1_FONT_SIZE),
        ] {
            let doc = pl_markdown::parse(source);
            let mut measurer = rr_text::ApproxMeasurer;
            let laid = layout(&doc, source, RectI::new(0, 0, 600, 400), 0, &mut measurer);
            let caret = offset_to_point(&laid, content_start)
                .unwrap_or_else(|| panic!("caret anchor at content start for {source:?}"));
            let heading_block = laid
                .blocks
                .iter()
                .find(
                    |block| matches!(block.source.start, start if source[start..].starts_with('#')),
                )
                .unwrap_or_else(|| panic!("heading block for {source:?}"));
            assert_eq!(
                caret.font_size, expected_font,
                "caret height for {source:?}"
            );
            assert_eq!(
                caret.x, heading_block.x,
                "caret should sit at the heading text start for {source:?}"
            );
            assert_eq!(
                caret.baseline,
                heading_block.y + ((expected_font + 10.0).round() as i32) - TEXT_BASELINE_INSET,
                "caret should sit on the heading's first line for {source:?}"
            );
            assert!(
                heading_block.height >= (expected_font + 10.0).round() as i32,
                "empty heading should reserve one line for {source:?}"
            );
            assert_eq!(
                hit_to_offset(&laid, source, (heading_block.x + 1, heading_block.y + 8)),
                Some(content_start),
                "clicking an empty heading should land after its marker for {source:?}"
            );
        }
    }

    #[test]
    fn sub_and_sup_spans_stay_clickable_with_their_visual_line() {
        let source = "H<sub>2</sub>O E = mc<sup>2</sup>";
        let laid = laid(source);
        for span in &laid.spans {
            if span.hidden || span.width <= 0.0 || span.text.is_empty() {
                continue;
            }
            for character in &span.chars {
                if character.width <= 0.0 || character.source.start == character.source.end {
                    continue;
                }
                let x = span.x + (character.x + character.width / 2.0).round() as i32;
                for dy in [-8, -4, 0, 2, 4] {
                    let y = span.baseline + dy;
                    let offset =
                        hit_to_offset(&laid, source, (x, y)).expect("offset within a visual line");
                    assert!(
                        offset >= character.source.start && offset <= character.source.end,
                        "clicking {:?} in {source:?} at ({x},{y}) landed at {offset}, expected {:?}",
                        span.text,
                        character.source
                    );
                }
            }
        }
    }

    #[test]
    fn drag_down_between_lines_never_overshoots_the_next_line() {
        let source = "first line\nsecond line";
        let laid = laid(source);
        let first = laid
            .spans
            .iter()
            .find(|span| span.text.contains("first line"))
            .expect("first line span");
        let second = laid
            .spans
            .iter()
            .find(|span| span.text.contains("second line"))
            .expect("second line span");
        let x = second.x + 1;
        let cursor_line_offset =
            hit_to_offset(&laid, source, (x, second.baseline)).expect("offset on the second line");
        let mut previous = 0;
        for y in first.baseline..=second.baseline {
            let offset = hit_to_offset(&laid, source, (x, y)).expect("offset along the drag");
            assert!(
                offset >= previous,
                "drag selection moved backwards at y={y}: {offset} < {previous}"
            );
            assert!(
                offset <= cursor_line_offset,
                "drag selection overshot the cursor line at y={y}: {offset} > {cursor_line_offset}"
            );
            previous = offset;
        }
    }

    /// Lay out a single-code-block source and return the laid block plus layout.
    fn laid_mermaid(source: &str) -> DocLayout {
        let doc = pl_markdown::parse(source);
        let rect = RectI::new(12, 20, 520, 400);
        let mut measurer = rr_text::ApproxMeasurer;
        layout(&doc, source, rect, 0, &mut measurer)
    }

    #[test]
    fn mermaid_block_renders_as_a_diagram() {
        let source =
            "```mermaid\nflowchart TD\nA[开始] --> B{是否登录}\nB -->|是| C[进入系统]\n```";
        let laid = laid_mermaid(source);
        let block = laid
            .blocks
            .iter()
            .find(|block| block.visual == BlockVisual::Diagram)
            .expect("mermaid block should render as a diagram");
        let diagram = block.mermaid.as_ref().expect("diagram attached");
        assert!(
            diagram
                .shapes
                .iter()
                .any(|shape| matches!(shape, pl_mermaid::Shape::Diamond { .. })),
            "the decision node must be a diamond"
        );
        assert!(!diagram.texts.is_empty());
    }

    #[test]
    fn invalid_mermaid_falls_back_to_a_code_block() {
        let source = "```mermaid\nflowchart TD\nA[未闭合\n```";
        let laid = laid_mermaid(source);
        assert!(
            laid.blocks
                .iter()
                .any(|block| block.visual == BlockVisual::Code && block.mermaid.is_none()),
            "unparsable mermaid falls back to a plain code block"
        );
    }

    #[test]
    fn non_mermaid_code_blocks_are_unaffected() {
        let laid = laid_mermaid("```rust\nfn main() {}\n```");
        assert!(
            laid.blocks
                .iter()
                .all(|block| block.visual == BlockVisual::Code && block.mermaid.is_none()),
            "ordinary code blocks stay code blocks"
        );
    }

    #[test]
    fn diagram_draw_commands_are_emitted() {
        use rr_core::RectI;
        let source = "```mermaid\nsequenceDiagram\nA->>B: hi\n```";
        let laid = laid_mermaid(source);
        let block = laid
            .blocks
            .iter()
            .find(|block| block.visual == BlockVisual::Diagram)
            .expect("diagram block");
        let diagram = block.mermaid.as_ref().expect("diagram attached");
        let mut frame = Frame::new();
        let mut measurer = rr_text::ApproxMeasurer;
        draw_mermaid_diagram(
            &mut frame,
            block.x + DIAGRAM_PADDING,
            block.y + DIAGRAM_PADDING,
            diagram,
            &mut measurer,
        );
        assert!(
            frame
                .commands
                .iter()
                .any(|command| matches!(command, DrawCommand::SmoothLine { .. })),
            "lifelines and messages draw as smooth lines"
        );
        assert!(
            frame
                .commands
                .iter()
                .any(|command| matches!(command, DrawCommand::FillPolygon { .. })),
            "arrow heads draw as filled polygons"
        );
        let _ = RectI::new(0, 0, 1, 1);
    }
}
