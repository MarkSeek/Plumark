//! pl-core — Shared application types: AppState, DocId/BlockId, errors, and event enums
//!
//! See plumark.md for the layering plan and responsibilities.

pub mod calendar;
pub mod chat_history;
pub mod emoji;
pub mod ids;
pub mod journals;
pub mod link;
pub mod mock;
pub mod search;
pub mod settings;
pub mod slash_menu;
pub mod source_lines;
pub mod vault;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use journals::{JournalDate, JournalState};
use ropey::Rope;
use rr_core::scrollbar_drag_scroll_y;
use vault::{FileNode, TreeRow};

pub(crate) use rr_core::text::{
    clamp_char_boundary, next_word_offset, prev_word_offset, word_range_in,
};
pub use rr_core::text::{
    TextBuffer, TextInput, TextInputLayout, TextInputLayoutCache, TextPointerState, TextSelection,
};

/// Byte budget for undo/redo snapshots; the oldest records are dropped once exceeded so long documents do not use too much memory.
const UNDO_MEMORY_BUDGET: usize = 16 * 1024 * 1024;

// Monotonic source revision allocator shared by every `Editor` on a thread so layout cache keys never collide.
thread_local! {
    static THREAD_REVISION: Cell<u64> = Cell::new(1);
}

fn next_revision_after(min: u64) -> u64 {
    THREAD_REVISION.with(|revision| {
        let next = revision.get().max(min).wrapping_add(1);
        revision.set(next);
        next
    })
}

fn next_global_revision() -> u64 {
    next_revision_after(0)
}

/// Stable identity of a document, independent of its position in `AppState::docs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocId(pub u64);

impl DocId {
    /// Allocate a fresh document ID that cannot collide with mock documents or virtual cache keys.
    pub fn next() -> Self {
        static NEXT_DOC_ID: AtomicU64 = AtomicU64::new(DOC_ID_ALLOC_BASE);
        Self(NEXT_DOC_ID.fetch_add(1, Ordering::Relaxed))
    }
}

/// First ID allocated for runtime documents; lower IDs are reserved for mock documents.
pub const DOC_ID_ALLOC_BASE: u64 = 1_000;
/// Cache namespace base for Journals virtual pages, independent of `docs.len()`.
pub const JOURNAL_DOC_KEY_BASE: usize = 100_000_000;
/// Cache namespace base for chat message Markdown, independent of `docs.len()`.
pub const CHAT_DOC_KEY_BASE: usize = 200_000_000;
/// Cache namespace base for virtual tabs that have no underlying document.
pub const VIRTUAL_DOC_KEY_BASE: usize = 300_000_000;

/// Default maximum number of real files shown and saved in the RECENT list.
pub const MAX_RECENT_FILES: usize = 7;
/// Maximum number of notes shown in the Related list.
pub const MAX_RELATED_ITEMS: usize = 6;
/// Maximum number of entry rows shown in the Related links and outline groups; the TASKS group is not truncated.
pub const MAX_RELATED_DETAIL_ROWS: usize = 4;
/// Number of days before today covered by Related TASKS on the Journals page.
pub const JOURNAL_RELATED_PAST_DAYS: i32 = 7;
/// Number of days after today covered by Related TASKS on the Journals page, i.e. two weeks.
pub const JOURNAL_RELATED_FUTURE_DAYS: i32 = 14;
/// Height of a Related card group heading, shared by drawing and scroll estimation.
pub const RELATED_SECTION_HEADER_HEIGHT: i32 = 24;
/// Link row height in a Related card, shared by drawing and scroll estimation.
pub const RELATED_DETAIL_ROW_HEIGHT: i32 = 20;
/// Outline/task row height in a Related card, slightly taller than a link row to add vertical padding around content.
pub const RELATED_OUTLINE_ROW_HEIGHT: i32 = 24;
/// Height of the Canvas properties card shown at the top of the Related page in Canvas mode.
pub const CANVAS_PROPERTIES_CARD_HEIGHT: i32 = 468;

/// Available chat body width = panel width - this value; shared by drawing and scroll estimation.
pub const CHAT_TEXT_WIDTH_INSET: i32 = 76;
/// Chat body font size, kept in sync with `pl_theme::FONT_HINT`.
pub const CHAT_TEXT_FONT_SIZE: f32 = 14.0;
/// Chat body line height.
pub const CHAT_MESSAGE_LINE_HEIGHT: i32 = 20;
/// Wrapped line height of the chat input box, shared by drawing and caret positioning.
pub const CHAT_INPUT_LINE_HEIGHT: i32 = 20;
/// Padding reserved at the top of the rectangle by WYSIWYG layout; chat replies cancel it by shifting the layout rectangle up.
pub const WYSIWYG_TOP_PADDING: i32 = 28;
/// Tool-log line height.
pub const CHAT_TOOL_LINE_HEIGHT: i32 = 16;
/// Tool-log font size, kept in sync with `pl_theme::FONT_META`.
pub const CHAT_TOOL_FONT_SIZE: f32 = 13.0;
/// Line height of the request-failure notice.
pub const CHAT_STATUS_LINE_HEIGHT: i32 = 18;
/// Combined vertical padding of a bubble.
pub const CHAT_BUBBLE_PADDING: i32 = 14;
/// Gap between adjacent bubbles.
pub const CHAT_MESSAGE_GAP: i32 = 8;
/// Extra height occupied at the bottom of the message list by the handle on the input box's top edge.
pub const CHAT_INPUT_RESIZE_MARGIN: i32 = 12;

/// Shared text width estimation and wrapping, re-exported from `rr_core` for app-layer callers.
pub mod text_layout {
    pub use rr_core::text::text_layout::{
        approx_text_width, wrap_ranges, wrap_ranges_with, wrap_text,
    };

    /// Wrap tool summaries to the available width; drawing and scroll estimation use the same result.
    pub fn chat_tool_lines(entries: &[String], max_width: f32) -> Vec<String> {
        entries
            .iter()
            .flat_map(|entry| {
                let text = format!("› {}", entry.chars().take(60).collect::<String>());
                wrap_text(&text, max_width, super::CHAT_TOOL_FONT_SIZE)
            })
            .collect()
    }
}

/// Page currently shown in the right column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidePanelPage {
    Chat,
    Related,
}

/// Chat working mode: Q&A is read-only, while Agent can modify files through tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatMode {
    Qa,
    Agent,
}

impl ChatMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Qa => "Q&A",
            Self::Agent => "Agent",
        }
    }
}

/// A heading outline entry shown in a Related card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedOutlineItem {
    pub title: String,
    pub level: u8,
    /// Byte offset of the corresponding heading line in the current document's source.
    pub source: usize,
    /// Journal date corresponding to a date outline entry on the Journals page; headings in ordinary notes have `None`.
    pub date: Option<JournalDate>,
}

/// A task shown in a Related card, with its checked state taken from the source document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedTaskItem {
    pub text: String,
    pub checked: bool,
    /// Byte offset of the corresponding task line in the current document's source.
    pub source: usize,
    /// Date from which an aggregated task on the Journals page came; tasks in ordinary notes have `None`.
    pub date: Option<JournalDate>,
}

/// A piece of content related to the current document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedItem {
    pub doc_id: DocId,
    pub title: String,
    pub excerpt: String,
    pub reason: String,
    pub score: usize,
}

/// Information about the current document shown on the Related page: backlinks, outlinks, heading outline, and tasks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CurrentDocInfo {
    pub backlinks: Vec<String>,
    pub outlinks: Vec<String>,
    pub outline: Vec<RelatedOutlineItem>,
    pub tasks: Vec<RelatedTaskItem>,
}

/// Inputs that affect the Related page's derived backlinks, outline, tasks, and recommendations.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DerivedKey {
    docs_revision: u64,
    content_revision: u64,
    details_revision: u64,
    active_tab: Option<TabTarget>,
    active_doc_key: usize,
    journals_revision: u64,
    calendar_selected: CalendarDate,
    day: i64,
}

#[derive(Debug, Clone)]
struct DerivedCacheEntry {
    key: DerivedKey,
    info: CurrentDocInfo,
    related: Vec<RelatedItem>,
}

/// Height of a Related group card: equal padding above and below the group heading plus the expanded entry rows; shared by drawing and scroll estimation.
pub fn related_group_card_height(count: usize, expanded: bool) -> i32 {
    related_group_card_height_with_row(count, expanded, RELATED_DETAIL_ROW_HEIGHT)
}

/// Compute a Related group card height using the given row height, for looser rows such as outline/task entries.
pub fn related_group_card_height_with_row(count: usize, expanded: bool, row_height: i32) -> i32 {
    let header = RELATED_SECTION_HEADER_HEIGHT + 8;
    if expanded {
        header + count as i32 * row_height + 4
    } else {
        header
    }
}

/// Recent-file record: path relative to the vault root, with the time it was last opened in Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentEntry {
    pub path: PathBuf,
    pub opened_at: u64,
}

/// A row in the RECENT list, with a path relative to the vault root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentRow {
    pub name: String,
    pub path: PathBuf,
    pub opened_at: u64,
}

/// Current Unix seconds, shared by recent-file and relative-time display.
pub fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Unix seconds of the file's last modification time; used for display when old configs lack an open time.
fn modified_unix_seconds(path: &Path) -> u64 {
    std::fs::metadata(path)
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Input box to which an edit belongs, used to group undo records.
/// Edit kind; only operations of the same kind and contiguous are merged into one undo step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UndoKind {
    Insert,
    Delete,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UndoMarker {
    kind: UndoKind,
    end: usize,
}

/// Caret and selection state attached to one side of an undo/redo step.
#[derive(Debug, Clone, Copy)]
struct CursorState {
    cursor_line: usize,
    cursor_col: usize,
    wysiwyg_cursor: usize,
    selection: Option<TextSelection>,
}

/// Minimal line-range replacement that transforms one document state into another.
///
/// Applying a patch replaces `lines[start .. start + from.len()]` with `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LinePatch {
    start: usize,
    from: Vec<String>,
    to: Vec<String>,
}

impl LinePatch {
    /// Compute the smallest contiguous line-range patch between two source strings.
    #[cfg(test)]
    fn between(before: &str, after: &str) -> Self {
        let before_lines: Vec<&str> = before.split('\n').collect();
        let after_lines: Vec<&str> = after.split('\n').collect();
        let mut prefix = 0usize;
        while prefix < before_lines.len()
            && prefix < after_lines.len()
            && before_lines[prefix] == after_lines[prefix]
        {
            prefix += 1;
        }
        let mut suffix = 0usize;
        while suffix < before_lines.len() - prefix
            && suffix < after_lines.len() - prefix
            && before_lines[before_lines.len() - 1 - suffix]
                == after_lines[after_lines.len() - 1 - suffix]
        {
            suffix += 1;
        }
        let before_end = before_lines.len() - suffix;
        let after_end = after_lines.len() - suffix;
        Self {
            start: prefix,
            from: before_lines[prefix..before_end]
                .iter()
                .map(|line| (*line).to_owned())
                .collect(),
            to: after_lines[prefix..after_end]
                .iter()
                .map(|line| (*line).to_owned())
                .collect(),
        }
    }

    /// Compute the smallest line-range patch for a byte-range edit without scanning unrelated lines.
    fn for_rope_edit(rope: &Rope, start: usize, end: usize, replacement: &str) -> Self {
        if start == end && replacement.is_empty() {
            return Self {
                start: rope.len_lines(),
                from: Vec::new(),
                to: Vec::new(),
            };
        }
        let start_line = rope.byte_to_line(start);
        let end_line = rope.byte_to_line(end);
        let from: Vec<String> = (start_line..=end_line)
            .map(|line| {
                let text = rope.line(line).to_string();
                text.strip_suffix('\n').unwrap_or(&text).to_owned()
            })
            .collect();
        let line_start = rope.line_to_byte(start_line);
        let next_line = rope.line_to_byte(end_line + 1);
        let mut combined = String::new();
        combined.push_str(&rope.byte_slice(line_start..start).to_string());
        combined.push_str(replacement);
        combined.push_str(&rope.byte_slice(end..next_line).to_string());
        if end_line + 1 < rope.len_lines() {
            if let Some(stripped) = combined.strip_suffix('\n') {
                combined.truncate(stripped.len());
            }
        }
        let mut to = split_lines(&combined);
        let mut prefix = 0usize;
        while prefix < from.len() && prefix < to.len() && from[prefix] == to[prefix] {
            prefix += 1;
        }
        let mut suffix = 0usize;
        while suffix < from.len() - prefix
            && suffix < to.len() - prefix
            && from[from.len() - 1 - suffix] == to[to.len() - 1 - suffix]
        {
            suffix += 1;
        }
        let from = from[prefix..from.len() - suffix].to_vec();
        to.drain(..prefix);
        to.truncate(to.len() - suffix);
        Self {
            start: start_line + prefix,
            from,
            to,
        }
    }

    fn invert(&self) -> Self {
        Self {
            start: self.start,
            from: self.to.clone(),
            to: self.from.clone(),
        }
    }

    fn bytes(&self) -> usize {
        self.from
            .iter()
            .chain(self.to.iter())
            .map(|line| line.len() + 1)
            .sum()
    }

    #[cfg(test)]
    fn apply(&self, lines: &mut Vec<String>) {
        lines.splice(
            self.start..self.start + self.from.len(),
            self.to.iter().cloned(),
        );
    }

    /// Absorb a forward patch `next` that changes this reverse patch's `from` range,
    /// keeping the restored `to` range intact. Returns false when ranges do not nest.
    fn absorb_forward(&mut self, next: &LinePatch) -> bool {
        let source_end = self.start + self.from.len();
        if next.start < self.start || next.start + next.from.len() > source_end {
            return false;
        }
        let prefix = next.start - self.start;
        let suffix = source_end - (next.start + next.from.len());
        let mut from = Vec::with_capacity(self.from.len() - next.from.len() + next.to.len());
        from.extend_from_slice(&self.from[..prefix]);
        from.extend_from_slice(&next.to);
        from.extend_from_slice(&self.from[self.from.len() - suffix..]);
        self.from = from;
        true
    }
}

/// One undo/redo step: the patch to apply and the caret state of the resulting document.
#[derive(Debug, Clone)]
struct EditRecord {
    patch: LinePatch,
    state: CursorState,
    bytes: usize,
}

impl EditRecord {
    fn inverted(&self, state: CursorState) -> Self {
        Self {
            patch: self.patch.invert(),
            state,
            bytes: self.bytes,
        }
    }
}

/// Which editing surface produced the most recent undoable change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UndoTarget {
    Document,
    Chat,
}

use mock::{ChatMessage, ChatMessageState, ChatRole};
use rr_core::{RectI, WidgetId};
use rr_input::KeyModifiers;

pub use calendar::{CalendarDate, CalendarState};
pub use chat_history::{chat_unix_seconds, ChatHistoryEntry, ChatHistoryState, MAX_CHAT_HISTORY};
pub use emoji::{EmojiPickerState, EmojiTarget};
pub use link::{LinkEditField, LinkEditState, LinkInfo, LinkTextField, LinkToolbarState};
pub use search::{SearchHit, SearchHitKind, SearchResult, SearchSnippet, SearchState};
pub use settings::{SettingId, SettingValue, SettingsCategory, SettingsState, SettingsValues};
pub use slash_menu::{
    block_marker_len, filter_slash_items, is_slash_trigger_prefix, slash_badge, slash_insert,
    SlashBadge, SlashBlockKind, SlashItem, SlashMenuState, SlashSection, SLASH_ITEMS,
};

/// The layout canvas uses viewport logical pixels directly; 1112x647 is only the initial window size and is no longer a scaling baseline.
/// Inset of the center and right panels from the window edges, also used as the gap between panels.
pub const PANEL_INSET: i32 = 4;
/// Offset of the left panel from the window's left edge; icons and the collapse button inside the left column share this baseline for alignment.
pub const SIDEBAR_X: i32 = 1;
/// Initial and minimum readable widths of the three columns.
pub const DEFAULT_SIDEBAR_WIDTH: i32 = 220;
pub const DEFAULT_CHAT_WIDTH: i32 = 270;
pub const MIN_SIDEBAR_WIDTH: i32 = 160;
pub const MIN_EDITOR_WIDTH: i32 = 320;
pub const MIN_CHAT_WIDTH: i32 = 220;
/// Default height of the chat input box and its minimum height when resized by dragging (logical pixels).
pub const DEFAULT_CHAT_INPUT_HEIGHT: i32 = 88;
pub const MIN_CHAT_INPUT_HEIGHT: i32 = 56;
/// Offset of the message list's top from the panel top: tab bar + "New Chat" heading row.
pub const CHAT_LIST_HEADER_HEIGHT: i32 = 46 + 38;
/// Padding between the message list and the input-box area.
pub const CHAT_LIST_BOTTOM_GAP: i32 = 10;
/// Padding at the bottom of the input-box area, keeping the dialog from touching the right column's lower edge.
pub const CHAT_INPUT_BOTTOM_GAP: i32 = 12;
/// Minimum visible height kept for the message list when the input box is enlarged.
const MIN_CHAT_LIST_HEIGHT: i32 = 40;
/// Minimum width kept for each pane in Split mode.
pub const MIN_SPLIT_PANE_WIDTH: i32 = 160;
/// Lower and upper bounds of the source-pane ratio, preventing either side from being squeezed to unusability when dragging the splitter.
pub const MIN_SPLIT_RATIO: f32 = 0.2;
pub const MAX_SPLIT_RATIO: f32 = 0.8;
/// Scrollbar geometry and constants are shared with the RustRaster engine.
pub use rr_core::scroll::{
    scrollbar_geometry, ScrollbarGeometry, SCROLL_MIN_THUMB, SCROLL_TRACK_MARGIN,
};
/// Single-row height of the sidebar file tree, shared by drawing and scrolling.
pub const TREE_ROW_HEIGHT: i32 = 28;

/// Target of a tab: an ordinary document, or the Journals or Calendar virtual page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TabTarget {
    Doc(DocId),
    Journals,
    Calendar,
}

/// Display mode of the document area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Source,
    Split,
    Wysiwyg,
    Canvas,
}

impl ViewMode {
    /// Default editing pane for the current mode.
    pub fn default_pane(self) -> EditorPane {
        match self {
            ViewMode::Source | ViewMode::Split => EditorPane::Source,
            ViewMode::Wysiwyg | ViewMode::Canvas => EditorPane::Wysiwyg,
        }
    }

    /// Display text of the mode selector.
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Source => "Source",
            ViewMode::Split => "Split",
            ViewMode::Wysiwyg => "Visual",
            ViewMode::Canvas => "Canvas",
        }
    }
}

/// Editing pane currently receiving keyboard and IME input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorPane {
    Source,
    Wysiwyg,
}

/// Splitter currently being dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Splitter {
    Sidebar,
    Chat,
    /// Splitter between source and preview in Split mode.
    Middle,
}

#[derive(Debug, Clone, Copy)]
struct SplitterDrag {
    splitter: Splitter,
    start_x: i32,
    sidebar_width: i32,
    chat_width: i32,
    /// Ratio and allocatable width at the start of a center-splitter drag.
    start_ratio: f32,
    track_width: i32,
}

/// Vertical drag state of the chat input box's top edge.
#[derive(Debug, Clone, Copy)]
struct ChatInputDrag {
    start_y: i32,
    start_height: i32,
}

/// Region that accepts mouse text selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTarget {
    Source,
    Wysiwyg,
    Chat,
    /// Body of a chat reply; the offset is an index into `chat_messages`.
    ChatMessage(usize),
    /// Any shared `TextInput` widget registered under a `WidgetId` (dialogs, settings, tree rename).
    Input(WidgetId),
}

/// Geometry registered for a chat message body during drawing, reused for hit testing and copying.
#[derive(Debug, Clone)]
pub struct ChatMessageBody {
    /// Hit rectangle of the body, in design coordinates and already including the current scroll offset; intersected with the list's clipped visible area.
    pub rect: RectI,
    /// Full body rectangle used when drawing, reused for Markdown layout caching and coordinate conversion.
    pub layout_rect: RectI,
    /// Markdown replies are laid out by the WYSIWYG pipeline; plain-text replies are drawn line by line.
    pub markdown: bool,
    /// Text used for selection and copying: source for Markdown, and wrapped lines joined with newlines for plain text.
    pub text: String,
    /// Wrapping result of a plain-text reply; empty for Markdown replies.
    pub lines: Vec<String>,
}

/// Selection within a chat message body; anchor and active end are byte offsets into `ChatMessageBody::text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatMessageSelection {
    pub message: usize,
    pub anchor: usize,
    pub head: usize,
}

impl ChatMessageSelection {
    /// Ordered byte range.
    pub fn range(&self) -> (usize, usize) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }
}

/// Table the context menu was opened over, capturing the clicked cell for row/column operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableMenuContext {
    /// Source byte range of the table block.
    pub block_start: usize,
    pub block_end: usize,
    /// Source byte offset the menu was opened at, used to keep the caret inside its cell.
    pub caret: usize,
    /// Clicked row index including the header row (0 = header).
    pub row: usize,
    /// Clicked column index.
    pub col: usize,
}

/// Currently open context menu, recording its target and popup anchor (logical-pixel coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextMenuState {
    pub target: TextTarget,
    pub anchor: (i32, i32),
    /// Set when the menu was opened over a table; the list items are replaced by table operations.
    pub table: Option<TableMenuContext>,
}

/// Floating selection toolbar, recording its target input box and mouse anchor (logical-pixel coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionToolbarState {
    pub target: TextTarget,
    pub anchor: (i32, i32),
}

/// Menu popped up by a block drag handle: anchor, source range of the target block, and whether the "Convert to" submenu is expanded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockMenuState {
    pub anchor: (i32, i32),
    pub block_start: usize,
    pub block_end: usize,
    pub convert_open: bool,
}

/// Tab-bar "more" menu, recording its popup anchor (logical-pixel coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabMenuState {
    pub anchor: (i32, i32),
}

/// Chat mode selection menu, recording its popup anchor (logical-pixel coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatModeMenuState {
    pub anchor: (i32, i32),
}

/// Code-block language menu, recording its popup anchor and the source offset of the target block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeLanguageMenuState {
    pub anchor: (i32, i32),
    pub block_start: usize,
}

/// Tab context menu, recording its popup anchor and the tab it applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabContextMenuState {
    pub anchor: (i32, i32),
    pub tab_index: usize,
}

/// Canvas blank-area context menu, recording its popup anchor (logical-pixel coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanvasContextMenuState {
    pub anchor: (i32, i32),
}

/// Tab drag: recorded as a candidate on press, reordered by drop position once the threshold is crossed, otherwise treated as a click.
#[derive(Debug, Clone, Copy)]
struct TabDrag {
    from: usize,
    origin: (i32, i32),
    current: (i32, i32),
    insert_at: usize,
    moved: bool,
}

/// File-tree context menu, recording its anchor and the row it applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeMenuState {
    pub anchor: (i32, i32),
    pub row_index: usize,
    pub path: PathBuf,
    pub is_dir: bool,
}

/// In-place rename state for the file tree; the entry is already on disk and `target` is its relative path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEdit {
    pub target: PathBuf,
    /// Shared text-input state; all text is selected on entry so typing replaces the default name.
    pub input: TextInput,
}

/// Action after a file-tree drag ends: click in place or move the entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeDragOutcome {
    Click(usize),
    Move { from: PathBuf, to: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TreeDrag {
    index: usize,
    path: PathBuf,
    start: (i32, i32),
    moved: bool,
    draggable: bool,
    drop_target: Option<PathBuf>,
}

/// Region that accepts mouse-drag scrolling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollTarget {
    Doc,
    Wysiwyg,
    Chat,
    Tree,
    Journals,
    Search,
    /// Scrollable item list of the slash-command menu.
    SlashMenu,
}

/// Block-handle drag: records the source range of the dragged block and current pointer position, reordering by drop position on release.
#[derive(Debug, Clone, Copy)]
struct BlockDrag {
    start: usize,
    end: usize,
    origin: (i32, i32),
    current: (i32, i32),
    moved: bool,
}

#[derive(Debug, Clone, Copy)]
struct ScrollDrag {
    target: ScrollTarget,
    start_y: i32,
    start_scroll: i32,
    /// Thumb travel at press time, ensuring the thumb follows the pointer while dragging.
    travel: i32,
}

/// Line storage backed by a `Rope`, with derived contiguous source and line-vector views.
///
/// `rope` is authoritative for byte/line/char conversions and incremental edits;
/// assigning a `Vec<String>` rebuilds the derived views so line-oriented callers stay consistent.
#[derive(Debug, Clone)]
pub struct EditorLines {
    rope: Rope,
    lines: Vec<String>,
    source: String,
}

impl EditorLines {
    fn new(lines: Vec<String>) -> Self {
        let mut value = Self {
            rope: Rope::new(),
            lines,
            source: String::new(),
        };
        value.refresh();
        value
    }

    /// Rebuild the rope and joined source after `lines` changed in place.
    fn refresh(&mut self) {
        self.source = self.lines.join("\n");
        self.rope = Rope::from_str(&self.source);
    }

    fn source(&self) -> &str {
        &self.source
    }

    fn rope(&self) -> &Rope {
        &self.rope
    }

    /// Byte offset of the end of a line's content, excluding its trailing newline.
    fn line_content_end(&self, line: usize) -> usize {
        let start = self.rope.line_to_byte(line);
        let end = self.rope.line_to_byte(line + 1);
        if end > start && self.rope.byte(end - 1) == b'\n' {
            end - 1
        } else {
            end
        }
    }

    /// Replace a byte range in the rope and refresh the derived contiguous views.
    ///
    /// Only the lines overlapping the edited byte range are rebuilt; re-splitting the
    /// whole document on every keystroke made long notes visibly laggy. The line
    /// containing the region's end keeps the unchanged trailing content, so it is
    /// included identically in both the removed and rebuilt ranges.
    fn replace_range(&mut self, start: usize, end: usize, replacement: &str) {
        if start == end && replacement.is_empty() {
            return;
        }
        let first_line = self.rope.byte_to_line(start);
        let old_last_line = self
            .rope
            .byte_to_line(if end > start { end } else { start });
        let start_char = self.rope.byte_to_char(start);
        let end_char = self.rope.byte_to_char(end);
        self.rope.remove(start_char..end_char);
        self.rope.insert(start_char, replacement);
        self.source.replace_range(start..end, replacement);
        let region_end = start + replacement.len();
        let new_last_line = self.rope.byte_to_line(region_end);
        let mut rebuilt = Vec::with_capacity(new_last_line - first_line + 1);
        for line in first_line..=new_last_line {
            let line_start = self.rope.line_to_byte(line);
            let line_end = self.line_content_end(line);
            rebuilt.push(self.rope.byte_slice(line_start..line_end).to_string());
        }
        self.lines.splice(first_line..=old_last_line, rebuilt);
    }
}

impl From<Vec<String>> for EditorLines {
    fn from(lines: Vec<String>) -> Self {
        Self::new(lines)
    }
}

impl From<EditorLines> for Vec<String> {
    fn from(value: EditorLines) -> Self {
        value.lines
    }
}

impl<T: AsRef<str>> PartialEq<Vec<T>> for EditorLines {
    fn eq(&self, other: &Vec<T>) -> bool {
        self.lines.len() == other.len()
            && self
                .lines
                .iter()
                .zip(other.iter())
                .all(|(line, expected)| line == expected.as_ref())
    }
}

impl std::ops::Deref for EditorLines {
    type Target = Vec<String>;

    fn deref(&self) -> &Self::Target {
        &self.lines
    }
}

impl std::ops::DerefMut for EditorLines {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.lines
    }
}

/// Per-open-file editor state: source lines, caret, selection, scroll, IME preedit, folds, and undo history.
///
/// Every tab owns one `Editor`; switching tabs swaps the active editor rather than resetting state.
#[derive(Debug, Clone)]
pub struct Editor {
    /// Document source stored as lines, the single source of truth shared by all three modes.
    pub lines: EditorLines,
    /// Version incremented when source content changes, used to invalidate the Markdown parse cache.
    pub doc_revision: u64,
    /// Count of actual source content changes, incremented only on edits and undo/redo; debounced autosave restarts its timer from this.
    pub content_revision: u64,
    /// Editing pane currently accepting input.
    pub active_pane: EditorPane,
    pub cursor_line: usize,
    pub cursor_col: usize,
    /// Document selection; source and WYSIWYG panes share the same byte offsets.
    pub selection: Option<TextSelection>,
    /// Shared multi-click and drag state for all text selection regions.
    text_pointer: TextPointerState<TextTarget>,
    pub editor_preedit: String,
    pub doc_scroll_y: i32,
    /// Byte offset in the source of the WYSIWYG caret.
    pub wysiwyg_cursor: usize,
    /// Source offset of a visual-only Shift+Enter line that has not been written to the source yet.
    pub pending_hard_break: Option<usize>,
    pub wysiwyg_preedit: String,
    pub wysiwyg_scroll_y: i32,
    /// Collapsed HTML `<details>` elements, keyed by the tag's byte offset in the source.
    pub collapsed_details: HashSet<usize>,
    /// Version incremented when fold state changes, used to invalidate the WYSIWYG layout cache.
    pub details_revision: u64,
    undo_stack: VecDeque<EditRecord>,
    redo_stack: VecDeque<EditRecord>,
    undo_bytes: usize,
    redo_bytes: usize,
    last_edit: Option<UndoMarker>,
}

impl Editor {
    const SOURCE_LINE_HEIGHT: i32 = 21;
    const WYSIWYG_LINE_HEIGHT: i32 = 21;

    fn bump_revision(&mut self) {
        self.doc_revision = next_revision_after(self.doc_revision);
    }

    /// Create an editor initialized at the start of `source`; `revision` must be globally unique.
    pub fn from_source(source: &str, revision: u64) -> Self {
        let lines = EditorLines::from(split_lines(source));
        Self {
            lines,
            doc_revision: revision,
            content_revision: 0,
            active_pane: EditorPane::Wysiwyg,
            cursor_line: 0,
            cursor_col: 0,
            selection: None,
            text_pointer: TextPointerState::new(),
            editor_preedit: String::new(),
            doc_scroll_y: 0,
            wysiwyg_cursor: 0,
            pending_hard_break: None,
            wysiwyg_preedit: String::new(),
            wysiwyg_scroll_y: 0,
            collapsed_details: HashSet::new(),
            details_revision: 0,
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
            undo_bytes: 0,
            redo_bytes: 0,
            last_edit: None,
        }
    }

    /// Create an empty editor for a virtual tab with no document.
    pub fn empty(revision: u64) -> Self {
        Self::from_source("", revision)
    }

    /// Switch which pane receives input, keeping the two caret representations synchronized.
    pub fn set_active_pane(&mut self, pane: EditorPane) {
        self.pending_hard_break = None;
        if self.active_pane == pane {
            return;
        }
        self.sync_cursors(self.active_pane, pane);
        self.active_pane = pane;
    }

    /// Clear transient pointer/IME interaction state that must not survive a tab switch.
    pub fn clear_transient(&mut self) {
        self.text_pointer.clear();
        self.text_pointer.end_drag();
        self.editor_preedit.clear();
        self.wysiwyg_preedit.clear();
        self.pending_hard_break = None;
    }
    /// Whether undoable/redoable operations exist, used to gray out context-menu entries.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Query whether the given `<details>` is collapsed.
    pub fn is_details_collapsed(&self, offset: usize) -> bool {
        self.collapsed_details.contains(&offset)
    }

    /// Toggle the expanded state of a `<details>` and invalidate the layout cache.
    pub fn toggle_details(&mut self, offset: usize) {
        if !self.collapsed_details.remove(&offset) {
            self.collapsed_details.insert(offset);
        }
        self.details_revision = self.details_revision.wrapping_add(1);
    }

    fn sync_cursors(&mut self, from: EditorPane, to: EditorPane) {
        match (from, to) {
            (EditorPane::Wysiwyg, EditorPane::Source) => {
                let (line, col) = self.line_col_from_byte(self.wysiwyg_cursor);
                self.cursor_line = line;
                self.cursor_col = col;
            }
            (EditorPane::Source, EditorPane::Wysiwyg) => {
                self.wysiwyg_cursor = self.byte_from_line_col(self.cursor_line, self.cursor_col);
            }
            _ => {}
        }
    }

    /// Full Markdown source of the current document.
    pub fn source_text(&self) -> String {
        self.lines.source().to_owned()
    }

    /// Borrowed view of the cached Markdown source.
    pub fn source_str(&self) -> &str {
        self.lines.source()
    }

    /// Line and character column corresponding to a source byte offset.
    pub fn line_col_from_byte(&self, offset: usize) -> (usize, usize) {
        let offset = clamp_char_boundary(self.source_str(), offset);
        let rope = self.lines.rope();
        let line = rope.byte_to_line(offset);
        let line_start = rope.line_to_byte(line);
        let col = rope
            .byte_to_char(offset)
            .saturating_sub(rope.byte_to_char(line_start));
        (line, col)
    }

    /// Source byte offset corresponding to a line and character column.
    pub fn byte_from_line_col(&self, line: usize, col: usize) -> usize {
        let rope = self.lines.rope();
        let line = line.min(rope.len_lines().saturating_sub(1));
        let line_start = rope.line_to_byte(line);
        let line_end = self.lines.line_content_end(line);
        let line_start_char = rope.byte_to_char(line_start);
        let line_chars = rope.byte_to_char(line_end).saturating_sub(line_start_char);
        rope.char_to_byte(line_start_char.saturating_add(col.min(line_chars)))
    }

    /// Starting byte offset of the given source line in the cached source.
    pub fn line_start_byte(&self, line: usize) -> usize {
        let rope = self.lines.rope();
        rope.line_to_byte(line.min(rope.len_lines().saturating_sub(1)))
    }

    pub fn line_char_len(&self, line: usize) -> usize {
        let rope = self.lines.rope();
        if line >= rope.len_lines() {
            return 0;
        }
        let start = rope.line_to_byte(line);
        let end = self.lines.line_content_end(line);
        rope.byte_to_char(end)
            .saturating_sub(rope.byte_to_char(start))
    }

    /// Document-wide byte offset corresponding to the current source caret.
    pub fn document_offset(&self) -> usize {
        self.byte_from_line_col(self.cursor_line, self.cursor_col)
    }

    /// Ordered byte range of the document selection.
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        self.selection
            .map(|selection| (selection.start(), selection.end()))
    }

    /// Target of the currently in-progress text drag.
    pub fn dragging_text(&self) -> Option<TextTarget> {
        self.text_pointer.dragging()
    }

    /// Start a text drag; the selection's fixed end is maintained from the current selection or caret.
    pub fn begin_text_drag(&mut self, target: TextTarget) {
        self.text_pointer.begin_drag(target);
    }

    /// End the text drag.
    pub fn end_text_drag(&mut self) {
        self.text_pointer.end_drag();
    }

    /// Record the click count; clicks in the same area within 6 pixels and 500 milliseconds count as a sequence.
    pub fn register_text_click(&mut self, target: TextTarget, point: (i32, i32)) -> u8 {
        self.text_pointer.register_click(target, point)
    }

    /// Place the caret by source line and column; when `extend` is true, expand the existing selection.
    pub fn set_cursor_from_click(&mut self, line: usize, col: usize, extend: bool) {
        let line = line.min(self.lines.len().saturating_sub(1));
        let col = col.min(self.line_char_len(line));
        let offset = self.byte_from_line_col(line, col);
        self.set_document_cursor(offset, extend);
    }

    /// Place the document caret at a byte offset, using `extend` to decide whether to keep the selection anchor.
    pub fn set_document_cursor(&mut self, offset: usize, extend: bool) {
        let offset = clamp_char_boundary(self.source_str(), offset);
        if extend {
            let anchor = self
                .selection
                .map(|selection| selection.anchor)
                .unwrap_or(self.wysiwyg_cursor);
            self.pending_hard_break = None;
            self.selection = Some(TextSelection {
                anchor,
                head: offset,
            });
        } else {
            self.selection = None;
        }
        self.sync_cursor_from_offset(offset);
    }

    /// Directly select a byte range in the document.
    pub fn select_document_range(&mut self, start: usize, end: usize) {
        let source = self.source_str();
        let start = clamp_char_boundary(source, start);
        let end = clamp_char_boundary(source, end.max(start));
        self.pending_hard_break = None;
        self.selection = Some(TextSelection {
            anchor: start,
            head: end,
        });
        self.sync_cursor_from_offset(end);
    }

    /// "Word" range containing the click position: alphanumerics, whitespace, and punctuation each form their own group.
    pub fn word_range_at(&self, offset: usize) -> (usize, usize) {
        word_range_in(&self.source_text(), offset)
    }

    /// Range of the source line containing the click; blank lines include adjacent newlines to make whole-line selection and deletion easier.
    pub fn line_range_at(&self, offset: usize) -> (usize, usize) {
        let (line, _) = self.line_col_from_byte(offset);
        let start = self.byte_from_line_col(line, 0);
        let end = self.byte_from_line_col(line, usize::MAX);
        if start == end {
            if line + 1 < self.lines.len() {
                (start, end + 1)
            } else if line > 0 {
                (start - 1, start)
            } else {
                (start, end)
            }
        } else {
            (start, end)
        }
    }

    fn sync_cursor_from_offset(&mut self, offset: usize) {
        let offset = clamp_char_boundary(self.source_str(), offset);
        let (line, col) = self.line_col_from_byte(offset);
        self.wysiwyg_cursor = offset;
        self.cursor_line = line;
        self.cursor_col = col;
        if self.pending_hard_break != Some(offset) {
            self.pending_hard_break = None;
        }
    }

    pub fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let offset = self.document_offset();
        let (start, end) = self.selection_range().unwrap_or((offset, offset));
        self.replace_document_range(start, end, text);
    }

    /// Replace a byte range in the document and place the caret after the inserted text.
    fn replace_document_range(&mut self, start: usize, end: usize, replacement: &str) {
        let start = clamp_char_boundary(self.source_str(), start);
        let end = clamp_char_boundary(self.source_str(), end.max(start));
        let after = start + replacement.len();
        let before = self.document_offset();
        let kind = if replacement.is_empty() {
            UndoKind::Delete
        } else if start == end && replacement.chars().count() == 1 {
            UndoKind::Insert
        } else {
            UndoKind::Other
        };
        let forward = LinePatch::for_rope_edit(self.lines.rope(), start, end, replacement);
        let (coalesce, before_state) = self.begin_edit(kind, before, after);
        self.finish_edit(coalesce, forward, before_state);
        self.lines.replace_range(start, end, replacement);
        self.bump_revision();
        self.content_revision = self.content_revision.wrapping_add(1);
        self.selection = None;
        self.sync_cursor_from_offset(after);
    }

    /// With no modifier key, collapse the caret to one end of the existing selection.
    fn collapse_doc_selection(&mut self, delta: i32) -> Option<usize> {
        let selection = self.selection?;
        self.selection = None;
        let target = if delta < 0 {
            selection.start()
        } else {
            selection.end()
        };
        self.sync_cursor_from_offset(target);
        Some(target)
    }

    pub fn set_editor_preedit(&mut self, text: String) {
        self.editor_preedit = text;
    }

    pub fn commit_editor_preedit(&mut self, text: &str) {
        self.insert_text(text);
        self.editor_preedit.clear();
    }

    pub fn backspace(&mut self) {
        if let Some((start, end)) = self.selection_range() {
            self.replace_document_range(start, end, "");
            return;
        }
        if self.cursor_col > 0 {
            let offset = self.document_offset();
            let previous = self.source_text()[..offset]
                .char_indices()
                .next_back()
                .map(|(index, _)| index)
                .unwrap_or(0);
            self.replace_document_range(previous, offset, "");
        } else if self.cursor_line > 0 {
            let offset = self.document_offset();
            self.replace_document_range(offset.saturating_sub(1), offset, "");
        }
    }

    /// Delete the character after the caret; delete the selection when one exists.
    pub fn delete_forward(&mut self) {
        if let Some((start, end)) = self.selection_range() {
            self.replace_document_range(start, end, "");
            return;
        }
        let source = self.source_text();
        let offset = self.document_offset();
        if let Some((index, character)) = source[offset..].char_indices().next() {
            let end = offset + index + character.len_utf8();
            self.replace_document_range(offset, end, "");
        }
    }

    pub fn newline(&mut self) {
        self.insert_text("\n");
    }

    /// Insert text at a source byte offset and return the new byte offset.
    pub fn insert_text_at_byte(&mut self, offset: usize, text: &str) -> usize {
        if text.is_empty() {
            return self.wysiwyg_cursor;
        }
        if let Some(pending) = self.pending_hard_break.take() {
            if offset == pending
                && self.selection_range().is_none()
                && !text.contains('\n')
                && !text.contains('\r')
            {
                // An empty hard-break continuation before a single paragraph separator needs
                // an extra newline so the inserted text does not consume that separator.
                let separator =
                    source_lines::is_hard_break_continuation_line(self.source_str(), pending);
                let mut replacement = format!("  \n{text}");
                let cursor = pending + replacement.len();
                if separator {
                    replacement.push('\n');
                }
                self.replace_document_range(pending, pending, &replacement);
                self.set_wysiwyg_cursor(cursor);
                return cursor;
            }
        }
        if self.selection_range().is_none()
            && !text.contains('\n')
            && !text.contains('\r')
            && source_lines::is_hard_break_continuation_line(self.source_str(), offset)
        {
            let cursor = offset + text.len();
            self.replace_document_range(offset, offset, &format!("{text}\n"));
            self.set_wysiwyg_cursor(cursor);
            return cursor;
        }
        let (start, end) = self.selection_range().unwrap_or((offset, offset));
        self.replace_document_range(start, end, text);
        self.wysiwyg_cursor
    }

    /// Replace the given source byte range, ignoring the current selection.
    pub fn replace_document_bytes(&mut self, start: usize, end: usize, replacement: &str) {
        self.replace_document_range(start, end, replacement);
    }

    /// Delete a source byte range and return the byte offset after deletion.
    pub fn delete_range(&mut self, start: usize, end: usize) -> usize {
        let start = clamp_char_boundary(self.source_str(), start);
        let end = clamp_char_boundary(self.source_str(), end.max(start));
        if start == end {
            return start;
        }
        let before = self.document_offset();
        let forward = LinePatch::for_rope_edit(self.lines.rope(), start, end, "");
        let (coalesce, before_state) = self.begin_edit(UndoKind::Delete, before, start);
        self.finish_edit(coalesce, forward, before_state);
        self.lines.replace_range(start, end, "");
        self.bump_revision();
        self.content_revision = self.content_revision.wrapping_add(1);
        self.selection = None;
        self.sync_cursor_from_offset(start);
        start
    }

    /// Apply a line patch to the rope-backed line storage without rebuilding the whole document.
    fn apply_patch(&mut self, patch: &LinePatch) {
        let rope = self.lines.rope();
        let start = rope.line_to_byte(patch.start);
        let end = rope.line_to_byte(patch.start + patch.from.len());
        let mut replacement = patch.to.join("\n");
        if patch.start + patch.from.len() < rope.len_lines() {
            replacement.push('\n');
        }
        self.lines.replace_range(start, end, &replacement);
        self.bump_revision();
        self.content_revision = self.content_revision.wrapping_add(1);
    }

    /// Show a visual-only hard line break at the caret without editing the source.
    /// Returns false when a selection is active; the break is materialized when text is typed.
    pub fn start_pending_hard_break(&mut self) -> bool {
        if self.selection_range().is_some() {
            return false;
        }
        let source = self.source_text();
        let offset = clamp_char_boundary(&source, self.wysiwyg_cursor);
        self.pending_hard_break = Some(offset);
        true
    }

    pub fn clear_pending_hard_break(&mut self) {
        self.pending_hard_break = None;
    }

    pub fn set_wysiwyg_cursor(&mut self, offset: usize) {
        self.selection = None;
        self.sync_cursor_from_offset(offset);
    }

    /// Move the WYSIWYG caret by characters.
    pub fn move_wysiwyg_cursor_chars(&mut self, delta: i32, extend: bool) {
        if !extend && self.collapse_doc_selection(delta).is_some() {
            return;
        }
        let source = self.source_text();
        let mut offset = self.wysiwyg_cursor;
        if delta >= 0 {
            for _ in 0..delta {
                match source[offset..].chars().next() {
                    Some(character) => offset += character.len_utf8(),
                    None => break,
                }
            }
        } else {
            for _ in 0..delta.abs() {
                match source[..offset].char_indices().next_back() {
                    Some((index, _)) => offset = index,
                    None => break,
                }
            }
        }
        self.set_document_cursor(offset, extend);
    }

    pub fn set_wysiwyg_preedit(&mut self, text: String) {
        self.wysiwyg_preedit = text;
    }

    pub fn commit_wysiwyg_preedit(&mut self, text: &str) {
        self.insert_text_at_byte(self.wysiwyg_cursor, text);
        self.wysiwyg_preedit.clear();
    }

    pub fn scroll_wysiwyg(&mut self, delta_lines: f32, max_scroll: i32) {
        let pixels = (delta_lines * Self::WYSIWYG_LINE_HEIGHT as f32).round() as i32;
        self.wysiwyg_scroll_y = (self.wysiwyg_scroll_y + pixels).clamp(0, max_scroll);
    }

    pub fn move_cursor_left(&mut self, extend: bool) {
        if !extend && self.collapse_doc_selection(-1).is_some() {
            return;
        }
        let mut line = self.cursor_line;
        let mut col = self.cursor_col;
        if col > 0 {
            col -= 1;
        } else if line > 0 {
            line -= 1;
            col = self.line_char_len(line);
        }
        let offset = self.byte_from_line_col(line, col);
        self.set_document_cursor(offset, extend);
    }

    pub fn move_cursor_right(&mut self, extend: bool) {
        if !extend && self.collapse_doc_selection(1).is_some() {
            return;
        }
        let mut line = self.cursor_line;
        let mut col = self.cursor_col;
        if col < self.line_char_len(line) {
            col += 1;
        } else if line + 1 < self.lines.len() {
            line += 1;
            col = 0;
        }
        let offset = self.byte_from_line_col(line, col);
        self.set_document_cursor(offset, extend);
    }

    pub fn move_cursor_vertical(&mut self, delta: i32, extend: bool) {
        if !extend && self.collapse_doc_selection(delta).is_some() {
            return;
        }
        let target = (self.cursor_line as i32 + delta).max(0) as usize;
        let line = target.min(self.lines.len().saturating_sub(1));
        let col = self.cursor_col.min(self.line_char_len(line));
        let offset = self.byte_from_line_col(line, col);
        self.set_document_cursor(offset, extend);
    }

    pub fn move_cursor_home(&mut self, extend: bool) {
        if !extend && self.collapse_doc_selection(-1).is_some() {
            return;
        }
        let offset = self.byte_from_line_col(self.cursor_line, 0);
        self.set_document_cursor(offset, extend);
    }

    pub fn move_cursor_end(&mut self, extend: bool) {
        if !extend && self.collapse_doc_selection(1).is_some() {
            return;
        }
        let offset = self.byte_from_line_col(self.cursor_line, usize::MAX);
        self.set_document_cursor(offset, extend);
    }

    /// Ctrl+Home / Ctrl+End: jump to the start or end of the whole document.
    pub fn move_cursor_document(&mut self, to_end: bool, extend: bool) {
        let offset = if to_end { self.source_text().len() } else { 0 };
        self.set_document_cursor(offset, extend);
    }

    /// Ctrl+Left/Right: move the caret by word.
    pub fn move_cursor_word(&mut self, delta: i32, extend: bool) {
        if !extend && self.collapse_doc_selection(delta).is_some() {
            return;
        }
        let source = self.source_text();
        let offset = self.document_offset();
        let target = if delta < 0 {
            prev_word_offset(&source, offset)
        } else {
            next_word_offset(&source, offset)
        };
        self.set_document_cursor(target, extend);
    }

    pub fn scroll_doc(&mut self, delta_lines: f32, max_scroll: i32) {
        let pixels = (delta_lines * Self::SOURCE_LINE_HEIGHT as f32).round() as i32;
        self.doc_scroll_y = (self.doc_scroll_y + pixels).clamp(0, max_scroll.max(0));
    }

    /// Undo the most recent document edit; return false when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some(record) = self.undo_stack.pop_back() else {
            return false;
        };
        self.undo_bytes = self.undo_bytes.saturating_sub(record.bytes);
        let current = self.cursor_state();
        self.push_redo(record.inverted(current));
        self.apply_record(record);
        true
    }

    /// Redo the most recent document undo; return false when there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some(record) = self.redo_stack.pop_back() else {
            return false;
        };
        self.redo_bytes = self.redo_bytes.saturating_sub(record.bytes);
        let current = self.cursor_state();
        self.push_undo(record.inverted(current));
        self.apply_record(record);
        true
    }

    fn cursor_state(&self) -> CursorState {
        CursorState {
            cursor_line: self.cursor_line,
            cursor_col: self.cursor_col,
            wysiwyg_cursor: self.wysiwyg_cursor,
            selection: self.selection,
        }
    }

    /// Decide whether the upcoming edit merges into the top undo record and capture the pre-edit caret.
    fn begin_edit(&mut self, kind: UndoKind, before: usize, after: usize) -> (bool, CursorState) {
        let marker = UndoMarker { kind, end: after };
        let coalesce = self
            .last_edit
            .is_some_and(|last| last.kind == kind && last.end == before);
        self.last_edit = Some(marker);
        (coalesce, self.cursor_state())
    }

    /// Record the line-level difference of a completed edit as one undo step.
    fn finish_edit(&mut self, coalesce: bool, forward: LinePatch, before_state: CursorState) {
        if coalesce {
            if let Some(top) = self.undo_stack.back_mut() {
                if top.patch.absorb_forward(&forward) {
                    self.undo_bytes = self.undo_bytes.saturating_sub(top.bytes);
                    top.bytes = top.patch.bytes();
                    self.undo_bytes += top.bytes;
                    self.clear_redo();
                    self.enforce_undo_budget();
                    return;
                }
            }
        }
        let bytes = forward.bytes();
        let record = EditRecord {
            patch: forward.invert(),
            state: before_state,
            bytes,
        };
        self.push_undo(record);
        self.clear_redo();
    }

    fn apply_record(&mut self, record: EditRecord) {
        self.apply_patch(&record.patch);
        self.cursor_line = record.state.cursor_line;
        self.cursor_col = record.state.cursor_col;
        self.wysiwyg_cursor = record.state.wysiwyg_cursor;
        self.selection = record.state.selection;
        self.pending_hard_break = None;
        self.last_edit = None;
    }

    fn enforce_undo_budget(&mut self) {
        while self.undo_bytes > UNDO_MEMORY_BUDGET && self.undo_stack.len() > 1 {
            let dropped = self.undo_stack.pop_front();
            if let Some(dropped) = dropped {
                self.undo_bytes = self.undo_bytes.saturating_sub(dropped.bytes);
            }
        }
        while self.redo_bytes > UNDO_MEMORY_BUDGET && self.redo_stack.len() > 1 {
            let dropped = self.redo_stack.pop_front();
            if let Some(dropped) = dropped {
                self.redo_bytes = self.redo_bytes.saturating_sub(dropped.bytes);
            }
        }
    }

    fn push_undo(&mut self, record: EditRecord) {
        self.undo_bytes += record.bytes;
        self.undo_stack.push_back(record);
        while self.undo_bytes > UNDO_MEMORY_BUDGET && self.undo_stack.len() > 1 {
            let dropped = self.undo_stack.pop_front();
            if let Some(dropped) = dropped {
                self.undo_bytes = self.undo_bytes.saturating_sub(dropped.bytes);
            }
        }
    }

    fn push_redo(&mut self, record: EditRecord) {
        self.redo_bytes += record.bytes;
        self.redo_stack.push_back(record);
        while self.redo_bytes > UNDO_MEMORY_BUDGET && self.redo_stack.len() > 1 {
            let dropped = self.redo_stack.pop_front();
            if let Some(dropped) = dropped {
                self.redo_bytes = self.redo_bytes.saturating_sub(dropped.bytes);
            }
        }
    }

    /// Drop the oldest undo snapshots until this editor's history fits `max_bytes`.
    pub fn trim_undo(&mut self, max_bytes: usize) {
        while self.undo_bytes > max_bytes && self.undo_stack.len() > 1 {
            let dropped = self.undo_stack.pop_front();
            if let Some(dropped) = dropped {
                self.undo_bytes = self.undo_bytes.saturating_sub(dropped.bytes);
            }
        }
    }

    /// Drop the oldest redo snapshots until this editor's history fits `max_bytes`.
    pub fn trim_redo(&mut self, max_bytes: usize) {
        while self.redo_bytes > max_bytes && self.redo_stack.len() > 1 {
            let dropped = self.redo_stack.pop_front();
            if let Some(dropped) = dropped {
                self.redo_bytes = self.redo_bytes.saturating_sub(dropped.bytes);
            }
        }
    }

    /// Accounted bytes of undo (or redo) snapshots owned by this editor.
    pub fn history_bytes(&self, redo: bool) -> usize {
        if redo {
            self.redo_bytes
        } else {
            self.undo_bytes
        }
    }

    /// Number of undo (or redo) snapshots owned by this editor.
    pub fn history_len(&self, redo: bool) -> usize {
        if redo {
            self.redo_stack.len()
        } else {
            self.undo_stack.len()
        }
    }

    /// Remove the oldest undo snapshot, returning its accounted byte size.
    pub fn drop_oldest_undo(&mut self) -> Option<usize> {
        if self.undo_stack.len() <= 1 {
            return None;
        }
        let dropped = self.undo_stack.pop_front()?;
        self.undo_bytes = self.undo_bytes.saturating_sub(dropped.bytes);
        Some(dropped.bytes)
    }

    /// Remove the oldest redo snapshot, returning its accounted byte size.
    pub fn drop_oldest_redo(&mut self) -> Option<usize> {
        if self.redo_stack.len() <= 1 {
            return None;
        }
        let dropped = self.redo_stack.pop_front()?;
        self.redo_bytes = self.redo_bytes.saturating_sub(dropped.bytes);
        Some(dropped.bytes)
    }

    fn clear_undo(&mut self) {
        self.undo_stack.clear();
        self.undo_bytes = 0;
    }

    /// Clear the editor's undo/redo history, preventing edits from the previous day from mixing into the current source when switching journal dates.
    pub fn clear_edit_history(&mut self) {
        self.clear_undo();
        self.clear_redo();
        self.last_edit = None;
    }

    fn clear_redo(&mut self) {
        self.redo_stack.clear();
        self.redo_bytes = 0;
    }
}

/// Application state during the interactive demo phase.
///
/// All data is kept in memory with no persistence; `rr_shell::App::draw` does not receive the window size,
/// so the viewport size is maintained here from `Resized` events.
#[derive(Debug, Clone)]
pub struct AppState {
    pub viewport_width: u32,
    pub viewport_height: u32,
    /// Whether the window is maximized; synced by the shell so the custom title bar can choose the restore icon.
    pub window_maximized: bool,
    pub pointer: (i32, i32),
    hovered: Option<WidgetId>,
    context_menu: Option<ContextMenuState>,
    slash_menu: Option<SlashMenuState>,
    /// Logical-pixel caret anchor of the slash menu, refreshed from the real WYSIWYG layout on each draw.
    pub slash_menu_anchor: Cell<(i32, i32)>,
    selection_toolbar: Option<SelectionToolbarState>,
    block_menu: Option<BlockMenuState>,
    block_drag: Option<BlockDrag>,
    link_toolbar: Option<LinkToolbarState>,
    link_edit: Option<LinkEditState>,
    tree_menu: Option<TreeMenuState>,
    tab_menu: Option<TabMenuState>,
    chat_mode_menu: Option<ChatModeMenuState>,
    code_language_menu: Option<CodeLanguageMenuState>,
    tab_context_menu: Option<TabContextMenuState>,
    canvas_context_menu: Option<CanvasContextMenuState>,
    tab_drag: Option<TabDrag>,
    pub tree_edit: Option<TreeEdit>,
    tree_drag: Option<TreeDrag>,

    pub sidebar_width: i32,
    pub chat_width: i32,
    /// User-configured column widths; when the viewport narrows only `sidebar_width`/`chat_width` are clamped,
    /// so the original values are preserved here and the layout can be restored when the window recovers.
    preferred_sidebar_width: i32,
    preferred_chat_width: i32,
    /// Ratio of the source pane to the available width of the two columns in Split mode.
    pub split_ratio: f32,
    pub sidebar_collapsed: bool,
    pub chat_collapsed: bool,
    /// Absolute path of the notes directory and its scan results; all paths are relative to that root.
    pub vault_root: PathBuf,
    /// Vault files that have actually been opened, ordered by most recent use.
    recent_entries: Vec<RecentEntry>,
    recent_revision: u64,
    pub file_tree: Vec<FileNode>,
    expanded_dirs: HashSet<PathBuf>,
    pub tree_scroll_y: i32,
    splitter_drag: Option<SplitterDrag>,
    chat_input_drag: Option<ChatInputDrag>,
    scroll_drag: Option<ScrollDrag>,
    resize_cursor: bool,
    pub modifiers: KeyModifiers,

    pub mode: ViewMode,
    /// Infinite-canvas workspace shared across documents.
    pub canvas: pl_canvas::CanvasState,
    pub docs: Vec<mock::Doc>,
    /// Revision bumped whenever `docs` content, paths, or titles change.
    pub docs_revision: u64,
    /// Cached Related-panel projections, invalidated by content/docs/view revisions.
    derived_cache: RefCell<Option<DerivedCacheEntry>>,
    pub tabs: Vec<TabTarget>,
    pub active_tab: usize,
    /// Stable cache namespace of the active view: `DocId` for documents, dedicated bases for virtual pages.
    pub active_doc_key: usize,
    /// Data for the Journals virtual page, loaded from disk on demand at first click.
    pub journals: Option<JournalState>,
    /// Date and view state of the Calendar virtual page, which corresponds to no document.
    pub calendar: CalendarState,

    /// Independent editor state of every inactive tab, keyed by its tab target.
    pub editors: HashMap<TabTarget, Editor>,
    /// Editor state of the currently active tab.
    pub active_editor: Editor,
    pub active_editor_target: Option<TabTarget>,

    /// Multi-line chat input box, sharing the common text-input state and layout cache.
    pub chat_input: TextInput,
    /// Chat input-box height, adjustable by dragging its top edge.
    pub chat_input_height: i32,
    pub chat_messages: Vec<ChatMessage>,
    /// Geometry registered for each message body during drawing, reused for click hits and text selection.
    pub chat_message_bodies: RefCell<Vec<Option<ChatMessageBody>>>,
    /// Selection in chat reply bodies, independent of the input-box selection.
    pub chat_message_selection: Option<ChatMessageSelection>,
    /// Most recent caret placement in a reply body, used as the fixed end of a drag selection.
    pub chat_message_cursor: (usize, usize),
    /// Whether the tool-action list is expanded; all replies share one toggle, collapsed by default.
    pub chat_tools_expanded: bool,
    /// Chat working mode; Q&A mode forbids the Agent from modifying files.
    pub chat_mode: ChatMode,
    pub chat_scroll_y: i32,
    /// Actual laid-out height of chat messages, filled in by the rendering stage; 0 means not yet laid out.
    pub chat_content_height: Cell<i32>,
    /// Chat history and history-panel state for the current vault.
    pub chat_history: ChatHistoryState,
    /// Whether the right column currently shows Chat or Related.
    pub side_panel_page: SidePanelPage,
    /// Scroll position of the Related list, in pixels.
    pub related_scroll_y: i32,
    /// Whether the BACKLINKS group is expanded on the Related page.
    pub related_backlinks_expanded: bool,
    /// Whether the OUTLINKS group is expanded on the Related page.
    pub related_outlinks_expanded: bool,
    /// Whether the OUTLINE group is expanded on the Related page.
    pub related_outline_expanded: bool,
    /// Whether the TASKS group is expanded on the Related page.
    pub related_tasks_expanded: bool,
    /// State of the Ctrl+P search dialog; hits are kept after closing so the editor can highlight them.
    pub search: SearchState,
    /// State of the Ctrl+Shift+E emoji picker.
    pub emoji_picker: EmojiPickerState,
    /// State of the Ctrl+, settings panel and all adjustable setting values.
    pub settings: SettingsState,
    /// Undo/redo history for the chat input box, independent of document editors.
    chat_undo_stack: Vec<TextInput>,
    chat_redo_stack: Vec<TextInput>,
    last_undo_target: Option<UndoTarget>,
}

/// Adapter that routes `TextBuffer` operations on the chat box through the app's undo history.
struct ChatInputAdapter<'a>(&'a mut AppState);

impl TextBuffer for ChatInputAdapter<'_> {
    fn text(&self) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(&self.0.chat_input.text)
    }

    fn cursor(&self) -> usize {
        self.0.chat_input.cursor
    }

    fn set_cursor_raw(&mut self, offset: usize) {
        self.0.chat_input.set_cursor_raw(offset);
    }

    fn selection(&self) -> Option<TextSelection> {
        self.0.chat_input.selection
    }

    fn set_selection_raw(&mut self, selection: Option<TextSelection>) {
        self.0.chat_input.selection = selection;
    }

    fn preedit(&self) -> &str {
        &self.0.chat_input.preedit
    }

    fn set_preedit_raw(&mut self, preedit: String) {
        self.0.chat_input.preedit = preedit;
    }

    fn replace_range(&mut self, start: usize, end: usize, replacement: &str) {
        self.0.replace_chat_range(start, end, replacement);
    }
}

impl AppState {
    pub const DEFAULT_WIDTH: u32 = 1112;
    pub const DEFAULT_HEIGHT: u32 = 647;

    pub fn new(viewport_width: u32, viewport_height: u32) -> Self {
        // No sample documents or tabs are injected at startup; the editing area stays blank.
        let docs = Vec::new();
        let tabs = Vec::new();
        let active_doc_key = 0;
        let active_editor = Editor::empty(next_global_revision());
        Self {
            viewport_width: viewport_width.max(1),
            viewport_height: viewport_height.max(1),
            window_maximized: false,
            pointer: (0, 0),
            hovered: None,
            context_menu: None,
            slash_menu: None,
            slash_menu_anchor: Cell::new((0, 0)),
            selection_toolbar: None,
            block_menu: None,
            block_drag: None,
            link_toolbar: None,
            link_edit: None,
            tree_menu: None,
            tab_menu: None,
            chat_mode_menu: None,
            code_language_menu: None,
            tab_context_menu: None,
            canvas_context_menu: None,
            tab_drag: None,
            tree_edit: None,
            tree_drag: None,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            chat_width: DEFAULT_CHAT_WIDTH,
            preferred_sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            preferred_chat_width: DEFAULT_CHAT_WIDTH,
            split_ratio: 0.5,
            sidebar_collapsed: false,
            chat_collapsed: false,
            vault_root: PathBuf::new(),
            recent_entries: Vec::new(),
            recent_revision: 0,
            file_tree: Vec::new(),
            expanded_dirs: HashSet::new(),
            tree_scroll_y: 0,
            splitter_drag: None,
            chat_input_drag: None,
            scroll_drag: None,
            resize_cursor: false,
            modifiers: KeyModifiers::default(),
            mode: ViewMode::Wysiwyg,
            canvas: pl_canvas::CanvasState::new(),
            docs,
            docs_revision: 0,
            derived_cache: RefCell::new(None),
            tabs,
            active_tab: 0,
            active_doc_key,
            journals: None,
            calendar: CalendarState::now(),
            editors: HashMap::new(),
            active_editor,
            active_editor_target: None,
            chat_input: TextInput::default(),
            chat_input_height: DEFAULT_CHAT_INPUT_HEIGHT,
            chat_messages: Vec::new(),
            chat_message_bodies: RefCell::new(Vec::new()),
            chat_message_selection: None,
            chat_message_cursor: (0, 0),
            chat_tools_expanded: false,
            chat_mode: ChatMode::Qa,
            chat_scroll_y: 0,
            chat_content_height: Cell::new(0),
            chat_history: ChatHistoryState::default(),
            side_panel_page: SidePanelPage::Chat,
            related_scroll_y: 0,
            related_backlinks_expanded: false,
            related_outlinks_expanded: false,
            related_outline_expanded: true,
            related_tasks_expanded: true,
            search: SearchState::default(),
            emoji_picker: EmojiPickerState::default(),
            settings: SettingsState::default(),
            chat_undo_stack: Vec::new(),
            chat_redo_stack: Vec::new(),
            last_undo_target: None,
        }
    }

    /// Allocate a globally unique source revision for cache keys.
    fn next_revision(&mut self) -> u64 {
        next_global_revision()
    }

    /// Bump the active editor's source revision using the global counter.
    pub fn bump_doc_revision(&mut self) {
        self.active_editor.bump_revision();
    }

    /// Invalidate derived data that scans `docs` beyond the active editor.
    fn bump_docs_revision(&mut self) {
        self.docs_revision = self.docs_revision.wrapping_add(1);
    }

    /// Invalidate cached source layouts for the active editor and every stashed tab.
    pub fn invalidate_all_editor_revisions(&mut self) {
        self.active_editor.bump_revision();
        for editor in self.editors.values_mut() {
            editor.bump_revision();
        }
    }

    /// Active editor state, independent of the tab currently displayed.
    pub fn active_editor(&self) -> &Editor {
        &self.active_editor
    }

    /// Mutable active editor state for event handling.
    pub fn active_editor_mut(&mut self) -> &mut Editor {
        &mut self.active_editor
    }

    /// Editor state owned by `target`, whether currently active or stashed.
    pub fn editor_for_tab(&self, target: TabTarget) -> Option<&Editor> {
        if self.active_editor_target == Some(target) {
            Some(&self.active_editor)
        } else {
            self.editors.get(&target)
        }
    }

    /// Mutable editor state owned by `target`.
    pub fn editor_for_tab_mut(&mut self, target: TabTarget) -> Option<&mut Editor> {
        if self.active_editor_target == Some(target) {
            Some(&mut self.active_editor)
        } else {
            self.editors.get_mut(&target)
        }
    }

    /// Mutable editor access for editing operations that dismiss the selection toolbar.
    pub fn editor_mut(&mut self) -> &mut Editor {
        self.close_selection_toolbar();
        self.last_undo_target = Some(UndoTarget::Document);
        &mut self.active_editor
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.viewport_width = width.max(1);
        self.viewport_height = height.max(1);
        self.clamp_panel_widths();
        self.close_selection_toolbar();
        self.close_block_menu();
        self.close_link_toolbar();
        self.close_link_edit();
        self.close_chat_mode_menu();
        self.close_slash_menu();
    }

    /// Layout canvas width, equal to the viewport width in logical pixels.
    pub fn canvas_width(&self) -> i32 {
        self.viewport_width as i32
    }

    /// Layout canvas height, equal to the viewport height in logical pixels; the three columns always fill it.
    pub fn canvas_height(&self) -> i32 {
        self.viewport_height as i32
    }

    /// Sum of the available widths of the left and right columns, ensuring the center keeps at least `MIN_EDITOR_WIDTH`.
    fn max_panel_sum(&self) -> i32 {
        max_panel_sum(self.canvas_width())
    }

    /// Re-clamp the left and right columns to their preferred widths after a viewport change, with the center absorbing the remainder.
    ///
    /// Clamping writes only the actual widths, never the preferred ones, so after minimizing or temporarily narrowing the window and restoring it,
    /// the user's chosen column widths still hold.
    fn clamp_panel_widths(&mut self) {
        let available = self.max_panel_sum();
        let min_sum = MIN_SIDEBAR_WIDTH + MIN_CHAT_WIDTH;
        if available >= min_sum {
            let chat_width = self
                .preferred_chat_width
                .clamp(MIN_CHAT_WIDTH, available - MIN_SIDEBAR_WIDTH);
            self.sidebar_width = self
                .preferred_sidebar_width
                .clamp(MIN_SIDEBAR_WIDTH, available - chat_width);
            self.chat_width = chat_width;
        } else {
            let ratio = available as f32 / min_sum as f32;
            self.sidebar_width = (MIN_SIDEBAR_WIDTH as f32 * ratio).round().max(0.0) as i32;
            self.chat_width = (available - self.sidebar_width).max(0);
        }
    }

    /// Set both left and right column widths; the center keeps at least `MIN_EDITOR_WIDTH`.
    pub fn set_panel_widths(&mut self, sidebar_width: i32, chat_width: i32) {
        self.preferred_sidebar_width = sidebar_width.max(MIN_SIDEBAR_WIDTH);
        self.preferred_chat_width = chat_width.max(MIN_CHAT_WIDTH);
        self.clamp_panel_widths();
    }

    /// Restore column widths saved in the session; preferred widths are not compressed by the current (possibly small) viewport.
    pub fn restore_panel_widths(&mut self, sidebar_width: i32, chat_width: i32) {
        self.preferred_sidebar_width = sidebar_width.max(MIN_SIDEBAR_WIDTH);
        self.preferred_chat_width = chat_width.max(MIN_CHAT_WIDTH);
        self.clamp_panel_widths();
    }

    /// User-set left-column width, unaffected by temporary viewport clamping and suitable for saving in a session.
    pub fn preferred_sidebar_width(&self) -> i32 {
        self.preferred_sidebar_width
    }

    /// User-set right-column width, unaffected by temporary viewport clamping and suitable for saving in a session.
    pub fn preferred_chat_width(&self) -> i32 {
        self.preferred_chat_width
    }

    /// Adjust the left-column width, leaving the right column unchanged.
    pub fn set_sidebar_width(&mut self, width: i32) {
        let upper = (self.max_panel_sum() - self.chat_width).max(MIN_SIDEBAR_WIDTH);
        let width = width.clamp(MIN_SIDEBAR_WIDTH, upper);
        self.preferred_sidebar_width = width;
        self.sidebar_width = width;
    }

    /// Adjust the right-column width, leaving the left column unchanged.
    pub fn set_chat_width(&mut self, width: i32) {
        let upper = (self.max_panel_sum() - self.sidebar_width).max(MIN_CHAT_WIDTH);
        let width = width.clamp(MIN_CHAT_WIDTH, upper);
        self.preferred_chat_width = width;
        self.chat_width = width;
    }

    /// Adjust the chat input-box height while keeping a small visible portion of the message list.
    pub fn set_chat_input_height(&mut self, height: i32) {
        let reserve = PANEL_INSET * 2
            + CHAT_LIST_HEADER_HEIGHT
            + CHAT_LIST_BOTTOM_GAP
            + MIN_CHAT_LIST_HEIGHT
            + CHAT_INPUT_BOTTOM_GAP;
        let upper = (self.canvas_height() - reserve).max(MIN_CHAT_INPUT_HEIGHT);
        self.chat_input_height = height.clamp(MIN_CHAT_INPUT_HEIGHT, upper);
    }

    /// Actual space taken by the left column: fully released when collapsed, with the expanded width still recorded in `sidebar_width`.
    pub fn effective_sidebar_width(&self) -> i32 {
        if self.sidebar_collapsed {
            0
        } else {
            self.sidebar_width
        }
    }

    /// Actual space taken by the right column: fully released when collapsed, with the expanded width still recorded in `chat_width`.
    pub fn effective_chat_width(&self) -> i32 {
        if self.chat_collapsed {
            0
        } else {
            self.chat_width
        }
    }

    pub fn hovered(&self) -> Option<WidgetId> {
        self.hovered
    }

    pub fn set_hovered(&mut self, hit: Option<WidgetId>) {
        self.hovered = hit;
    }

    pub fn is_hovered(&self, id: WidgetId) -> bool {
        self.hovered == Some(id)
    }

    /// Currently open context menu.
    pub fn context_menu(&self) -> Option<ContextMenuState> {
        self.context_menu
    }

    /// Open the context menu at a logical-pixel coordinate, applying it to the given input box.
    /// `table` carries the clicked table cell when the menu was opened over a table.
    pub fn open_context_menu(
        &mut self,
        target: TextTarget,
        anchor: (i32, i32),
        table: Option<TableMenuContext>,
    ) {
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.close_selection_toolbar();
        self.close_link_toolbar();
        self.close_link_edit();
        self.close_chat_mode_menu();
        self.close_code_language_menu();
        self.close_canvas_context_menu();
        self.context_menu = Some(ContextMenuState {
            target,
            anchor,
            table,
        });
    }

    /// Close the context menu.
    pub fn close_context_menu(&mut self) {
        self.context_menu = None;
    }

    /// Currently open canvas blank-area context menu.
    pub fn canvas_context_menu(&self) -> Option<CanvasContextMenuState> {
        self.canvas_context_menu
    }

    /// Open the canvas blank-area context menu, closing other overlays at the same time.
    pub fn open_canvas_context_menu(&mut self, anchor: (i32, i32)) {
        self.close_context_menu();
        self.close_selection_toolbar();
        self.close_link_toolbar();
        self.close_link_edit();
        self.close_block_menu();
        self.close_slash_menu();
        self.tree_menu = None;
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.close_chat_mode_menu();
        self.close_code_language_menu();
        self.canvas_context_menu = Some(CanvasContextMenuState { anchor });
    }

    /// Close the canvas blank-area context menu.
    pub fn close_canvas_context_menu(&mut self) {
        self.canvas_context_menu = None;
    }

    /// Currently open slash-command menu.
    pub fn slash_menu(&self) -> Option<&SlashMenuState> {
        self.slash_menu.as_ref()
    }

    /// Open the slash-command menu for a `/` typed at `slash_offset`, dismissing other overlays.
    pub fn open_slash_menu(&mut self, slash_offset: usize) {
        self.close_context_menu();
        self.close_selection_toolbar();
        self.close_link_toolbar();
        self.close_link_edit();
        self.close_block_menu();
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.tree_menu = None;
        self.close_chat_mode_menu();
        self.close_code_language_menu();
        self.close_canvas_context_menu();
        self.slash_menu = Some(SlashMenuState {
            slash_offset,
            query: String::new(),
            selected: 0,
            scroll_y: 0,
        });
    }

    /// Close the slash-command menu.
    pub fn close_slash_menu(&mut self) {
        self.slash_menu = None;
    }

    /// Current filter query of the open slash menu, or `None` when the `/` trigger or caret is no longer valid.
    ///
    /// The menu stays open only while the caret sits immediately after a whitespace-free query
    /// following a `/` at the start of its line, with no selection or IME preedit active.
    pub fn slash_query(&self) -> Option<String> {
        let menu = self.slash_menu.as_ref()?;
        if self.active_editor.selection.is_some() || !self.active_editor.wysiwyg_preedit.is_empty()
        {
            return None;
        }
        let source = self.source_text();
        let slash = menu.slash_offset;
        if slash >= source.len()
            || !source.is_char_boundary(slash)
            || &source[slash..slash + 1] != "/"
            || !source.is_char_boundary(self.active_editor.wysiwyg_cursor)
        {
            return None;
        }
        let (slash_line, _) = self.line_col_from_byte(slash);
        let (cursor_line, _) = self.line_col_from_byte(self.active_editor.wysiwyg_cursor);
        if cursor_line != slash_line || self.active_editor.wysiwyg_cursor < slash + 1 {
            return None;
        }
        let line_start = self.byte_from_line_col(slash_line, 0);
        let line_end = self.byte_from_line_col(slash_line, usize::MAX);
        if self.active_editor.wysiwyg_cursor > line_end
            || !is_slash_trigger_prefix(&source[line_start..slash])
        {
            return None;
        }
        let query = &source[slash + 1..self.active_editor.wysiwyg_cursor];
        if query.chars().any(char::is_whitespace) {
            return None;
        }
        Some(query.to_owned())
    }

    /// Re-validate the open slash menu against the document and caret, updating its filter query
    /// and closing it when the `/` trigger is no longer valid.
    pub fn refresh_slash_menu(&mut self) {
        let Some(query) = self.slash_query() else {
            self.close_slash_menu();
            return;
        };
        let Some(menu) = self.slash_menu.as_mut() else {
            return;
        };
        if menu.query != query {
            menu.query = query;
            menu.selected = 0;
            menu.scroll_y = 0;
        } else {
            let max = filter_slash_items(&menu.query).len().saturating_sub(1);
            menu.selected = menu.selected.min(max);
        }
    }

    /// Move the highlighted slash-menu item by `delta` rows, wrapping around the filtered list.
    pub fn move_slash_selection(&mut self, delta: i32) {
        let Some(menu) = self.slash_menu.as_mut() else {
            return;
        };
        let count = filter_slash_items(&menu.query).len();
        if count == 0 {
            return;
        }
        menu.selected = (menu.selected as i32 + delta).rem_euclid(count as i32) as usize;
    }

    /// Set the highlighted slash-menu item from hover or click.
    pub fn set_slash_selection(&mut self, index: usize) {
        if let Some(menu) = self.slash_menu.as_mut() {
            menu.selected = index;
        }
    }

    /// Scroll the slash-menu item list; positive `delta` scrolls down.
    pub fn scroll_slash_menu(&mut self, delta: i32, max_scroll: i32) {
        if let Some(menu) = self.slash_menu.as_mut() {
            menu.scroll_y = (menu.scroll_y + delta).clamp(0, max_scroll.max(0));
        }
    }

    /// Currently shown selection toolbar.
    pub fn selection_toolbar(&self) -> Option<SelectionToolbarState> {
        self.selection_toolbar
    }

    /// Show the selection toolbar at the given mouse position; the chat input box and reply bodies do not show the Markdown toolbar.
    pub fn open_selection_toolbar(&mut self, target: TextTarget, anchor: (i32, i32)) {
        if matches!(target, TextTarget::Chat | TextTarget::ChatMessage(_)) {
            self.selection_toolbar = None;
            return;
        }
        self.close_link_toolbar();
        self.close_canvas_context_menu();
        self.selection_toolbar = Some(SelectionToolbarState { target, anchor });
    }

    /// Close the selection toolbar.
    pub fn close_selection_toolbar(&mut self) {
        self.selection_toolbar = None;
    }

    /// Decide whether to show the toolbar from the current selection after a drag ends.
    pub fn refresh_selection_toolbar(&mut self, target: TextTarget, anchor: (i32, i32)) {
        let has_selection = match target {
            TextTarget::Chat | TextTarget::ChatMessage(_) => self
                .chat_message_selection_for(target)
                .is_some_and(|selection| selection.range().1 > selection.range().0),
            _ => self
                .selection_range()
                .is_some_and(|(start, end)| end > start),
        };
        if has_selection {
            self.open_selection_toolbar(target, anchor);
        } else {
            self.close_selection_toolbar();
        }
    }

    /// Get the currently effective reply-body selection for the given text target.
    fn chat_message_selection_for(&self, target: TextTarget) -> Option<ChatMessageSelection> {
        let TextTarget::ChatMessage(index) = target else {
            return None;
        };
        self.chat_message_selection
            .filter(|selection| selection.message == index)
    }

    /// Currently open block-handle menu.
    pub fn block_menu(&self) -> Option<BlockMenuState> {
        self.block_menu
    }

    /// Open the menu at a block handle, closing other overlays at the same time to avoid overlapping hits.
    pub fn open_block_menu(&mut self, anchor: (i32, i32), start: usize, end: usize) {
        self.close_context_menu();
        self.close_selection_toolbar();
        self.close_link_toolbar();
        self.close_link_edit();
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.tree_menu = None;
        self.close_chat_mode_menu();
        self.close_code_language_menu();
        self.close_slash_menu();
        self.close_canvas_context_menu();
        self.block_menu = Some(BlockMenuState {
            anchor,
            block_start: start,
            block_end: end,
            convert_open: false,
        });
    }

    /// Expand or collapse the "Convert to" submenu of the current block menu.
    pub fn set_block_convert_open(&mut self, open: bool) {
        if let Some(menu) = self.block_menu.as_mut() {
            menu.convert_open = open;
        }
    }

    /// Close the block-handle menu.
    pub fn close_block_menu(&mut self) {
        self.block_menu = None;
    }

    /// Whether a block-handle drag is currently in progress.
    pub fn has_block_drag(&self) -> bool {
        self.block_drag.is_some()
    }

    /// Source range of the block being dragged.
    pub fn block_drag_source(&self) -> Option<(usize, usize)> {
        self.block_drag.map(|drag| (drag.start, drag.end))
    }

    /// Whether the block-handle drag has exceeded the click threshold.
    pub fn block_drag_moved(&self) -> bool {
        self.block_drag.is_some_and(|drag| drag.moved)
    }

    /// Current logical-pixel pointer position of the block-handle drag.
    pub fn block_drag_point(&self) -> Option<(i32, i32)> {
        self.block_drag.map(|drag| drag.current)
    }

    /// Start a drag from a block handle; a short-distance release is treated as a click.
    pub fn begin_block_drag(&mut self, start: usize, end: usize, point: (i32, i32)) {
        self.close_block_menu();
        self.block_drag = Some(BlockDrag {
            start,
            end,
            origin: point,
            current: point,
            moved: false,
        });
    }

    /// Update the block-drag pointer position; movement beyond 6 pixels counts as a drag.
    pub fn update_block_drag(&mut self, point: (i32, i32)) {
        if let Some(drag) = self.block_drag.as_mut() {
            drag.current = point;
            if (drag.origin.0 - point.0).abs() > 6 || (drag.origin.1 - point.1).abs() > 6 {
                drag.moved = true;
            }
        }
    }

    /// End the block drag and return the dragged block's range; whether it was truly a drag is decided by `block_drag_moved`.
    pub fn finish_block_drag(&mut self) -> Option<(usize, usize)> {
        self.block_drag.take().map(|drag| (drag.start, drag.end))
    }

    /// Currently open tab-bar "more" menu.
    pub fn tab_menu(&self) -> Option<TabMenuState> {
        self.tab_menu
    }

    /// Open the tab-bar "more" menu at a logical-pixel coordinate.
    pub fn open_tab_menu(&mut self, anchor: (i32, i32)) {
        self.context_menu = None;
        self.tab_context_menu = None;
        self.close_selection_toolbar();
        self.close_link_toolbar();
        self.close_link_edit();
        self.tree_menu = None;
        self.close_chat_mode_menu();
        self.close_canvas_context_menu();
        self.tab_menu = Some(TabMenuState { anchor });
    }

    /// Close the tab-bar "more" menu.
    pub fn close_tab_menu(&mut self) {
        self.tab_menu = None;
    }

    /// Currently open chat mode selection menu.
    pub fn chat_mode_menu(&self) -> Option<ChatModeMenuState> {
        self.chat_mode_menu
    }

    /// Open the chat mode selection menu at a logical-pixel coordinate, closing other overlays at the same time.
    pub fn open_chat_mode_menu(&mut self, anchor: (i32, i32)) {
        self.close_context_menu();
        self.close_selection_toolbar();
        self.close_block_menu();
        self.close_link_toolbar();
        self.close_link_edit();
        self.tree_menu = None;
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.close_code_language_menu();
        self.close_canvas_context_menu();
        self.chat_mode_menu = Some(ChatModeMenuState { anchor });
    }

    /// Close the chat mode selection menu.
    pub fn close_chat_mode_menu(&mut self) {
        self.chat_mode_menu = None;
    }

    /// Currently open code-block language menu.
    pub fn code_language_menu(&self) -> Option<CodeLanguageMenuState> {
        self.code_language_menu
    }

    /// Open the code-block language menu, closing other overlays at the same time.
    pub fn open_code_language_menu(&mut self, anchor: (i32, i32), block_start: usize) {
        self.close_context_menu();
        self.close_selection_toolbar();
        self.close_block_menu();
        self.close_link_toolbar();
        self.close_link_edit();
        self.tree_menu = None;
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.close_chat_mode_menu();
        self.close_canvas_context_menu();
        self.code_language_menu = Some(CodeLanguageMenuState {
            anchor,
            block_start,
        });
    }

    /// Close the code-block language menu.
    pub fn close_code_language_menu(&mut self) {
        self.code_language_menu = None;
    }

    /// Currently open tab context menu.
    pub fn tab_context_menu(&self) -> Option<TabContextMenuState> {
        self.tab_context_menu
    }

    /// Open the context menu at the given tab; an out-of-range index shows no menu.
    pub fn open_tab_context_menu(&mut self, anchor: (i32, i32), tab_index: usize) -> bool {
        if tab_index >= self.tabs.len() {
            return false;
        }
        self.context_menu = None;
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.close_selection_toolbar();
        self.close_link_toolbar();
        self.close_link_edit();
        self.tree_menu = None;
        self.close_chat_mode_menu();
        self.close_canvas_context_menu();
        self.tab_context_menu = Some(TabContextMenuState { anchor, tab_index });
        true
    }

    /// Close the tab context menu.
    pub fn close_tab_context_menu(&mut self) {
        self.tab_context_menu = None;
    }

    /// Whether a tab press is in progress (including a candidate that has not crossed the threshold).
    pub fn has_tab_drag(&self) -> bool {
        self.tab_drag.is_some()
    }

    /// Whether the tab press has crossed the click threshold and entered a real drag.
    pub fn tab_drag_moved(&self) -> bool {
        self.tab_drag.is_some_and(|drag| drag.moved)
    }

    /// Index of the tab where the drag started.
    pub fn tab_drag_source(&self) -> Option<usize> {
        self.tab_drag.map(|drag| drag.from)
    }

    /// Pointer position during the drag, in logical pixels.
    pub fn tab_drag_point(&self) -> Option<(i32, i32)> {
        self.tab_drag.map(|drag| drag.current)
    }

    /// Insertion index of the current drop position; returns None when not dragging.
    pub fn tab_drop_index(&self) -> Option<usize> {
        self.tab_drag
            .filter(|drag| drag.moved)
            .map(|drag| drag.insert_at)
    }

    /// Press a tab: record a candidate first, then decide click or drag on release.
    pub fn begin_tab_drag(&mut self, from: usize, point: (i32, i32)) {
        if from >= self.tabs.len() {
            return;
        }
        self.tab_drag = Some(TabDrag {
            from,
            origin: point,
            current: point,
            insert_at: from,
            moved: false,
        });
    }

    /// Update the drag path and drop position; horizontal movement over 6px counts as a drag, and leaving the tab bar keeps the last drop position.
    pub fn update_tab_drag(&mut self, point: (i32, i32), insert_at: Option<usize>) {
        let Some(drag) = self.tab_drag.as_mut() else {
            return;
        };
        drag.current = point;
        if (drag.origin.0 - point.0).abs() > 6 {
            drag.moved = true;
        }
        if drag.moved {
            if let Some(index) = insert_at {
                drag.insert_at = index.min(self.tabs.len());
            }
        }
    }

    /// End the tab drag, returning the start index, whether it was truly a drag, and the drop insertion index.
    pub fn finish_tab_drag(&mut self) -> Option<(usize, bool, usize)> {
        self.tab_drag
            .take()
            .map(|drag| (drag.from, drag.moved, drag.insert_at))
    }

    /// Cancel the in-progress tab drag.
    pub fn cancel_tab_drag(&mut self) {
        self.tab_drag = None;
    }

    /// Move the tab at `from` to just before `insert_at`, with the active tab following the dragged tab.
    pub fn reorder_tab(&mut self, from: usize, insert_at: usize) {
        if from >= self.tabs.len() {
            return;
        }
        let insert_at = insert_at.min(self.tabs.len());
        let target = if insert_at > from {
            insert_at - 1
        } else {
            insert_at
        };
        if target == from {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(target, tab);
        let active = self.active_tab;
        self.active_tab = if active == from {
            target
        } else if target < from && active >= target && active < from {
            active + 1
        } else if target > from && active > from && active <= target {
            active - 1
        } else {
            active
        };
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        self.splitter_drag = None;
        self.scroll_drag = None;
        self.tab_drag = None;
        self.hovered = None;
        self.context_menu = None;
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.close_selection_toolbar();
    }

    pub fn toggle_chat(&mut self) {
        self.chat_collapsed = !self.chat_collapsed;
        self.splitter_drag = None;
        self.scroll_drag = None;
        self.tab_drag = None;
        self.hovered = None;
        self.context_menu = None;
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.close_selection_toolbar();
    }

    /// Initialize the file tree from a disk scan; only the MEMORY root group is expanded and all folders are collapsed by default.
    pub fn set_file_tree(&mut self, root: PathBuf, nodes: Vec<FileNode>) {
        self.vault_root = root;
        self.file_tree = nodes;
        self.expanded_dirs.clear();
        self.expanded_dirs.insert(PathBuf::new());
        self.tree_scroll_y = 0;
    }

    /// Clear every document-derived state before switching to a different vault.
    pub fn clear_vault_documents(&mut self) {
        self.docs.clear();
        self.tabs.clear();
        self.editors.clear();
        self.active_editor = Editor::empty(self.next_revision());
        self.active_editor_target = None;
        self.active_tab = 0;
        self.active_doc_key = 0;
        self.recent_entries.clear();
        self.recent_revision = self.recent_revision.wrapping_add(1);
        self.search.hits.clear();
        self.search.selected = 0;
        self.journals = None;
        self.derived_cache = RefCell::new(None);
        self.bump_docs_revision();
    }

    /// Close the current vault and return to the empty state with no folder open.
    pub fn close_vault(&mut self) {
        self.clear_vault_documents();
        self.vault_root.clear();
        self.file_tree.clear();
        self.tree_scroll_y = 0;
        self.tree_edit = None;
        self.tree_menu = None;
        self.tree_drag = None;
        self.set_tree_state(true, Vec::new());
    }

    /// Currently visible tree rows: the virtual root is hidden and top-level entries start at depth 0.
    pub fn visible_tree_rows(&self) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        if self.expanded_dirs.contains(Path::new("")) {
            push_tree_rows(&self.file_tree, &self.expanded_dirs, 0, &mut rows);
        }
        rows
    }

    /// Whether a folder is currently expanded.
    pub fn is_dir_expanded(&self, path: &Path) -> bool {
        self.expanded_dirs.contains(path)
    }

    /// Whether the MEMORY group expands the whole tree.
    pub fn is_tree_root_expanded(&self) -> bool {
        self.expanded_dirs.contains(Path::new(""))
    }

    /// Expand or collapse the whole tree, preserving each subdirectory's expanded state.
    pub fn toggle_tree_root(&mut self) {
        if self.expanded_dirs.remove(Path::new("")) {
            self.tree_scroll_y = 0;
            self.tree_edit = None;
            self.tree_menu = None;
        } else {
            self.expanded_dirs.insert(PathBuf::new());
        }
    }

    /// Paths of currently expanded folders (excluding the virtual root), sorted for session persistence.
    pub fn expanded_tree_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = self
            .expanded_dirs
            .iter()
            .filter(|path| !path.as_os_str().is_empty())
            .cloned()
            .collect();
        dirs.sort();
        dirs
    }

    /// Restore the tree's expanded state from a session, ignoring paths that no longer exist in the current file tree.
    pub fn set_tree_state(&mut self, root_expanded: bool, dirs: Vec<PathBuf>) {
        self.expanded_dirs.clear();
        if root_expanded {
            self.expanded_dirs.insert(PathBuf::new());
        } else {
            self.tree_scroll_y = 0;
            self.tree_edit = None;
            self.tree_menu = None;
        }
        let mut existing = HashSet::new();
        collect_dir_paths(&self.file_tree, &mut existing);
        self.expanded_dirs
            .extend(dirs.into_iter().filter(|path| existing.contains(path)));
    }

    /// Maximum scroll offset of the file-tree content relative to the given viewport height.
    pub fn tree_max_scroll(&self, viewport_height: i32) -> i32 {
        (self.visible_tree_rows().len() as i32 * TREE_ROW_HEIGHT - viewport_height).max(0)
    }

    pub fn clamp_tree_scroll(&mut self, max_scroll: i32) {
        self.tree_scroll_y = self.tree_scroll_y.clamp(0, max_scroll.max(0));
    }

    pub fn scroll_tree(&mut self, delta_lines: f32, max_scroll: i32) {
        let pixels = (delta_lines * TREE_ROW_HEIGHT as f32).round() as i32;
        self.tree_scroll_y = (self.tree_scroll_y + pixels).clamp(0, max_scroll.max(0));
    }

    /// Expand or collapse the given tree row; file rows are unaffected.
    pub fn toggle_tree_row(&mut self, index: usize) {
        let Some(row) = self.visible_tree_rows().into_iter().nth(index) else {
            return;
        };
        if !row.is_dir {
            return;
        }
        if !self.expanded_dirs.remove(&row.path) {
            self.expanded_dirs.insert(row.path);
        }
    }

    /// Expand or collapse a folder by its path, regardless of its visible row index.
    pub fn toggle_expanded_dir(&mut self, path: &Path) {
        if !self.expanded_dirs.remove(path) {
            self.expanded_dirs.insert(path.to_path_buf());
        }
    }

    /// Ancestor folders of the first visible tree row, pinned ("sticky") at the top of the
    /// viewport while scrolling, as in common file explorers: each ancestor sticks to the
    /// next top slot once its own row has scrolled out of view, and clicking a pinned row
    /// collapses that folder. At most `viewport rows - 1` rows stick so at least one
    /// regular row always stays visible; the shallowest ancestors come first.
    pub fn sticky_tree_rows(&self, viewport_height: i32) -> Vec<TreeRow> {
        let rows = self.visible_tree_rows();
        if rows.is_empty() || viewport_height < TREE_ROW_HEIGHT * 2 {
            return Vec::new();
        }
        let content_height = rows.len() as i32 * TREE_ROW_HEIGHT;
        let scroll = self
            .tree_scroll_y
            .clamp(0, (content_height - viewport_height).max(0));
        let max_sticky = (viewport_height / TREE_ROW_HEIGHT - 1).max(0) as usize;
        let first = (scroll / TREE_ROW_HEIGHT) as usize;
        // Walk the rows above the viewport keeping the open folder chain: the remaining
        // stack is exactly the ancestor chain of the first visible row.
        let mut stack: Vec<TreeRow> = Vec::new();
        for row in rows.iter().take(first) {
            while stack.last().is_some_and(|top| top.depth >= row.depth) {
                stack.pop();
            }
            if row.is_dir {
                stack.push(row.clone());
            }
        }
        stack.truncate(max_sticky);
        stack
    }

    /// Open a file in the tree: read its content from disk and reuse a tab with the same path.
    pub fn open_tree_file(&mut self, index: usize) {
        let Some(row) = self.visible_tree_rows().into_iter().nth(index) else {
            return;
        };
        if row.is_dir {
            return;
        }
        self.open_path(&row.path);
    }

    /// Open a real file relative to the vault root, shared by the tree and RECENT.
    pub fn open_path(&mut self, relative: &Path) {
        let path = self.vault_root.join(relative);
        self.save_current_doc();
        let id = match self
            .docs
            .iter()
            .find(|doc| doc.path.as_deref() == Some(path.as_path()))
            .map(|doc| doc.id)
        {
            Some(id) => id,
            None => {
                let content = std::fs::read_to_string(&path).unwrap_or_default();
                let title = relative
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let id = DocId::next();
                self.docs.push(mock::Doc {
                    id,
                    title,
                    content,
                    path: Some(path.clone()),
                });
                self.bump_docs_revision();
                id
            }
        };
        self.open_doc(id);
    }

    /// Disk path of the current document, used by the file tree to highlight the selected row.
    pub fn active_doc_path(&self) -> Option<&Path> {
        self.active_doc().and_then(|doc| doc.path.as_deref())
    }

    /// Reload the current document after the Agent writes to disk; stale in-memory content is never written back.
    pub fn reload_active_doc_from_disk(&mut self) -> bool {
        let Some(path) = self.active_doc_path().map(Path::to_path_buf) else {
            return false;
        };
        let Ok(content) = std::fs::read_to_string(&path) else {
            return false;
        };
        let Some(id) = self.active_doc_id() else {
            return false;
        };
        if let Some(doc) = self.doc_mut_by_id(id) {
            doc.content = content.clone();
        }
        self.bump_docs_revision();
        self.active_editor.lines = split_lines(&content).into();
        self.bump_doc_revision();
        self.active_editor.cursor_line = self
            .active_editor
            .cursor_line
            .min(self.active_editor.lines.len().saturating_sub(1));
        self.active_editor.cursor_col = self.line_char_len(self.active_editor.cursor_line);
        self.active_editor.wysiwyg_cursor = content.len();
        self.active_editor.selection = None;
        // Other tabs can hold the same file; refresh their stashed editors to avoid writing stale text back.
        let target = TabTarget::Doc(id);
        if let Some(editor) = self.editors.get_mut(&target) {
            editor.lines = split_lines(&content).into();
            editor.bump_revision();
            editor.cursor_line = editor.cursor_line.min(editor.lines.len().saturating_sub(1));
            editor.cursor_col = editor.line_char_len(editor.cursor_line);
            editor.wysiwyg_cursor = editor.wysiwyg_cursor.min(content.len());
            editor.selection = None;
        }
        true
    }

    /// Preserve existing expanded state after a rescan so file operations do not collapse every directory.
    pub fn refresh_file_tree(&mut self, nodes: Vec<FileNode>) {
        self.file_tree = nodes;
    }

    /// Before searching, add all files in the vault to `docs` so previously unopened files also take part in full-text search.
    ///
    /// Files already added by absolute path are not added twice; files that cannot be read as UTF-8 (for example images) are skipped.
    /// Only missing entries are added here; in-memory documents are not overwritten, avoiding loss of unsaved edits.
    pub fn ensure_vault_search_docs(&mut self) {
        if self.vault_root.as_os_str().is_empty() {
            return;
        }
        let root = self.vault_root.clone();
        let tree = self.file_tree.clone();
        let mut relatives = Vec::new();
        collect_file_paths(&tree, &mut relatives);
        let mut changed = false;
        for relative in relatives {
            let absolute = root.join(&relative);
            if self
                .docs
                .iter()
                .any(|doc| doc.path.as_deref() == Some(absolute.as_path()))
            {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&absolute) else {
                continue;
            };
            let title = relative
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.docs.push(mock::Doc {
                id: DocId::next(),
                title,
                content,
                path: Some(absolute),
            });
            changed = true;
        }
        if changed {
            self.bump_docs_revision();
        }
    }

    /// Return the stable ID of the active document when its tab really corresponds to a document.
    pub fn searchable_active_doc(&self) -> Option<DocId> {
        let id = self.active_doc_id()?;
        self.doc_by_id(id)?;
        Some(id)
    }

    pub fn expand_tree_dir(&mut self, path: PathBuf) {
        self.expanded_dirs.insert(path);
    }

    /// After a file is renamed or moved, synchronize the paths of open documents and recent files.
    /// `from` and `to` are paths relative to the vault root; documents store absolute paths, which must be resolved before matching.
    pub fn update_doc_paths(&mut self, from: &Path, to: Option<&Path>) {
        let doc_from = self.vault_root.join(from);
        let doc_to = to.map(|destination| self.vault_root.join(destination));
        let mut changed = false;
        let mut removed = Vec::new();
        if to.is_none() {
            let mut kept = Vec::with_capacity(self.docs.len());
            for doc in self.docs.drain(..) {
                let matches = doc
                    .path
                    .as_deref()
                    .is_some_and(|path| path.strip_prefix(&doc_from).is_ok());
                if matches {
                    removed.push(doc.id);
                    changed = true;
                } else {
                    kept.push(doc);
                }
            }
            self.docs = kept;
        } else {
            for doc in &mut self.docs {
                let Some(path) = doc.path.as_deref() else {
                    continue;
                };
                let Some(tail) = path.strip_prefix(&doc_from).ok() else {
                    continue;
                };
                if let Some(destination) = doc_to.as_deref() {
                    let next = if tail.as_os_str().is_empty() {
                        destination.to_path_buf()
                    } else {
                        destination.join(tail)
                    };
                    if let Some(name) = next.file_name() {
                        doc.title = name.to_string_lossy().into_owned();
                    }
                    doc.path = Some(next);
                    changed = true;
                }
            }
        }
        if !removed.is_empty() {
            let active_removed = matches!(
                self.active_editor_target,
                Some(TabTarget::Doc(id)) if removed.contains(&id)
            );
            self.tabs.retain(|target| match target {
                TabTarget::Doc(id) => !removed.contains(id),
                _ => true,
            });
            self.editors.retain(|target, _| match target {
                TabTarget::Doc(id) => !removed.contains(id),
                _ => true,
            });
            self.search.hits.retain(|result| match result.hit.doc_id {
                Some(id) => !removed.contains(&id),
                None => true,
            });
            self.search.selected = self.search.selected.min(self.search.hits.len());
            if active_removed {
                self.active_editor_target = None;
                self.active_editor = Editor::empty(self.next_revision());
            }
            if self.tabs.is_empty() {
                self.active_tab = 0;
                self.active_editor_target = None;
                self.active_editor = Editor::empty(self.next_revision());
                self.active_doc_key = 0;
            } else {
                self.active_tab = self.active_tab.min(self.tabs.len() - 1);
                self.activate_tab_position(self.active_tab, false);
            }
        }
        if changed {
            self.bump_docs_revision();
        }
        let before = self.recent_entries.clone();
        self.recent_entries = self
            .recent_entries
            .iter()
            .filter_map(|entry| {
                let path = match to {
                    Some(destination) => match entry.path.strip_prefix(from) {
                        Ok(tail) => {
                            if tail.as_os_str().is_empty() {
                                destination.to_path_buf()
                            } else {
                                destination.join(tail)
                            }
                        }
                        Err(_) => entry.path.clone(),
                    },
                    None => match entry.path.strip_prefix(from) {
                        Ok(_) => return None,
                        Err(_) => entry.path.clone(),
                    },
                };
                Some(RecentEntry {
                    path,
                    opened_at: entry.opened_at,
                })
            })
            .collect();
        if self.recent_entries != before {
            self.recent_revision = self.recent_revision.wrapping_add(1);
        }
    }

    /// Number of recent files to keep, as specified in settings.
    pub fn recent_limit(&self) -> usize {
        self.settings.values.recent_limit.max(1)
    }

    /// Recent-file records, ordered by most recent use.
    pub fn recent_entries(&self) -> &[RecentEntry] {
        &self.recent_entries
    }

    /// Version of the recent-file list; the app writes config back when it changes.
    pub fn recent_revision(&self) -> u64 {
        self.recent_revision
    }

    /// Load persisted recent-file records at startup.
    pub fn set_recent_entries(&mut self, entries: Vec<(PathBuf, u64)>) {
        let mut next: Vec<RecentEntry> = Vec::new();
        for (path, opened_at) in entries {
            if path.as_os_str().is_empty()
                || path.is_absolute()
                || next.iter().any(|entry| entry.path == path)
            {
                continue;
            }
            next.push(RecentEntry { path, opened_at });
            if next.len() >= self.recent_limit() {
                break;
            }
        }
        if next != self.recent_entries {
            self.recent_entries = next;
            self.recent_revision = self.recent_revision.wrapping_add(1);
        }
    }

    /// Compatibility entry point that loads paths only; old configs have no time, so the UI falls back to the file's modification time.
    pub fn set_recent_paths(&mut self, paths: Vec<PathBuf>) {
        self.set_recent_entries(paths.into_iter().map(|path| (path, 0)).collect());
    }

    /// Update the recent list when a file is actually opened, with the newest file first.
    pub fn note_recent_path(&mut self, path: &Path) {
        let target = path.to_path_buf();
        if target.as_os_str().is_empty() || target.is_absolute() {
            return;
        }
        let now = unix_seconds();
        if let Some(first) = self.recent_entries.first_mut() {
            if first.path == target {
                if first.opened_at != now {
                    first.opened_at = now;
                    self.recent_revision = self.recent_revision.wrapping_add(1);
                }
                return;
            }
        }
        self.recent_entries.retain(|entry| entry.path != target);
        self.recent_entries.insert(
            0,
            RecentEntry {
                path: target,
                opened_at: now,
            },
        );
        self.recent_entries.truncate(self.recent_limit());
        self.recent_revision = self.recent_revision.wrapping_add(1);
    }

    /// Recently used files currently displayable; paths that have been deleted are not shown.
    pub fn recent_rows(&self) -> Vec<RecentRow> {
        self.recent_entries
            .iter()
            .filter(|entry| self.vault_root.join(entry.path.as_path()).is_file())
            .take(self.recent_limit())
            .map(|entry| {
                let full_path = self.vault_root.join(entry.path.as_path());
                let opened_at = if entry.opened_at == 0 {
                    modified_unix_seconds(&full_path)
                } else {
                    entry.opened_at
                };
                let name = self
                    .docs
                    .iter()
                    .find(|doc| doc.path.as_deref() == Some(entry.path.as_path()))
                    .map(|doc| doc.title.clone())
                    .or_else(|| {
                        entry
                            .path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                    })
                    .unwrap_or_default();
                RecentRow {
                    name,
                    path: entry.path.clone(),
                    opened_at,
                }
            })
            .collect()
    }

    /// Open a real file from the RECENT list.
    pub fn open_recent_file(&mut self, index: usize) {
        let Some(row) = self.recent_rows().into_iter().nth(index) else {
            return;
        };
        self.open_path(&row.path);
    }

    pub fn tree_menu(&self) -> Option<&TreeMenuState> {
        self.tree_menu.as_ref()
    }

    /// Open the context menu at the given tree row; return whether a valid row was hit.
    pub fn open_tree_menu(&mut self, anchor: (i32, i32), row_index: usize) -> bool {
        let Some(row) = self.visible_tree_rows().into_iter().nth(row_index) else {
            return false;
        };
        self.context_menu = None;
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.close_selection_toolbar();
        self.close_link_toolbar();
        self.close_link_edit();
        self.close_chat_mode_menu();
        self.close_canvas_context_menu();
        self.tree_menu = Some(TreeMenuState {
            anchor,
            row_index,
            path: row.path,
            is_dir: row.is_dir,
        });
        true
    }

    /// Open the root-directory menu in the bottom notes bar for creating top-level entries.
    pub fn open_root_tree_menu(&mut self, anchor: (i32, i32)) {
        self.context_menu = None;
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.close_selection_toolbar();
        self.close_link_toolbar();
        self.close_link_edit();
        self.close_chat_mode_menu();
        self.close_canvas_context_menu();
        self.tree_menu = Some(TreeMenuState {
            anchor,
            row_index: usize::MAX,
            path: PathBuf::new(),
            is_dir: true,
        });
    }

    pub fn close_tree_menu(&mut self) {
        self.tree_menu = None;
    }

    /// Enter in-place rename: the entry already exists and its default name is fully selected.
    pub fn begin_tree_edit(&mut self, target: PathBuf, text: String) {
        let mut input = TextInput::new(text);
        input.select_all();
        self.tree_menu = None;
        self.tree_edit = Some(TreeEdit { target, input });
    }

    pub fn close_tree_edit(&mut self) {
        self.tree_edit = None;
    }

    /// Find the index of a given path among the visible tree rows.
    pub fn tree_row_index(&self, path: &Path) -> Option<usize> {
        self.visible_tree_rows()
            .iter()
            .position(|row| row.path == path)
    }

    /// Scroll the given tree row into view, used to rename immediately after creating it.
    pub fn scroll_tree_row_into_view(&mut self, index: usize, viewport_height: i32) {
        let top = index as i32 * TREE_ROW_HEIGHT;
        let bottom = top + TREE_ROW_HEIGHT;
        let max_scroll = self.tree_max_scroll(viewport_height);
        self.tree_scroll_y =
            rr_core::ensure_visible(top, bottom, self.tree_scroll_y, viewport_height);
        self.clamp_tree_scroll(max_scroll);
    }

    pub fn insert_tree_edit_text(&mut self, value: &str) {
        if let Some(edit) = self.tree_edit.as_mut() {
            edit.input.insert_text(value);
        }
    }

    pub fn tree_edit_backspace(&mut self) {
        if let Some(edit) = self.tree_edit.as_mut() {
            edit.input.backspace();
        }
    }

    pub fn tree_edit_delete_forward(&mut self) {
        if let Some(edit) = self.tree_edit.as_mut() {
            edit.input.delete_forward();
        }
    }

    /// Move the caret in an inline input box by a number of characters.
    pub fn move_tree_edit_cursor(&mut self, delta: i32) {
        if let Some(edit) = self.tree_edit.as_mut() {
            edit.input.move_cursor(delta, false);
        }
    }

    pub fn move_tree_edit_cursor_edge(&mut self, to_end: bool) {
        if let Some(edit) = self.tree_edit.as_mut() {
            edit.input.move_cursor_document(to_end, false);
        }
    }

    /// On a click in the rename input box, place the caret by byte index and cancel the initial select-all.
    pub fn set_tree_edit_cursor(&mut self, cursor: usize) {
        if let Some(edit) = self.tree_edit.as_mut() {
            edit.input.set_cursor(cursor, false);
        }
    }

    /// Press a tree row: record a drag candidate first, then decide click or move on release.
    pub fn begin_tree_drag(&mut self, index: usize, point: (i32, i32)) {
        let Some(row) = self.visible_tree_rows().into_iter().nth(index) else {
            return;
        };
        let draggable = !row.path.as_os_str().is_empty();
        self.tree_drag = Some(TreeDrag {
            index,
            path: row.path,
            start: point,
            moved: false,
            draggable,
            drop_target: None,
        });
    }

    /// Enter the drag state once movement exceeds the threshold and record the current drop target.
    pub fn update_tree_drag(&mut self, point: (i32, i32), target: Option<PathBuf>) {
        let Some(drag) = self.tree_drag.as_mut() else {
            return;
        };
        let dx = point.0 - drag.start.0;
        let dy = point.1 - drag.start.1;
        if dx * dx + dy * dy > 16 {
            drag.moved = true;
        }
        let invalid = target
            .as_ref()
            .is_some_and(|path| path.starts_with(&drag.path));
        drag.drop_target = if drag.moved && drag.draggable && !invalid {
            target
        } else {
            None
        };
    }

    /// Whether a tree-row press is in progress (including one that has not yet crossed the drag threshold).
    pub fn has_tree_drag(&self) -> bool {
        self.tree_drag.is_some()
    }

    pub fn dragging_tree(&self) -> bool {
        self.tree_drag.as_ref().is_some_and(|drag| drag.moved)
    }

    /// After a directory is renamed or moved, synchronize the paths of expanded subdirectories.
    pub fn rename_expanded_dir(&mut self, from: &Path, to: &Path) {
        let renamed: Vec<PathBuf> = self
            .expanded_dirs
            .iter()
            .filter(|path| path.starts_with(from))
            .filter_map(|path| path.strip_prefix(from).ok().map(|tail| to.join(tail)))
            .collect();
        self.remove_expanded_under(from);
        self.expanded_dirs.extend(renamed);
    }

    pub fn remove_expanded_under(&mut self, prefix: &Path) {
        self.expanded_dirs.retain(|path| !path.starts_with(prefix));
    }

    pub fn tree_drop_target(&self) -> Option<&Path> {
        self.tree_drag
            .as_ref()
            .and_then(|drag| drag.drop_target.as_deref())
    }

    pub fn finish_tree_drag(&mut self) -> Option<TreeDragOutcome> {
        let drag = self.tree_drag.take()?;
        if !drag.moved {
            return Some(TreeDragOutcome::Click(drag.index));
        }
        if !drag.draggable {
            return None;
        }
        drag.drop_target.map(|to| TreeDragOutcome::Move {
            from: drag.path,
            to,
        })
    }

    pub fn cancel_tree_drag(&mut self) {
        self.tree_drag = None;
    }

    pub fn dragging_splitter(&self) -> Option<Splitter> {
        self.splitter_drag.map(|drag| drag.splitter)
    }

    pub fn begin_splitter_drag(&mut self, splitter: Splitter, design_x: i32) {
        if (splitter == Splitter::Sidebar && self.sidebar_collapsed)
            || (splitter == Splitter::Chat && self.chat_collapsed)
        {
            return;
        }
        self.splitter_drag = Some(SplitterDrag {
            splitter,
            start_x: design_x,
            sidebar_width: self.sidebar_width,
            chat_width: self.chat_width,
            start_ratio: self.split_ratio,
            track_width: 0,
        });
    }

    /// Start dragging the center splitter in Split mode; `track_width` is the allocatable width of the two columns.
    pub fn begin_split_divider_drag(&mut self, design_x: i32, track_width: i32) {
        self.splitter_drag = Some(SplitterDrag {
            splitter: Splitter::Middle,
            start_x: design_x,
            sidebar_width: self.sidebar_width,
            chat_width: self.chat_width,
            start_ratio: self.split_ratio,
            track_width,
        });
    }

    /// Set the source-pane ratio in Split mode, clamped to the allowed range.
    pub fn set_split_ratio(&mut self, ratio: f32) {
        if ratio.is_finite() {
            self.split_ratio = ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
        }
    }

    pub fn update_splitter_drag(&mut self, design_x: i32) {
        let Some(drag) = self.splitter_drag else {
            return;
        };
        let delta = design_x - drag.start_x;
        match drag.splitter {
            Splitter::Sidebar => self.set_sidebar_width(drag.sidebar_width + delta),
            Splitter::Chat => self.set_chat_width(drag.chat_width - delta),
            Splitter::Middle => {
                if drag.track_width > 0 {
                    let ratio = drag.start_ratio + delta as f32 / drag.track_width as f32;
                    self.set_split_ratio(ratio);
                }
            }
        }
    }

    pub fn end_splitter_drag(&mut self) {
        self.splitter_drag = None;
    }

    pub fn dragging_chat_input_resize(&self) -> bool {
        self.chat_input_drag.is_some()
    }

    /// Press the handle on the chat input box's top edge; `design_y` is the logical-pixel y at the press.
    pub fn begin_chat_input_resize(&mut self, design_y: i32) {
        self.chat_input_drag = Some(ChatInputDrag {
            start_y: design_y,
            start_height: self.chat_input_height,
        });
    }

    /// Moving the handle up increases the input-box height; moving it down decreases it.
    pub fn update_chat_input_resize(&mut self, design_y: i32) {
        if let Some(drag) = self.chat_input_drag {
            self.set_chat_input_height(drag.start_height + drag.start_y - design_y);
        }
    }

    pub fn end_chat_input_resize(&mut self) {
        self.chat_input_drag = None;
    }

    /// Which scroll region is currently being dragged.
    pub fn dragging_scroll(&self) -> Option<ScrollTarget> {
        self.scroll_drag.map(|drag| drag.target)
    }

    /// Start dragging a scrollbar; `design_y` is the logical-pixel y at the press and `travel` is the thumb travel.
    pub fn begin_scroll_drag(&mut self, target: ScrollTarget, design_y: i32, travel: i32) {
        self.active_editor.text_pointer.end_drag();
        let start_scroll = match target {
            ScrollTarget::Doc => self.active_editor.doc_scroll_y,
            ScrollTarget::Wysiwyg => self.active_editor.wysiwyg_scroll_y,
            ScrollTarget::Chat => self.chat_scroll_y,
            ScrollTarget::Tree => self.tree_scroll_y,
            ScrollTarget::Journals => self.journals.as_ref().map_or(0, |state| state.scroll_y),
            ScrollTarget::Search => self.search.scroll_y,
            ScrollTarget::SlashMenu => self.slash_menu.as_ref().map_or(0, |menu| menu.scroll_y),
        };
        self.scroll_drag = Some(ScrollDrag {
            target,
            start_y: design_y,
            start_scroll,
            travel: travel.max(1),
        });
    }

    /// Update the scroll position of the corresponding region from the drag distance.
    pub fn update_scroll_drag(&mut self, design_y: i32, max_scroll: i32) {
        let Some(drag) = self.scroll_drag else {
            return;
        };
        let scroll = scrollbar_drag_scroll_y(
            drag.start_scroll,
            drag.start_y,
            design_y,
            drag.travel,
            max_scroll,
        );
        match drag.target {
            ScrollTarget::Doc => self.active_editor.doc_scroll_y = scroll,
            ScrollTarget::Wysiwyg => self.active_editor.wysiwyg_scroll_y = scroll,
            ScrollTarget::Chat => self.chat_scroll_y = scroll,
            ScrollTarget::Tree => self.tree_scroll_y = scroll,
            ScrollTarget::Journals => {
                if let Some(state) = self.journals.as_mut() {
                    state.scroll_y = scroll;
                }
            }
            ScrollTarget::Search => self.search.scroll_y = scroll,
            ScrollTarget::SlashMenu => {
                if let Some(menu) = self.slash_menu.as_mut() {
                    menu.scroll_y = scroll;
                }
            }
        }
    }

    /// When the track is clicked, set the scroll position directly to the target.
    pub fn scroll_to(&mut self, target: ScrollTarget, scroll_y: i32, max_scroll: i32) {
        let scroll = scroll_y.clamp(0, max_scroll.max(0));
        match target {
            ScrollTarget::Doc => self.active_editor.doc_scroll_y = scroll,
            ScrollTarget::Wysiwyg => self.active_editor.wysiwyg_scroll_y = scroll,
            ScrollTarget::Chat => self.chat_scroll_y = scroll,
            ScrollTarget::Tree => self.tree_scroll_y = scroll,
            ScrollTarget::Journals => {
                if let Some(state) = self.journals.as_mut() {
                    state.scroll_y = scroll;
                }
            }
            ScrollTarget::Search => self.search.scroll_y = scroll,
            ScrollTarget::SlashMenu => {
                if let Some(menu) = self.slash_menu.as_mut() {
                    menu.scroll_y = scroll;
                }
            }
        }
    }

    /// Hit ranges of the current search in the current document, used by the source and WYSIWYG editors to draw backgrounds.
    pub fn search_matches_in_active_doc(&self) -> Vec<(usize, usize)> {
        let Some(active) = self.searchable_active_doc() else {
            return Vec::new();
        };
        self.search
            .hits
            .iter()
            .filter(|result| {
                result.hit.doc_id == Some(active) && result.hit.kind == SearchHitKind::Content
            })
            .map(|result| (result.hit.byte_start, result.hit.byte_end))
            .collect()
    }

    /// Approximately scroll the target line into view by line number. The event layer has no layout cache and cannot compute wrapped line heights exactly;
    /// so the upper bound is estimated from the total line count to ensure scrolling stays within the content.
    pub fn scroll_line_into_view(
        &mut self,
        target: ScrollTarget,
        line: usize,
        line_height: i32,
        visible_height: i32,
    ) {
        let line_height = line_height.max(1);
        let top = line.saturating_sub(3) as i32 * line_height;
        let content_height = self.active_editor.lines.len() as i32 * line_height;
        let max_scroll = (content_height - visible_height.max(1)).max(0);
        self.scroll_to(target, top, max_scroll);
    }

    pub fn end_scroll_drag(&mut self) {
        self.scroll_drag = None;
    }

    pub fn show_resize_cursor(&self) -> bool {
        self.resize_cursor
    }

    pub fn set_resize_cursor(&mut self, active: bool) {
        self.resize_cursor = active;
    }

    /// Cycle modes in the order source → split → WYSIWYG.
    pub fn toggle_mode(&mut self) {
        let next = match self.mode {
            ViewMode::Source => ViewMode::Split,
            ViewMode::Split => ViewMode::Wysiwyg,
            ViewMode::Wysiwyg => ViewMode::Canvas,
            ViewMode::Canvas => ViewMode::Source,
        };
        self.set_mode(next);
    }

    /// Switch to the given mode, keeping the caret continuous across the two representations.
    pub fn set_mode(&mut self, mode: ViewMode) {
        if self.mode == mode {
            return;
        }
        self.save_current_doc();
        let next_pane = mode.default_pane();
        self.sync_cursors(self.active_editor.active_pane, next_pane);
        self.mode = mode;
        self.active_editor.active_pane = next_pane;
        self.active_editor.text_pointer.end_drag();
        self.close_selection_toolbar();
        self.close_block_menu();
        self.close_code_language_menu();
        self.close_slash_menu();
        self.close_canvas_context_menu();
        self.active_editor.editor_preedit.clear();
        self.active_editor.wysiwyg_preedit.clear();
        if mode == ViewMode::Canvas {
            // Canvas properties live in the Related panel, mirroring Excalidraw's property sidebar.
            self.side_panel_page = SidePanelPage::Related;
        }
    }

    /// Switch which pane receives input in Split mode.
    pub fn set_active_pane(&mut self, pane: EditorPane) {
        if self.active_editor.active_pane == pane {
            return;
        }
        self.active_editor.set_active_pane(pane);
        self.active_editor.text_pointer.end_drag();
        self.close_selection_toolbar();
        self.close_slash_menu();
        self.active_editor.editor_preedit.clear();
        self.active_editor.wysiwyg_preedit.clear();
    }

    pub fn add_doc(&mut self) {
        let id = DocId::next();
        let title = format!("Untitled {}", self.docs.len() + 1);
        self.docs.push(mock::Doc {
            id,
            title: title.clone(),
            content: format!("# {title}\n\nA new note created in the local demo.\n"),
            path: None,
        });
        self.bump_docs_revision();
        self.open_doc(id);
    }

    /// Target of the currently active tab; the Journals and Calendar virtual pages correspond to no document.
    pub fn active_tab_target(&self) -> Option<TabTarget> {
        self.tabs.get(self.active_tab).copied()
    }

    /// Stable ID of the active document tab, if any.
    pub fn active_doc_id(&self) -> Option<DocId> {
        match self.active_tab_target() {
            Some(TabTarget::Doc(id)) => Some(id),
            _ => None,
        }
    }

    /// Look up a document by its stable ID.
    pub fn doc_by_id(&self, id: DocId) -> Option<&mock::Doc> {
        self.docs.iter().find(|doc| doc.id == id)
    }

    /// Look up a mutable document by its stable ID.
    pub fn doc_mut_by_id(&mut self, id: DocId) -> Option<&mut mock::Doc> {
        self.docs.iter_mut().find(|doc| doc.id == id)
    }

    /// Document backing the active tab, if any.
    pub fn active_doc(&self) -> Option<&mock::Doc> {
        self.active_doc_id().and_then(|id| self.doc_by_id(id))
    }

    pub fn is_journals_active(&self) -> bool {
        matches!(self.active_tab_target(), Some(TabTarget::Journals))
    }

    pub fn is_calendar_active(&self) -> bool {
        matches!(self.active_tab_target(), Some(TabTarget::Calendar))
    }

    pub fn calendar(&self) -> &CalendarState {
        &self.calendar
    }

    pub fn calendar_mut(&mut self) -> &mut CalendarState {
        &mut self.calendar
    }

    pub fn journals(&self) -> Option<&JournalState> {
        self.journals.as_ref()
    }

    pub fn journals_mut(&mut self) -> Option<&mut JournalState> {
        self.journals.as_mut()
    }

    /// Load the journal for the given date on demand and return its index in the reverse-ordered list.
    pub fn load_journal_date(&mut self, date: JournalDate) -> Option<usize> {
        if self.vault_root.as_os_str().is_empty() {
            return None;
        }
        if self.journals.is_none() {
            let (state, _) = journals::JournalState::load(&self.vault_root).ok()?;
            self.journals = Some(state);
        }
        self.journals.as_mut()?.ensure_date(&self.vault_root, date)
    }

    pub fn scroll_journals(&mut self, delta_lines: f32, max_scroll: i32) {
        // When scrolling down and already at the bottom, extend the date window; newly loaded dates are appended so the current scroll position is unaffected.
        let at_bottom = self
            .journals
            .as_ref()
            .is_some_and(|state| state.scroll_y >= max_scroll);
        if delta_lines > 0.0 && at_bottom {
            self.extend_journals_window();
        }
        if let Some(state) = self.journals.as_mut() {
            state.scroll(delta_lines, max_scroll);
        }
    }

    /// Extend the journal date window downward; do nothing when there is no vault.
    fn extend_journals_window(&mut self) {
        if self.vault_root.as_os_str().is_empty() {
            return;
        }
        let Some(journals) = self.journals.as_mut() else {
            return;
        };
        journals.extend_window(
            &self.vault_root,
            journals::SCROLL_EXTEND_DAYS,
            journals::SCROLL_EXTEND_MAX_STEPS,
        );
    }

    /// Open Journals in the left column: load date files and reuse or create a virtual tab.
    /// Return whether today's file was created so the caller can refresh the file tree; with no vault, still switch to the empty virtual page.
    pub fn open_journals(&mut self) -> bool {
        self.save_current_doc();
        self.close_selection_toolbar();
        self.close_slash_menu();
        let created_today = if self.vault_root.as_os_str().is_empty() {
            // With no folder open, no journal files are loaded or created and the page renders empty.
            self.journals = None;
            false
        } else {
            match journals::JournalState::load(&self.vault_root) {
                Ok((state, outcome)) => {
                    self.journals = Some(state);
                    outcome.created_today
                }
                Err(_) => false,
            }
        };
        let target = TabTarget::Journals;
        let position = match self.tabs.iter().position(|item| *item == target) {
            Some(position) => position,
            None => {
                self.tabs.push(target);
                self.tabs.len() - 1
            }
        };
        self.activate_tab_position(position, true);
        created_today
    }

    /// Open Calendar in the left column: reuse or create a virtual tab that corresponds to no file.
    pub fn open_calendar(&mut self) {
        let target = TabTarget::Calendar;
        let position = match self.tabs.iter().position(|item| *item == target) {
            Some(position) => position,
            None => {
                self.tabs.push(target);
                self.tabs.len() - 1
            }
        };
        self.activate_tab_position(position, true);
    }

    fn load_journals(&mut self) {
        if self.vault_root.as_os_str().is_empty() {
            return;
        }
        self.close_selection_toolbar();
        if self.journals.is_none() {
            if let Ok((mut state, _)) = journals::JournalState::load(&self.vault_root) {
                state.scroll_y = 0;
                self.journals = Some(state);
            }
        }
    }

    pub fn open_doc(&mut self, id: DocId) {
        if self.doc_by_id(id).is_none() {
            return;
        }
        let target = TabTarget::Doc(id);
        if self.active_editor_target == Some(target) && self.active_tab_target() == Some(target) {
            return;
        }
        self.save_current_doc();
        let position = match self.tabs.iter().position(|item| *item == target) {
            Some(position) => position,
            None => {
                self.tabs.push(target);
                self.tabs.len() - 1
            }
        };
        self.activate_tab_position(position, false);
    }

    pub fn activate_tab(&mut self, tab_index: usize) {
        let Some(target) = self.tabs.get(tab_index).copied() else {
            return;
        };
        if tab_index == self.active_tab && self.active_editor_target == Some(target) {
            return;
        }
        self.activate_tab_position(tab_index, true);
    }

    /// Stash the active editor under its tab and install the editor owned by `target`.
    fn switch_editor(&mut self, target: TabTarget) {
        if self.active_editor_target == Some(target) {
            return;
        }
        let replacement = Editor::empty(self.next_revision());
        if let Some(old_target) = self.active_editor_target.take() {
            let old = std::mem::replace(&mut self.active_editor, replacement);
            self.editors.insert(old_target, old);
        } else {
            self.active_editor = replacement;
        }
        let revision = self.next_revision();
        let next = self
            .editors
            .remove(&target)
            .unwrap_or_else(|| match target {
                TabTarget::Doc(id) => Editor::from_source(
                    self.doc_by_id(id)
                        .map(|doc| doc.content.as_str())
                        .unwrap_or(""),
                    revision,
                ),
                TabTarget::Journals | TabTarget::Calendar => Editor::empty(revision),
            });
        self.active_editor = next;
        self.active_editor_target = Some(target);
    }

    /// Clear transient interaction state that must not leak across tab switches.
    fn close_transient_ui(&mut self) {
        self.close_selection_toolbar();
        self.close_block_menu();
        self.close_code_language_menu();
        self.close_slash_menu();
        self.close_canvas_context_menu();
        self.active_editor.clear_transient();
        self.scroll_drag = None;
        self.block_drag = None;
    }

    fn activate_tab_position(&mut self, tab_index: usize, flush_current: bool) {
        let Some(target) = self.tabs.get(tab_index).copied() else {
            return;
        };
        if flush_current {
            self.save_current_doc();
        }
        self.close_transient_ui();
        self.switch_editor(target);
        self.active_tab = tab_index;
        match target {
            TabTarget::Doc(id) => {
                self.active_doc_key = id.0 as usize;
                let recent_path = self
                    .doc_by_id(id)
                    .and_then(|doc| doc.path.as_deref())
                    .and_then(|path| path.strip_prefix(&self.vault_root).ok())
                    .map(Path::to_path_buf);
                if let Some(path) = recent_path {
                    self.note_recent_path(&path);
                }
            }
            TabTarget::Journals => {
                self.active_doc_key = VIRTUAL_DOC_KEY_BASE + 1;
                self.load_journals();
            }
            TabTarget::Calendar => {
                self.active_doc_key = VIRTUAL_DOC_KEY_BASE + 2;
            }
        }
    }

    /// Drop editor states for tabs that no longer exist.
    fn prune_editors(&mut self) {
        self.editors.retain(|target, _| self.tabs.contains(target));
    }

    /// Enforce one global undo/redo byte budget across the active editor and all stashed editors.
    pub fn enforce_undo_budget(&mut self) {
        let targets: Vec<TabTarget> = self.editors.keys().copied().collect();
        for redo in [false, true] {
            loop {
                let mut total = self.active_editor.history_bytes(redo);
                let mut largest: Option<(Option<TabTarget>, usize)> = None;
                for target in &targets {
                    let Some(editor) = self.editors.get(target) else {
                        continue;
                    };
                    total += editor.history_bytes(redo);
                    let bytes = editor.history_bytes(redo);
                    if editor.history_len(redo) > 1 && largest.is_none_or(|(_, best)| bytes > best)
                    {
                        largest = Some((Some(*target), bytes));
                    }
                }
                if self.active_editor.history_len(redo) > 1
                    && largest.is_none_or(|(_, best)| self.active_editor.history_bytes(redo) > best)
                {
                    largest = Some((None, self.active_editor.history_bytes(redo)));
                }
                if total <= UNDO_MEMORY_BUDGET || largest.is_none() {
                    break;
                }
                match largest.unwrap().0 {
                    None => {
                        if redo {
                            self.active_editor.drop_oldest_redo();
                        } else {
                            self.active_editor.drop_oldest_undo();
                        }
                    }
                    Some(target) => {
                        if let Some(editor) = self.editor_for_tab_mut(target) {
                            if redo {
                                editor.drop_oldest_redo();
                            } else {
                                editor.drop_oldest_undo();
                            }
                        }
                    }
                }
            }
        }
    }

    /// Disk path corresponding to the given tab; virtual tabs and unsaved documents have no path.
    pub fn tab_doc_path(&self, tab_index: usize) -> Option<&Path> {
        match self.tabs.get(tab_index)? {
            TabTarget::Doc(id) => self.doc_by_id(*id).and_then(|doc| doc.path.as_deref()),
            TabTarget::Journals | TabTarget::Calendar => None,
        }
    }

    pub fn close_tab(&mut self, tab_index: usize) {
        if tab_index >= self.tabs.len() || self.tabs.len() <= 1 {
            return;
        }
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.save_current_doc();
        let active_target = self.active_tab_target();
        self.tabs.remove(tab_index);
        self.active_tab = active_target
            .and_then(|target| self.tabs.iter().position(|item| *item == target))
            .unwrap_or(0);
        self.prune_editors();
        self.load_active_tab();
    }

    /// Close all tabs; the active area keeps the last loaded document content and can be reopened from the sidebar later.
    pub fn close_all_tabs(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        self.tab_menu = None;
        self.tab_context_menu = None;
        self.save_current_doc();
        self.tabs.clear();
        self.active_tab = 0;
        self.active_editor_target = None;
        self.editors.clear();
    }

    /// Close all tabs except the target.
    pub fn close_other_tabs(&mut self, tab_index: usize) {
        self.retain_tabs(tab_index, |index, _| index == tab_index);
    }

    /// Close all tabs to the right of the target.
    pub fn close_tabs_to_right(&mut self, tab_index: usize) {
        self.retain_tabs(tab_index, |index, _| index <= tab_index);
    }

    /// Close all tabs to the left of the target.
    pub fn close_tabs_to_left(&mut self, tab_index: usize) {
        self.retain_tabs(tab_index, |index, _| index >= tab_index);
    }

    /// Keep tabs by an index predicate, leaving the active tab active if it remains open.
    fn retain_tabs(&mut self, tab_index: usize, keep: impl Fn(usize, usize) -> bool) {
        if tab_index >= self.tabs.len() {
            return;
        }
        let tab_count = self.tabs.len();
        let kept: Vec<TabTarget> = self
            .tabs
            .iter()
            .copied()
            .enumerate()
            .filter(|(index, _)| keep(*index, tab_count))
            .map(|(_, target)| target)
            .collect();
        self.tab_menu = None;
        self.tab_context_menu = None;
        if kept.len() == tab_count {
            return;
        }
        self.save_current_doc();
        let active_target = self.active_tab_target();
        self.tabs = kept;
        self.active_tab = active_target
            .and_then(|target| self.tabs.iter().position(|item| *item == target))
            .unwrap_or(0);
        self.prune_editors();
        self.load_active_tab();
    }

    /// Install the editor owned by the current active tab after tab removal.
    fn load_active_tab(&mut self) {
        if self.tabs.is_empty() {
            self.active_tab = 0;
            return;
        }
        self.active_tab = self.active_tab.min(self.tabs.len() - 1);
        self.activate_tab_position(self.active_tab, false);
    }

    pub fn active_title(&self) -> &str {
        if self.is_journals_active() {
            return "Journals";
        }
        if self.is_calendar_active() {
            return "Calendar";
        }
        self.active_doc()
            .map(|doc| doc.title.as_str())
            .unwrap_or("Untitled")
    }

    /// Ordered byte range of the chat input-box selection.
    pub fn chat_selection_range(&self) -> Option<(usize, usize)> {
        self.chat_input.selection_range()
    }

    /// Shared text input registered under `id`, used by overlay dialogs and inline editing.
    pub fn input(&self, id: WidgetId) -> Option<&TextInput> {
        match id {
            ids::SEARCH_INPUT => Some(&self.search.input),
            ids::SETTINGS_SEARCH_INPUT => Some(&self.settings.input),
            ids::SETTINGS_LLM_BASE_URL => Some(&self.settings.llm_base_url),
            ids::SETTINGS_LLM_API_KEY => Some(&self.settings.llm_api_key),
            ids::SETTINGS_LLM_MODEL => Some(&self.settings.llm_model),
            ids::EMOJI_SEARCH_INPUT => Some(&self.emoji_picker.input),
            ids::CHAT_HISTORY_SEARCH_INPUT => Some(&self.chat_history.input),
            ids::LINK_DIALOG_LABEL_INPUT => self.link_edit.as_ref().map(|edit| &edit.label),
            ids::LINK_DIALOG_DESTINATION_INPUT => {
                self.link_edit.as_ref().map(|edit| &edit.destination)
            }
            ids::TREE_EDIT => self.tree_edit.as_ref().map(|edit| &edit.input),
            _ => None,
        }
    }

    /// Mutable access to the shared text input registered under `id`.
    pub fn input_mut(&mut self, id: WidgetId) -> Option<&mut TextInput> {
        match id {
            ids::SEARCH_INPUT => Some(&mut self.search.input),
            ids::SETTINGS_SEARCH_INPUT => Some(&mut self.settings.input),
            ids::SETTINGS_LLM_BASE_URL => Some(&mut self.settings.llm_base_url),
            ids::SETTINGS_LLM_API_KEY => Some(&mut self.settings.llm_api_key),
            ids::SETTINGS_LLM_MODEL => Some(&mut self.settings.llm_model),
            ids::EMOJI_SEARCH_INPUT => Some(&mut self.emoji_picker.input),
            ids::CHAT_HISTORY_SEARCH_INPUT => Some(&mut self.chat_history.input),
            ids::LINK_DIALOG_LABEL_INPUT => self.link_edit.as_mut().map(|edit| &mut edit.label),
            ids::LINK_DIALOG_DESTINATION_INPUT => {
                self.link_edit.as_mut().map(|edit| &mut edit.destination)
            }
            ids::TREE_EDIT => self.tree_edit.as_mut().map(|edit| &mut edit.input),
            _ => None,
        }
    }

    /// Place the chat input-box caret at a byte offset.
    pub fn set_chat_cursor(&mut self, offset: usize, extend: bool) {
        self.chat_input.set_cursor(offset, extend);
        if !extend {
            self.close_selection_toolbar();
        }
    }

    /// Text actually drawn in the input box: pre-edit content is inserted at the caret position.
    pub fn chat_display_text(&self) -> String {
        self.chat_input.layout.with(|layout| {
            if layout.visible.is_empty() && !self.chat_input.displayed_text().is_empty() {
                self.chat_input.displayed_text()
            } else {
                layout.visible.clone()
            }
        })
    }

    /// Map an input-box byte offset to an offset in the displayed text.
    pub fn chat_input_to_display_offset(&self, offset: usize) -> usize {
        self.chat_input.text_offset_to_display(offset)
    }

    /// Map a displayed-text offset back to an input-box byte offset; if it falls inside the pre-edit range, use the caret position.
    pub fn chat_display_to_input_offset(&self, offset: usize) -> usize {
        self.chat_input.layout.with(|layout| {
            if layout.offsets.is_empty() {
                self.chat_input.display_offset_to_text(offset)
            } else {
                layout.committed_at(offset)
            }
        })
    }

    /// Wrap the input-box text using the width filled in during drawing and return each line's byte range.
    pub fn chat_input_line_ranges(&self) -> Vec<(usize, usize)> {
        self.chat_input.layout.with(|layout| {
            if !layout.lines.is_empty() {
                return layout.lines.clone();
            }
            let display = self.chat_input.displayed_text();
            text_layout::wrap_ranges(&display, 1_000_000.0, CHAT_TEXT_FONT_SIZE)
        })
    }

    /// Width used when drawing the displayed-text prefix; falls back to an estimated width before drawing.
    pub fn chat_input_prefix_width(&self, offset: usize) -> f32 {
        self.chat_input.layout.with(|layout| {
            if let Some(width) = layout
                .advances
                .get(offset.min(layout.advances.len().saturating_sub(1)))
            {
                return *width;
            }
            let display = self.chat_input.displayed_text();
            text_layout::approx_text_width(
                &display[..offset.min(display.len())],
                CHAT_TEXT_FONT_SIZE,
            )
        })
    }

    /// Vertical scroll of the chat input box's wrapped content.
    pub fn chat_input_scroll_y(&self) -> i32 {
        self.chat_input.layout.with(|layout| layout.scroll_y)
    }

    /// Directly select a byte range in the chat input box.
    pub fn select_chat_range(&mut self, start: usize, end: usize) {
        self.chat_input.select_range(start, end);
    }

    /// Currently effective selection in a chat reply body.
    pub fn chat_message_selection(&self) -> Option<ChatMessageSelection> {
        self.chat_message_selection
    }

    /// Length of the body text registered for the given message during drawing.
    pub fn chat_message_text_len(&self, message: usize) -> usize {
        self.chat_message_bodies
            .borrow()
            .get(message)
            .and_then(|body| body.as_ref())
            .map(|body| body.text.len())
            .unwrap_or(0)
    }

    /// Plain text of the currently selected reply body, used for copying and the context menu.
    pub fn selected_chat_message_text(&self) -> Option<String> {
        let selection = self.chat_message_selection?;
        let bodies = self.chat_message_bodies.borrow();
        let body = bodies.get(selection.message)?.as_ref()?;
        let (start, end) = selection.range();
        let start = start.min(body.text.len());
        let end = end.min(body.text.len()).max(start);
        Some(body.text[start..end].to_owned())
    }

    /// Place the caret in a chat reply body; when `extend` is true, keep the selection anchor.
    pub fn set_chat_message_cursor(&mut self, message: usize, offset: usize, extend: bool) {
        let bodies = self.chat_message_bodies.borrow();
        let text = bodies
            .get(message)
            .and_then(|body| body.as_ref())
            .map(|body| body.text.as_str())
            .unwrap_or("");
        let offset = clamp_char_boundary(text, offset).min(text.len());
        drop(bodies);
        if extend {
            let anchor = self
                .chat_message_selection
                .filter(|selection| selection.message == message)
                .map(|selection| selection.anchor)
                .unwrap_or_else(|| {
                    if self.chat_message_cursor.0 == message {
                        self.chat_message_cursor.1
                    } else {
                        offset
                    }
                });
            self.chat_message_selection = Some(ChatMessageSelection {
                message,
                anchor,
                head: offset,
            });
        } else {
            self.chat_message_selection = None;
            self.close_selection_toolbar();
        }
        self.chat_message_cursor = (message, offset);
    }

    /// Directly select a byte range in a chat reply body.
    pub fn select_chat_message_range(&mut self, message: usize, start: usize, end: usize) {
        let bodies = self.chat_message_bodies.borrow();
        let text = bodies
            .get(message)
            .and_then(|body| body.as_ref())
            .map(|body| body.text.as_str())
            .unwrap_or("");
        let start = clamp_char_boundary(text, start).min(text.len());
        let end = clamp_char_boundary(text, end.max(start))
            .min(text.len())
            .max(start);
        drop(bodies);
        self.chat_message_selection = Some(ChatMessageSelection {
            message,
            anchor: start,
            head: end,
        });
        self.chat_message_cursor = (message, end);
    }

    /// Move the selection's active end to a new byte offset during a drag.
    pub fn extend_selection_to(&mut self, offset: usize) {
        match self.active_editor.text_pointer.dragging() {
            Some(TextTarget::Chat) => self.set_chat_cursor(offset, true),
            Some(TextTarget::ChatMessage(message)) => {
                self.set_chat_message_cursor(message, offset, true)
            }
            Some(TextTarget::Input(id)) => {
                if let Some(input) = self.input_mut(id) {
                    input.set_cursor(offset, true);
                }
            }
            _ => self.set_document_cursor(offset, true),
        }
    }

    /// Word range containing the click position in the chat input box.
    pub fn chat_word_range_at(&self, offset: usize) -> (usize, usize) {
        self.chat_input.word_range_at(offset)
    }

    /// Word range containing the click position in a chat reply body.
    pub fn chat_message_word_range_at(&self, message: usize, offset: usize) -> (usize, usize) {
        let bodies = self.chat_message_bodies.borrow();
        let text = bodies
            .get(message)
            .and_then(|body| body.as_ref())
            .map(|body| body.text.as_str())
            .unwrap_or("");
        word_range_in(text, offset)
    }

    /// Ctrl+Backspace / Ctrl+Delete: delete one word before or after the caret.
    pub fn delete_word(&mut self, forward: bool) {
        let source = self.source_text();
        let (start, end) = self.selection_range().unwrap_or_else(|| {
            let offset = self.document_offset();
            if forward {
                (offset, next_word_offset(&source, offset))
            } else {
                (prev_word_offset(&source, offset), offset)
            }
        });
        if start < end {
            self.replace_document_range(start, end, "");
        }
    }

    pub fn chat_move_cursor_document(&mut self, to_end: bool) {
        self.chat_input
            .move_cursor_document(to_end, self.modifiers.shift);
    }

    pub fn chat_move_cursor_word(&mut self, delta: i32) {
        self.chat_input
            .move_cursor_word(delta, self.modifiers.shift);
    }

    pub fn chat_delete_word(&mut self, forward: bool) {
        ChatInputAdapter(self).delete_word(forward);
    }

    /// Replace a byte range in the chat input box and place the caret after the inserted text.
    fn replace_chat_range(&mut self, start: usize, end: usize, replacement: &str) {
        let start = clamp_char_boundary(&self.chat_input.text, start);
        let end = clamp_char_boundary(&self.chat_input.text, end.max(start));
        let previous = self.chat_input.clone();
        self.chat_undo_stack.push(previous);
        if self.chat_undo_stack.len() > 100 {
            self.chat_undo_stack.remove(0);
        }
        self.chat_redo_stack.clear();
        self.last_undo_target = Some(UndoTarget::Chat);
        self.chat_input.replace_range(start, end, replacement);
    }

    pub fn chat_insert_text(&mut self, text: &str) {
        ChatInputAdapter(self).insert_text(text);
    }

    pub fn chat_backspace(&mut self) {
        ChatInputAdapter(self).backspace();
    }

    pub fn chat_delete_forward(&mut self) {
        ChatInputAdapter(self).delete_forward();
    }

    /// Move the chat input-box caret by characters, expanding the selection when Shift is held.
    pub fn chat_move_cursor(&mut self, delta: i32) {
        self.chat_input.move_cursor(delta, self.modifiers.shift);
    }

    /// Move the caret up or down by visual line, using the shared measured wrap layout.
    pub fn chat_move_cursor_vertical(&mut self, delta: i32) {
        self.chat_input
            .move_cursor_vertical(delta, self.modifiers.shift);
    }

    /// Home/End move to the start or end of the current visual line.
    pub fn chat_move_cursor_line_edge(&mut self, end: bool) {
        self.chat_input
            .move_cursor_line_edge(end, self.modifiers.shift);
    }

    /// Adjust the vertical scroll of the input box's wrapped content.
    pub fn scroll_chat_input(&self, delta_px: i32, max_scroll: i32) {
        let mut layout = self.chat_input.layout.get();
        layout.scroll_y = (layout.scroll_y + delta_px).clamp(0, max_scroll.max(0));
        self.chat_input.layout.set(layout);
    }

    pub fn chat_select_all(&mut self) {
        self.chat_input.select_all();
    }

    pub fn set_chat_preedit(&mut self, text: String) {
        self.chat_input.set_preedit(text);
    }

    pub fn commit_chat_preedit(&mut self, text: &str) {
        self.chat_input.commit_preedit(text);
    }

    /// Submit chat input: insert the user message and a Pending assistant message, returning the question text for the background Agent.
    pub fn send_chat(&mut self) -> Option<String> {
        let input = std::mem::take(&mut self.chat_input.text);
        self.chat_input.clear();
        if input.trim().is_empty() {
            self.chat_input.set_text(input);
            return None;
        }
        let question = input.trim().to_owned();
        self.chat_message_selection = None;
        self.chat_message_bodies.borrow_mut().clear();
        self.chat_messages.push(ChatMessage {
            role: ChatRole::User,
            text: input,
            state: ChatMessageState::Done,
            tool_log: Vec::new(),
        });
        self.chat_messages.push(ChatMessage {
            role: ChatRole::Assistant,
            text: String::new(),
            state: ChatMessageState::Pending,
            tool_log: Vec::new(),
        });
        self.chat_scroll_y = self.max_chat_scroll();
        Some(question)
    }

    /// Fill the most recent Pending assistant message with the background Agent's result.
    pub fn complete_chat(&mut self, text: String, tool_log: Vec<String>, failed: bool) {
        self.chat_message_selection = None;
        if let Some(message) = self.chat_messages.iter_mut().rev().find(|message| {
            message.role == ChatRole::Assistant && message.state == ChatMessageState::Pending
        }) {
            message.text = text;
            message.tool_log = tool_log;
            message.state = if failed {
                ChatMessageState::Failed
            } else {
                ChatMessageState::Done
            };
        }
        self.chat_scroll_y = self.max_chat_scroll();
    }

    /// Append a streaming text delta to the most recent Pending assistant message.
    pub fn append_chat_delta(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        if let Some(message) = self.chat_messages.iter_mut().rev().find(|message| {
            message.role == ChatRole::Assistant && message.state == ChatMessageState::Pending
        }) {
            message.text.push_str(text);
            return true;
        }
        false
    }

    /// Append a tool-execution summary delta to the most recent Pending assistant message.
    pub fn append_chat_tool(&mut self, summary: String) -> bool {
        if let Some(message) = self.chat_messages.iter_mut().rev().find(|message| {
            message.role == ChatRole::Assistant && message.state == ChatMessageState::Pending
        }) {
            message.tool_log.push(summary);
            return true;
        }
        false
    }

    /// Scroll the message list to the bottom after streaming content grows.
    pub fn scroll_chat_to_bottom(&mut self) {
        self.chat_scroll_y = self.max_chat_scroll();
    }

    /// Start a new session: clear messages and scroll position, keeping the current working mode.
    pub fn clear_chat(&mut self) {
        self.chat_messages.clear();
        self.chat_message_selection = None;
        self.chat_message_cursor = (0, 0);
        self.chat_message_bodies.borrow_mut().clear();
        self.chat_scroll_y = 0;
        self.chat_input.layout.set_scroll_y(0);
    }

    /// Sync the current messages into a history entry; do not update the time when content is unchanged, avoiding pointless disk writes.
    pub fn sync_chat_history(&mut self) {
        if self.chat_messages.is_empty() {
            return;
        }
        let title = ChatHistoryEntry::title_from(&self.chat_messages);
        if let Some(id) = self.chat_history.active_id.clone() {
            if let Some(position) = self
                .chat_history
                .entries
                .iter()
                .position(|entry| entry.id == id)
            {
                if self.chat_history.entries[position].messages == self.chat_messages {
                    return;
                }
                let mut entry = self.chat_history.entries.remove(position);
                entry.messages = self.chat_messages.clone();
                entry.title = title;
                entry.updated_at = chat_unix_seconds();
                // Second-resolution timestamps can be equal; moving the entry straight to the front guarantees the most recently used session is first.
                self.chat_history.entries.insert(0, entry);
                return;
            }
        }
        let id = ChatHistoryEntry::new_id(&self.chat_history.entries);
        self.chat_history.active_id = Some(id.clone());
        self.chat_history.entries.insert(
            0,
            ChatHistoryEntry {
                id,
                title,
                updated_at: chat_unix_seconds(),
                messages: self.chat_messages.clone(),
            },
        );
        self.chat_history.entries.truncate(MAX_CHAT_HISTORY);
        if !self
            .chat_history
            .entries
            .iter()
            .any(|entry| Some(entry.id.as_str()) == self.chat_history.active_id.as_deref())
        {
            self.chat_history.active_id = None;
        }
    }

    /// Open the history panel, archiving the current session first.
    pub fn show_chat_history(&mut self) {
        self.sync_chat_history();
        self.close_chat_mode_menu();
        self.chat_history.open();
    }

    pub fn close_chat_history(&mut self) {
        self.chat_history.close();
    }

    /// Create a new session: archive the current one, then clear messages and input.
    pub fn start_new_chat(&mut self) {
        self.sync_chat_history();
        // After archiving, detach from the old entry so the next message creates a new session instead of overwriting the old one.
        self.chat_history.active_id = None;
        self.clear_chat();
        self.chat_input.clear();
    }

    /// Switch to the given history session; return whether the entry was found.
    pub fn switch_chat_history(&mut self, index: usize) -> bool {
        // Remember the target entry first: sync may reorder the list by update time when resuming an old session.
        let Some(id) = self
            .chat_history
            .entries
            .get(index)
            .map(|entry| entry.id.clone())
        else {
            return false;
        };
        self.sync_chat_history();
        let Some(entry) = self
            .chat_history
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
        else {
            return false;
        };
        self.chat_messages = entry.messages;
        self.chat_history.active_id = Some(entry.id);
        self.chat_history.close();
        self.chat_message_selection = None;
        self.chat_message_cursor = (0, 0);
        self.chat_message_bodies.borrow_mut().clear();
        self.chat_scroll_y = 0;
        self.chat_content_height.set(0);
        self.chat_input.clear();
        true
    }

    /// Delete the given history session; if it is the current one, also clear the editing area.
    pub fn delete_chat_history(&mut self, index: usize) {
        let Some(entry) = self.chat_history.entries.get(index) else {
            return;
        };
        let id = entry.id.clone();
        let was_active = self.chat_history.active_id.as_deref() == Some(id.as_str());
        self.chat_history.entries.retain(|item| item.id != id);
        if was_active {
            self.chat_history.active_id = None;
            self.clear_chat();
        }
    }

    /// Restore persisted history and load the session that was in progress.
    pub fn restore_chat_history(&mut self, history: ChatHistoryState) {
        let active = history.active_id.clone();
        self.chat_history = history;
        self.chat_history.close();
        let messages = active
            .as_deref()
            .and_then(|id| {
                self.chat_history
                    .entries
                    .iter()
                    .find(|entry| entry.id == id)
            })
            .map(|entry| entry.messages.clone())
            .unwrap_or_default();
        self.chat_messages = messages;
        self.chat_scroll_y = 0;
    }

    /// Switch the chat working mode.
    pub fn set_chat_mode(&mut self, mode: ChatMode) {
        self.chat_mode = mode;
        self.close_chat_mode_menu();
    }

    pub fn toggle_chat_mode(&mut self) {
        self.close_chat_mode_menu();
        self.chat_mode = match self.chat_mode {
            ChatMode::Qa => ChatMode::Agent,
            ChatMode::Agent => ChatMode::Qa,
        };
    }

    pub fn scroll_chat(&mut self, delta_lines: f32) {
        let pixels = (delta_lines * 16.0).round() as i32;
        self.chat_scroll_y = (self.chat_scroll_y + pixels).clamp(0, self.max_chat_scroll());
    }

    pub fn max_chat_scroll(&self) -> i32 {
        // Share wrapping and line height with pl_ui::chat's drawing logic so an underestimate cannot leave trailing messages unscrollable.
        let text_width =
            (self.effective_chat_width() - PANEL_INSET - CHAT_TEXT_WIDTH_INSET).max(1) as f32;
        let estimated: i32 = self
            .chat_messages
            .iter()
            .map(|message| {
                let line_count = if message.text.trim().is_empty() {
                    if message.state == ChatMessageState::Pending {
                        1
                    } else {
                        0
                    }
                } else {
                    text_layout::wrap_text(&message.text, text_width, CHAT_TEXT_FONT_SIZE).len()
                };
                let tool_rows = text_layout::chat_tool_lines(&message.tool_log, text_width).len();
                let tool_rows = if tool_rows > 0 {
                    if self.chat_tools_expanded {
                        tool_rows + 1
                    } else {
                        1
                    }
                } else {
                    0
                };
                line_count as i32 * CHAT_MESSAGE_LINE_HEIGHT
                    + tool_rows as i32 * CHAT_TOOL_LINE_HEIGHT
                    + if message.state == ChatMessageState::Failed {
                        CHAT_STATUS_LINE_HEIGHT
                    } else {
                        0
                    }
                    + CHAT_BUBBLE_PADDING
                    + CHAT_MESSAGE_GAP
            })
            .sum();
        let list_height = (self.canvas_height()
            - PANEL_INSET * 2
            - CHAT_LIST_HEADER_HEIGHT
            - CHAT_LIST_BOTTOM_GAP
            - CHAT_INPUT_BOTTOM_GAP
            - CHAT_INPUT_RESIZE_MARGIN
            - self.chat_input_height)
            .max(1);
        // Prefer the real Markdown layout height filled in by the rendering stage; fall back to the estimate when not yet laid out.
        let content_height = match self.chat_content_height.get() {
            value if value > 0 => value,
            _ => estimated + 16,
        };
        (content_height - list_height).max(0)
    }

    /// Switch the right-column page; clicking the current page again leaves it unchanged.
    pub fn set_side_panel_page(&mut self, page: SidePanelPage) {
        self.side_panel_page = page;
    }

    /// Scroll the Related list by pixels.
    pub fn scroll_related(&mut self, delta_pixels: i32) {
        let max = self.max_related_scroll();
        self.related_scroll_y = (self.related_scroll_y + delta_pixels).clamp(0, max);
    }

    /// Estimated maximum scroll offset of the Related page; list height matches `pl_ui::chat`'s content area.
    pub fn max_related_scroll(&self) -> i32 {
        let info = self.current_doc_info();
        let canvas_card = if self.mode == ViewMode::Canvas {
            CANVAS_PROPERTIES_CARD_HEIGHT + 8
        } else {
            0
        };
        let content_height = canvas_card
            + related_group_card_height(info.backlinks.len(), self.related_backlinks_expanded)
            + related_group_card_height(info.outlinks.len(), self.related_outlinks_expanded)
            + related_group_card_height_with_row(
                info.outline.len(),
                self.related_outline_expanded,
                RELATED_OUTLINE_ROW_HEIGHT,
            )
            + related_group_card_height_with_row(
                info.tasks.len(),
                self.related_tasks_expanded,
                RELATED_OUTLINE_ROW_HEIGHT,
            )
            + 24;
        (content_height + 12 - 420).max(0)
    }

    /// Cache key for the current view's derived Related-page data.
    fn derived_key(&self) -> DerivedKey {
        DerivedKey {
            docs_revision: self.docs_revision,
            content_revision: self.active_editor.content_revision,
            details_revision: self.active_editor.details_revision,
            active_tab: self.active_tab_target(),
            active_doc_key: self.active_doc_key,
            journals_revision: self.journals.as_ref().map_or(0, |state| state.revision),
            calendar_selected: self.calendar.selected,
            day: (unix_seconds() / 86_400) as i64,
        }
    }

    /// Information needed by the Related page, all taken from the current document and notes in the vault that point to it.
    pub fn current_doc_info(&self) -> CurrentDocInfo {
        let key = self.derived_key();
        if let Some(cached) = self.derived_cache.borrow().as_ref() {
            if cached.key == key {
                return cached.info.clone();
            }
        }
        let info = self.compute_current_doc_info();
        let related = self.compute_related_items();
        *self.derived_cache.borrow_mut() = Some(DerivedCacheEntry {
            key,
            info: info.clone(),
            related,
        });
        info
    }

    fn compute_current_doc_info(&self) -> CurrentDocInfo {
        let source = self.source_text();
        let (outline, tasks) = if self.is_journals_active() {
            self.journal_range_details()
        } else if self.is_calendar_active() {
            (Vec::new(), self.calendar_day_tasks())
        } else {
            related_details(&source)
        };
        let title = self.active_title().to_lowercase();
        let targets = linked_titles(&source);
        let outlinks = targets
            .into_iter()
            .filter_map(|target| {
                let lower = target.to_lowercase();
                self.docs
                    .iter()
                    .find(|doc| doc.title.to_lowercase() == lower && lower != title)
                    .map(|doc| doc.title.clone())
            })
            .take(MAX_RELATED_DETAIL_ROWS)
            .collect();
        let mut backlinks = Vec::new();
        for doc in &self.docs {
            if doc.title.to_lowercase() == title {
                continue;
            }
            if linked_titles(&doc.content)
                .iter()
                .any(|target| target.to_lowercase() == title)
            {
                backlinks.push(doc.title.clone());
            }
            if backlinks.len() >= MAX_RELATED_DETAIL_ROWS {
                break;
            }
        }
        CurrentDocInfo {
            backlinks,
            outlinks,
            outline,
            tasks,
        }
    }

    /// OUTLINE/TASKS on the Journals page: date headings and tasks come from the original coverage window plus all loaded dates.
    /// The loaded window grows downward while scrolling; dates are recollected each time, so newly loaded dates appear immediately.
    fn journal_range_details(&self) -> (Vec<RelatedOutlineItem>, Vec<RelatedTaskItem>) {
        let today = journals::today();
        let mut dates: Vec<JournalDate> = (0..=JOURNAL_RELATED_FUTURE_DAYS
            + JOURNAL_RELATED_PAST_DAYS)
            .map(|index| today.add_days(JOURNAL_RELATED_FUTURE_DAYS - index))
            .collect();
        if let Some(journals) = self.journals.as_ref() {
            dates.extend(journals.days.iter().map(|day| day.date));
        }
        dates.sort_unstable_by(|a, b| b.ordinal().cmp(&a.ordinal()));
        dates.dedup();

        let mut outline = Vec::new();
        let mut tasks = Vec::new();
        for date in dates {
            let Some(body) = self.journal_body(date) else {
                continue;
            };
            outline.push(RelatedOutlineItem {
                title: format!("{} {}", date.label(), date.weekday()),
                level: 1,
                source: 0,
                date: Some(date),
            });
            for mut task in related_details(&body).1 {
                task.date = Some(date);
                tasks.push(task);
            }
        }
        (outline, tasks)
    }

    /// TASKS on the Calendar page: tasks from the journal of the currently selected date; OUTLINE shows nothing.
    fn calendar_day_tasks(&self) -> Vec<RelatedTaskItem> {
        let date = JournalDate::from(self.calendar().selected);
        let Some(body) = self.journal_body(date) else {
            return Vec::new();
        };
        let mut tasks = related_details(&body).1;
        for task in &mut tasks {
            task.date = Some(date);
        }
        tasks
    }

    /// Get the journal body for a date: use the current source for the active date, then loaded state, then fall back to disk.
    fn journal_body(&self, date: JournalDate) -> Option<String> {
        if let Some(journals) = self.journals.as_ref() {
            if self.is_journals_active()
                && journals.active_day().is_some_and(|day| day.date == date)
            {
                return Some(self.source_text());
            }
            if let Some(day) = journals.days.iter().find(|day| day.date == date) {
                return Some(day.body.text.clone());
            }
        }
        journals::body_for(&self.vault_root, date)
    }

    /// Source offset corresponding to an OUTLINE row index: heading rows first, then task rows.
    pub fn related_detail_target(&self, index: usize) -> Option<usize> {
        let info = self.current_doc_info();
        if let Some(entry) = info.outline.get(index) {
            if let Some(date) = entry.date {
                let active = self.journals().and_then(|state| state.active_day())?;
                if date != active.date {
                    return None;
                }
            }
            return Some(entry.source);
        }
        let task = info.tasks.get(index - info.outline.len())?;
        if let Some(date) = task.date {
            let active = self.journals().and_then(|state| state.active_day())?;
            if date != active.date {
                return None;
            }
        }
        Some(task.source)
    }

    /// Jump target of a Related entry: `Some(date)` means a Journals date heading or task and requires switching to that date.
    pub fn related_detail_jump(&self, index: usize) -> Option<(Option<JournalDate>, usize)> {
        let info = self.current_doc_info();
        if let Some(entry) = info.outline.get(index) {
            return Some((entry.date, entry.source));
        }
        let task = info.tasks.get(index - info.outline.len())?;
        Some((task.date, task.source))
    }

    /// Content related to the current active document, sorted by relevance of heading and body keywords, excluding the current document.
    pub fn related_items(&self) -> Vec<RelatedItem> {
        let key = self.derived_key();
        if let Some(cached) = self.derived_cache.borrow().as_ref() {
            if cached.key == key {
                return cached.related.clone();
            }
        }
        let info = self.compute_current_doc_info();
        let related = self.compute_related_items();
        *self.derived_cache.borrow_mut() = Some(DerivedCacheEntry {
            key,
            info,
            related: related.clone(),
        });
        related
    }

    fn compute_related_items(&self) -> Vec<RelatedItem> {
        let title = self.active_title().to_owned();
        let source = self.source_text();
        let title_lower = title.to_lowercase();
        let terms = related_terms(&title_lower, &source.to_lowercase());
        let current_doc = self.active_doc_id();

        let mut items: Vec<RelatedItem> = self
            .docs
            .iter()
            .filter(|doc| Some(doc.id) != current_doc)
            .filter_map(|doc| {
                let doc_lower = doc.content.to_lowercase();
                let title_lower = doc.title.to_lowercase();
                let mut score = 0usize;
                let mut reason = String::new();
                if !title.is_empty()
                    && (title_lower.contains(&title)
                        || title
                            .split_whitespace()
                            .any(|word| word.len() >= 3 && title_lower.contains(word)))
                {
                    score += 8;
                    reason = "Same topic".to_owned();
                }
                let mut matched: Vec<&str> = terms
                    .iter()
                    .map(String::as_str)
                    .filter(|term| doc_lower.contains(term))
                    .collect();
                matched.sort_unstable();
                matched.dedup();
                if !matched.is_empty() {
                    let bonus = matched.len().min(4);
                    score += bonus * 3;
                    if reason.is_empty() {
                        reason = format!("Shared terms: {}", matched.join(", "));
                    }
                }
                if score == 0 {
                    return None;
                }
                Some(RelatedItem {
                    doc_id: doc.id,
                    title: doc.title.clone(),
                    excerpt: related_excerpt(&doc.content, matched.first().copied()),
                    reason,
                    score,
                })
            })
            .collect();
        items.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.doc_id.cmp(&b.doc_id)));
        items.truncate(MAX_RELATED_ITEMS);
        items
    }

    /// Project the active editor's source into the in-memory document identified by `DocId`.
    pub fn project_current_doc(&mut self) {
        let Some(id) = self.active_doc_id() else {
            return;
        };
        let content = self.active_editor.source_text();
        if let Some(doc) = self.doc_mut_by_id(id) {
            if doc.content != content {
                doc.content = content;
                self.bump_docs_revision();
            }
        }
    }

    /// Write the active document to its disk path, regardless of the auto-save setting.
    pub fn write_current_doc_to_disk(&self) -> bool {
        let Some(path) = self.active_doc_path() else {
            return false;
        };
        std::fs::write(path, self.active_editor.source_text()).is_ok()
    }

    /// Project the active editor into memory; when auto-save is enabled, write to disk synchronously.
    pub fn save_current_doc(&mut self) {
        self.project_current_doc();
        if self.settings.values.auto_save {
            self.write_current_doc_to_disk();
        }
    }

    /// Whether undoable/redoable operations exist, used to gray out context-menu entries.
    pub fn can_undo(&self) -> bool {
        self.active_editor.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.active_editor.can_redo()
    }

    /// Query whether the given `<details>` is collapsed.
    pub fn is_details_collapsed(&self, offset: usize) -> bool {
        self.active_editor.is_details_collapsed(offset)
    }

    /// Toggle the expanded state of a `<details>` and invalidate the layout cache.
    pub fn toggle_details(&mut self, offset: usize) {
        self.editor_mut().toggle_details(offset)
    }

    fn sync_cursors(&mut self, from: EditorPane, to: EditorPane) {
        self.editor_mut().sync_cursors(from, to)
    }

    /// Full Markdown source of the current document.
    pub fn source_text(&self) -> String {
        self.active_editor.source_text()
    }

    /// Line and character column corresponding to a source byte offset.
    pub fn line_col_from_byte(&self, offset: usize) -> (usize, usize) {
        self.active_editor.line_col_from_byte(offset)
    }

    /// Source byte offset corresponding to a line and character column.
    pub fn byte_from_line_col(&self, line: usize, col: usize) -> usize {
        self.active_editor.byte_from_line_col(line, col)
    }

    pub fn line_char_len(&self, line: usize) -> usize {
        self.active_editor.line_char_len(line)
    }

    /// Document-wide byte offset corresponding to the current source caret.
    pub fn document_offset(&self) -> usize {
        self.active_editor.document_offset()
    }

    /// Ordered byte range of the document selection.
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        self.active_editor.selection_range()
    }

    /// Target of the currently in-progress text drag.
    pub fn dragging_text(&self) -> Option<TextTarget> {
        self.active_editor.dragging_text()
    }

    /// Start a text drag; the selection's fixed end is maintained from the current selection or caret.
    pub fn begin_text_drag(&mut self, target: TextTarget) {
        self.editor_mut().begin_text_drag(target)
    }

    /// End the text drag.
    pub fn end_text_drag(&mut self) {
        self.editor_mut().end_text_drag()
    }

    /// Record the click count; clicks in the same area within 6 pixels and 500 milliseconds count as a sequence.
    pub fn register_text_click(&mut self, target: TextTarget, point: (i32, i32)) -> u8 {
        self.editor_mut().register_text_click(target, point)
    }

    /// Place the caret by source line and column; when `extend` is true, expand the existing selection.
    pub fn set_cursor_from_click(&mut self, line: usize, col: usize, extend: bool) {
        self.editor_mut().set_cursor_from_click(line, col, extend)
    }

    /// Place the document caret at a byte offset, using `extend` to decide whether to keep the selection anchor.
    pub fn set_document_cursor(&mut self, offset: usize, extend: bool) {
        self.editor_mut().set_document_cursor(offset, extend)
    }

    /// Directly select a byte range in the document.
    pub fn select_document_range(&mut self, start: usize, end: usize) {
        self.editor_mut().select_document_range(start, end)
    }

    /// "Word" range containing the click position: alphanumerics, whitespace, and punctuation each form their own group.
    pub fn word_range_at(&self, offset: usize) -> (usize, usize) {
        self.active_editor.word_range_at(offset)
    }

    /// Range of the source line containing the click; blank lines include adjacent newlines to make whole-line selection and deletion easier.
    pub fn line_range_at(&self, offset: usize) -> (usize, usize) {
        self.active_editor.line_range_at(offset)
    }

    pub fn insert_text(&mut self, text: &str) {
        self.editor_mut().insert_text(text)
    }

    /// Replace a byte range in the document and place the caret after the inserted text.
    fn replace_document_range(&mut self, start: usize, end: usize, replacement: &str) {
        self.editor_mut()
            .replace_document_range(start, end, replacement)
    }

    pub fn set_editor_preedit(&mut self, text: String) {
        self.editor_mut().set_editor_preedit(text)
    }

    pub fn commit_editor_preedit(&mut self, text: &str) {
        self.editor_mut().commit_editor_preedit(text)
    }

    pub fn backspace(&mut self) {
        self.editor_mut().backspace()
    }

    /// Delete the character after the caret; delete the selection when one exists.
    pub fn delete_forward(&mut self) {
        self.editor_mut().delete_forward()
    }

    pub fn newline(&mut self) {
        self.editor_mut().newline()
    }

    /// Insert text at a source byte offset and return the new byte offset.
    pub fn insert_text_at_byte(&mut self, offset: usize, text: &str) -> usize {
        self.editor_mut().insert_text_at_byte(offset, text)
    }

    /// Replace the given source byte range, ignoring the current selection.
    pub fn replace_document_bytes(&mut self, start: usize, end: usize, replacement: &str) {
        self.editor_mut()
            .replace_document_bytes(start, end, replacement)
    }

    /// Delete a source byte range and return the byte offset after deletion.
    pub fn delete_range(&mut self, start: usize, end: usize) -> usize {
        self.editor_mut().delete_range(start, end)
    }

    pub fn set_wysiwyg_cursor(&mut self, offset: usize) {
        self.editor_mut().set_wysiwyg_cursor(offset)
    }

    /// Move the WYSIWYG caret by characters.
    pub fn move_wysiwyg_cursor_chars(&mut self, delta: i32) {
        let extend = self.modifiers.shift;
        self.editor_mut().move_wysiwyg_cursor_chars(delta, extend)
    }

    pub fn set_wysiwyg_preedit(&mut self, text: String) {
        self.editor_mut().set_wysiwyg_preedit(text)
    }

    pub fn commit_wysiwyg_preedit(&mut self, text: &str) {
        self.editor_mut().commit_wysiwyg_preedit(text)
    }

    pub fn scroll_wysiwyg(&mut self, delta_lines: f32, max_scroll: i32) {
        self.editor_mut().scroll_wysiwyg(delta_lines, max_scroll)
    }

    pub fn move_cursor_left(&mut self) {
        let extend = self.modifiers.shift;
        self.editor_mut().move_cursor_left(extend)
    }

    pub fn move_cursor_right(&mut self) {
        let extend = self.modifiers.shift;
        self.editor_mut().move_cursor_right(extend)
    }

    pub fn move_cursor_vertical(&mut self, delta: i32) {
        let extend = self.modifiers.shift;
        self.editor_mut().move_cursor_vertical(delta, extend)
    }

    pub fn move_cursor_home(&mut self) {
        let extend = self.modifiers.shift;
        self.editor_mut().move_cursor_home(extend)
    }

    pub fn move_cursor_end(&mut self) {
        let extend = self.modifiers.shift;
        self.editor_mut().move_cursor_end(extend)
    }

    /// Ctrl+Home / Ctrl+End: jump to the start or end of the whole document.
    pub fn move_cursor_document(&mut self, to_end: bool) {
        let extend = self.modifiers.shift;
        self.editor_mut().move_cursor_document(to_end, extend)
    }

    /// Ctrl+Left/Right: move the caret by word.
    pub fn move_cursor_word(&mut self, delta: i32) {
        let extend = self.modifiers.shift;
        self.editor_mut().move_cursor_word(delta, extend)
    }

    pub fn scroll_doc(&mut self, delta_lines: f32, max_scroll: i32) {
        self.editor_mut().scroll_doc(delta_lines, max_scroll)
    }

    /// Clear the editor's undo/redo history, preventing edits from the previous day from mixing into the current source when switching journal dates.
    pub fn clear_edit_history(&mut self) {
        self.editor_mut().clear_edit_history()
    }

    /// Undo the most recent edit across document editors and the chat input box.
    pub fn undo(&mut self) -> bool {
        if self.last_undo_target == Some(UndoTarget::Chat) {
            let Some(previous) = self.chat_undo_stack.pop() else {
                return false;
            };
            self.chat_redo_stack
                .push(std::mem::replace(&mut self.chat_input, previous));
            self.last_undo_target = Some(UndoTarget::Chat);
            return true;
        }
        if !self.active_editor.undo() {
            return false;
        }
        self.last_undo_target = Some(UndoTarget::Document);
        true
    }

    /// Redo the most recent undo across document editors and the chat input box.
    pub fn redo(&mut self) -> bool {
        if self.last_undo_target == Some(UndoTarget::Chat) {
            let Some(next) = self.chat_redo_stack.pop() else {
                return false;
            };
            self.chat_undo_stack
                .push(std::mem::replace(&mut self.chat_input, next));
            self.last_undo_target = Some(UndoTarget::Chat);
            return true;
        }
        if !self.active_editor.redo() {
            return false;
        }
        self.last_undo_target = Some(UndoTarget::Document);
        true
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new(Self::DEFAULT_WIDTH, Self::DEFAULT_HEIGHT)
    }
}

fn max_panel_sum(canvas_width: i32) -> i32 {
    (canvas_width - PANEL_INSET * 2 - MIN_EDITOR_WIDTH).max(0)
}

fn push_tree_rows(
    nodes: &[FileNode],
    expanded: &HashSet<PathBuf>,
    depth: usize,
    rows: &mut Vec<TreeRow>,
) {
    for node in nodes {
        rows.push(TreeRow {
            name: node.name.clone(),
            path: node.path.clone(),
            is_dir: node.is_dir,
            depth,
        });
        if node.is_dir && expanded.contains(&node.path) {
            push_tree_rows(&node.children, expanded, depth + 1, rows);
        }
    }
}

/// Collect all directory paths in the current file tree, used to validate expanded state restored from a session.
fn collect_dir_paths(nodes: &[FileNode], output: &mut HashSet<PathBuf>) {
    for node in nodes {
        if node.is_dir {
            output.insert(node.path.clone());
            collect_dir_paths(&node.children, output);
        }
    }
}

/// Recursively collect all file paths in the file tree so full-vault search can read them one by one.
fn collect_file_paths(nodes: &[FileNode], output: &mut Vec<PathBuf>) {
    for node in nodes {
        if node.is_dir {
            collect_file_paths(&node.children, output);
        } else {
            output.push(node.path.clone());
        }
    }
}

/// Extract the heading outline and task list from note bodies, skipping pseudo-markers inside code blocks.
fn related_details(content: &str) -> (Vec<RelatedOutlineItem>, Vec<RelatedTaskItem>) {
    let mut outline = Vec::new();
    let mut tasks = Vec::new();
    let mut in_fence = false;
    let mut offset = 0usize;
    for line in content.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if outline.len() < MAX_RELATED_DETAIL_ROWS {
            if let Some((level, title)) = related_heading(trimmed) {
                outline.push(RelatedOutlineItem {
                    title,
                    level,
                    source: start,
                    date: None,
                });
                continue;
            }
        }
        if let Some((text, checked)) = related_task(trimmed) {
            tasks.push(RelatedTaskItem {
                text,
                checked,
                source: start,
                date: None,
            });
        }
    }
    (outline, tasks)
}

/// Parse a heading line of the form `## Title`, returning its level and text.
fn related_heading(line: &str) -> Option<(u8, String)> {
    let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let title = line[hashes..].trim();
    if title.is_empty() {
        return None;
    }
    Some((hashes as u8, title.to_owned()))
}

/// Parse a task line of the form `- [ ] Task` / `- [x] Task`.
fn related_task(line: &str) -> Option<(String, bool)> {
    journals::parse_task_line(line)
}

/// Extract link targets `[[note]]` and `[text](note.md)` from a body, deduplicating in order of appearance.
fn linked_titles(content: &str) -> Vec<String> {
    let mut visible = String::new();
    let mut in_fence = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence {
            visible.push_str(line);
            visible.push('\n');
        }
    }
    let mut targets = Vec::new();
    let mut rest = visible.as_str();
    while let Some(position) = rest.find('[') {
        rest = &rest[position..];
        if let Some(after) = rest.strip_prefix("[[") {
            if let Some(end) = after.find("]]") {
                let raw = &after[..end];
                let target = raw.split('|').next().unwrap_or(raw).trim();
                push_link_target(&mut targets, target);
                rest = &after[end + 2..];
                continue;
            }
        }
        if let Some(close) = rest[1..].find(']') {
            if let Some(link) = rest[close + 2..].strip_prefix('(') {
                if let Some(end) = link.find(')') {
                    let target = &link[..end];
                    let target = target.split('#').next().unwrap_or(target).trim();
                    push_link_target(&mut targets, target);
                    rest = &link[end + 1..];
                    continue;
                }
            }
        }
        rest = &rest[1..];
    }
    targets
}

fn push_link_target(targets: &mut Vec<String>, target: &str) {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return;
    }
    let file = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let stem = file.strip_suffix(".md").unwrap_or(file).trim();
    if stem.is_empty() || targets.iter().any(|value| value == stem) {
        return;
    }
    targets.push(stem.to_owned());
}

/// Extract English words from headings and bodies for Related matching; filter common short words and keep Chinese phrases of two or more characters.
fn related_terms(title: &str, source: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for word in title.split_whitespace() {
        push_related_term(&mut terms, word);
    }
    for word in source.split(|c: char| !c.is_alphanumeric()) {
        push_related_term(&mut terms, word);
        if terms.len() >= 40 {
            break;
        }
    }
    terms
}

fn push_related_term(terms: &mut Vec<String>, word: &str) {
    const STOP_WORDS: [&str; 14] = [
        "the", "and", "for", "with", "from", "this", "that", "you", "your", "are", "was", "but",
        "not", "use",
    ];
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    let lower = word.to_lowercase();
    let keep = if lower.chars().all(|c| c.is_ascii()) {
        lower.len() >= 3
            && lower
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && !STOP_WORDS.contains(&lower.as_str())
    } else {
        lower.chars().count() >= 2
    };
    if keep && !terms.contains(&lower) {
        terms.push(lower);
    }
}

/// Move a byte offset down to the nearest UTF-8 character boundary.
fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// Move a byte offset up to the nearest UTF-8 character boundary.
fn ceil_char_boundary(text: &str, mut index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    while !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

/// Extract body text around a matched keyword to use as the summary of a Related list item.
fn related_excerpt(content: &str, term: Option<&str>) -> String {
    let flat: String = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = flat.to_lowercase();
    let start = floor_char_boundary(
        &flat,
        term.and_then(|term| lower.find(term))
            .map(|index| index.saturating_sub(20))
            .unwrap_or(0)
            .min(flat.len()),
    );
    let end = ceil_char_boundary(&flat, (start + 64).min(flat.len()));
    let mut excerpt = flat[start..end].trim().to_owned();
    if start > 0 {
        excerpt.insert_str(0, "…");
    }
    if end < flat.len() {
        excerpt.push('…');
    }
    excerpt
}

fn split_lines(content: &str) -> Vec<String> {
    let mut lines: Vec<String> = content.split('\n').map(str::to_owned).collect();
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_mock_docs() -> AppState {
        let mut state = AppState::default();
        state.docs = mock::docs();
        state.tabs = mock::initial_tabs();
        state
    }

    fn set_chat_wrap_layout(state: &mut AppState, width: f32) {
        let display = state.chat_input.displayed_text();
        let lines = text_layout::wrap_ranges(&display, width, CHAT_TEXT_FONT_SIZE);
        let advances = (0..=display.len())
            .map(|offset| text_layout::approx_text_width(&display[..offset], CHAT_TEXT_FONT_SIZE))
            .collect();
        let caret = state
            .chat_input
            .text_offset_to_display(state.chat_input.cursor);
        let caret_line = lines
            .iter()
            .position(|&(start, end)| caret >= start && caret <= end)
            .unwrap_or(0);
        state.chat_input.layout.set(TextInputLayout {
            lines,
            advances,
            visible: display.clone(),
            offsets: (0..=display.len()).collect(),
            caret,
            caret_line,
            wrap_width: width,
            ..TextInputLayout::default()
        });
    }

    #[test]
    fn chat_vertical_cursor_moves_between_visual_lines() {
        let mut state = AppState::default();
        state.chat_input.set_text("abcdefghijklmnopqrstuvwxyz");
        state.chat_input.set_cursor(2, false);
        set_chat_wrap_layout(&mut state, 40.0);
        let before = state.chat_input.cursor;
        state.chat_move_cursor_vertical(1);
        assert!(
            state.chat_input.cursor > before,
            "moving down should land on the next wrapped line"
        );
        state.chat_move_cursor_vertical(-1);
        assert_eq!(
            state.chat_input.cursor, before,
            "moving up should return to the original column"
        );
        state.chat_move_cursor_line_edge(false);
        assert_eq!(state.chat_input.cursor, 0);
        set_chat_wrap_layout(&mut state, 1_000_000.0);
        state.chat_move_cursor_line_edge(true);
        assert_eq!(state.chat_input.cursor, state.chat_input.text.len());
    }

    #[test]
    fn chat_tool_lines_wrap_long_paths() {
        let entries = vec!["search_notes → Journals/2026/2026-12/2026-12-16-test.md".to_owned()];
        let lines = text_layout::chat_tool_lines(&entries, 100.0);
        assert!(lines.len() > 1);
        for line in &lines {
            assert!(text_layout::approx_text_width(line, CHAT_TOOL_FONT_SIZE) <= 100.001);
        }
    }

    #[test]
    fn chat_scroll_uses_wrapped_line_count() {
        let mut state = AppState::new(700, 500);
        let text = "Journals/2026/2026-12/12-19.md、MEMORY/Memory.md、RECENT/Recent.md";
        let tool_log = vec!["search_notes → Journals/2026/2026-12/2026-12-16-test.md".to_owned()];
        let width =
            (state.effective_chat_width() - PANEL_INSET - CHAT_TEXT_WIDTH_INSET).max(1) as f32;
        let lines = text_layout::wrap_text(text, width, CHAT_TEXT_FONT_SIZE).len();
        let tool_lines = text_layout::chat_tool_lines(&tool_log, width).len();
        assert!(lines > 1);
        assert!(tool_lines > 1);
        state.chat_messages.push(mock::ChatMessage {
            role: mock::ChatRole::Assistant,
            text: text.to_owned(),
            state: ChatMessageState::Done,
            tool_log,
        });
        let list_height = (state.canvas_height()
            - PANEL_INSET * 2
            - CHAT_LIST_HEADER_HEIGHT
            - CHAT_LIST_BOTTOM_GAP
            - CHAT_INPUT_BOTTOM_GAP
            - CHAT_INPUT_RESIZE_MARGIN
            - state.chat_input_height)
            .max(1);
        let expected = |tool_rows: usize| {
            (lines as i32 * CHAT_MESSAGE_LINE_HEIGHT
                + tool_rows as i32 * CHAT_TOOL_LINE_HEIGHT
                + CHAT_BUBBLE_PADDING
                + CHAT_MESSAGE_GAP
                + 16
                - list_height)
                .max(0)
        };
        assert_eq!(state.max_chat_scroll(), expected(1));
        state.chat_tools_expanded = true;
        assert_eq!(state.max_chat_scroll(), expected(tool_lines + 1));
    }

    #[test]
    fn ensure_vault_search_docs_loads_unopened_files() {
        let root = std::env::temp_dir().join(format!("pl-core-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("nested")).unwrap();
        std::fs::write(root.join("opened.md"), "needle in opened").unwrap();
        std::fs::write(root.join("nested/unopened.md"), "needle in unopened").unwrap();
        // Invalid UTF-8 bytes should be skipped by full-vault search.
        std::fs::write(root.join("binary.png"), [0xff, 0xfe, 0x00]).unwrap();

        let tree = vec![
            FileNode {
                name: "opened.md".to_owned(),
                path: PathBuf::from("opened.md"),
                is_dir: false,
                children: Vec::new(),
            },
            FileNode {
                name: "nested".to_owned(),
                path: PathBuf::from("nested"),
                is_dir: true,
                children: vec![FileNode {
                    name: "unopened.md".to_owned(),
                    path: PathBuf::from("nested/unopened.md"),
                    is_dir: false,
                    children: Vec::new(),
                }],
            },
            FileNode {
                name: "binary.png".to_owned(),
                path: PathBuf::from("binary.png"),
                is_dir: false,
                children: Vec::new(),
            },
        ];
        let mut state = AppState::new(800, 600);
        state.set_file_tree(root.clone(), tree);
        state.open_path(Path::new("opened.md"));
        assert_eq!(state.docs.len(), 1);

        state.ensure_vault_search_docs();
        assert_eq!(state.docs.len(), 2);
        assert!(state.docs.iter().any(|doc| doc.title == "unopened.md"
            && doc.content == "needle in unopened"
            && doc.path.as_deref() == Some(root.join("nested/unopened.md").as_path())));

        // Repeated calls do not add the same disk file twice.
        state.ensure_vault_search_docs();
        assert_eq!(state.docs.len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn searchable_active_doc_requires_real_doc_tab() {
        let mut state = AppState::default();
        assert_eq!(state.searchable_active_doc(), None);
        let id = DocId::next();
        state.docs.push(mock::Doc {
            id,
            title: "A".to_owned(),
            content: String::new(),
            path: None,
        });
        assert_eq!(state.searchable_active_doc(), None);
        state.open_doc(id);
        assert_eq!(state.searchable_active_doc(), Some(id));
        state.tabs = vec![TabTarget::Journals];
        state.active_tab = 0;
        assert_eq!(state.searchable_active_doc(), None);
    }

    #[test]
    fn related_items_match_current_note_and_exclude_it() {
        let mut state = state_with_mock_docs();
        state.open_doc(DocId(0));
        let items = state.related_items();
        assert!(!items.is_empty());
        assert!(items
            .iter()
            .all(|item| Some(item.doc_id) != state.active_doc_id()));
        assert!(items.iter().all(|item| !item.reason.is_empty()));
        assert!(items.iter().all(|item| !item.excerpt.is_empty()));
        let scores: Vec<usize> = items.iter().map(|item| item.score).collect();
        let mut sorted = scores.clone();
        sorted.sort_unstable_by(|a, b| b.cmp(a));
        assert_eq!(scores, sorted);
    }

    #[test]
    fn related_details_extract_headings_and_tasks_outside_code_fences() {
        let content =
            "# Recent\n## headline2\n\n- [x] done\n- [ ] todo\n\n```\n# fake\n- [x] fake\n```\n";
        let (outline, tasks) = related_details(content);
        assert_eq!(outline.len(), 2);
        assert_eq!((outline[0].title.as_str(), outline[0].level), ("Recent", 1));
        assert_eq!(outline[0].source, content.find("# Recent").unwrap());
        assert_eq!(
            (outline[1].title.as_str(), outline[1].level),
            ("headline2", 2)
        );
        assert_eq!(outline[1].source, content.find("## headline2").unwrap());
        assert_eq!(tasks.len(), 2);
        assert_eq!((tasks[0].text.as_str(), tasks[0].checked), ("done", true));
        assert_eq!(tasks[0].source, content.find("- [x] done").unwrap());
        assert_eq!((tasks[1].text.as_str(), tasks[1].checked), ("todo", false));
        assert_eq!(tasks[1].source, content.find("- [ ] todo").unwrap());
    }

    #[test]
    fn related_details_keeps_all_tasks_beyond_four() {
        let content = (1..=6)
            .map(|index| format!("- [ ] task {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (outline, tasks) = related_details(&content);
        assert!(outline.is_empty());
        assert_eq!(tasks.len(), 6);
        assert_eq!(tasks[5].text, "task 6");
        assert_eq!(tasks[5].source, content.find("- [ ] task 6").unwrap());
    }

    #[test]
    fn related_group_card_height_tracks_expansion() {
        let collapsed = related_group_card_height(3, false);
        assert_eq!(collapsed, RELATED_SECTION_HEADER_HEIGHT + 8);
        assert_eq!(
            related_group_card_height(3, true),
            collapsed + 3 * RELATED_DETAIL_ROW_HEIGHT + 4
        );
    }

    #[test]
    fn related_outline_rows_have_more_vertical_room_than_links() {
        let collapsed = related_group_card_height_with_row(3, false, RELATED_OUTLINE_ROW_HEIGHT);
        assert_eq!(collapsed, RELATED_SECTION_HEADER_HEIGHT + 8);
        let roomy = related_group_card_height_with_row(3, true, RELATED_OUTLINE_ROW_HEIGHT);
        assert_eq!(
            roomy - related_group_card_height(3, true),
            3 * (RELATED_OUTLINE_ROW_HEIGHT - RELATED_DETAIL_ROW_HEIGHT)
        );
    }

    #[test]
    fn max_related_scroll_accounts_for_tasks_card() {
        let mut state = state_with_mock_docs();
        state.active_editor.lines = vec![
            "# Heading 1".to_owned(),
            "## Heading 2".to_owned(),
            "### Heading 3".to_owned(),
            "#### Heading 4".to_owned(),
            "- [ ] task 1".to_owned(),
            "- [ ] task 2".to_owned(),
            "- [ ] task 3".to_owned(),
            "- [ ] task 4".to_owned(),
            "- [ ] task 5".to_owned(),
            "- [ ] task 6".to_owned(),
            "See [[2026-10-06]], [[Untitled 2]], [[Untitled]] and [[Journals]].".to_owned(),
        ]
        .into();
        for index in 1..5 {
            state.docs[index].content = "Links to [[Untitled 1]].".to_owned();
        }
        state.related_backlinks_expanded = true;
        state.related_outlinks_expanded = true;
        let expanded = state.max_related_scroll();
        assert!(expanded > 0);
        state.related_tasks_expanded = false;
        assert!(expanded > state.max_related_scroll());
    }

    #[test]
    fn current_doc_info_uses_only_the_active_note_and_its_links() {
        let mut state = state_with_mock_docs();
        state.active_editor.lines = vec![
            "# Plumark R".to_owned(),
            "## Features".to_owned(),
            "- [x] shipped".to_owned(),
            "- [ ] pending".to_owned(),
            "See [[Calendar]] and [Agent](agent.md).".to_owned(),
        ]
        .into();
        let info = state.current_doc_info();
        assert_eq!(info.outline.len(), 2);
        assert_eq!(info.outline[0].level, 1);
        assert_eq!(info.tasks.len(), 2);
        assert!(info.tasks[0].checked);
        assert!(!info.tasks[1].checked);
        assert_eq!(
            info.outlinks,
            vec!["Calendar".to_owned(), "Agent".to_owned()]
        );
        assert!(info.backlinks.is_empty());
    }

    #[test]
    fn current_doc_info_reads_backlinks_only_from_real_links() {
        let mut state = state_with_mock_docs();
        state.docs[1].content = "# Note\n\nLinks to [[Untitled 1]].\n".to_owned();
        let info = state.current_doc_info();
        assert_eq!(info.backlinks, vec!["2026-10-06".to_owned()]);
        assert!(info.outlinks.is_empty());
    }

    #[test]
    fn derived_cache_reuses_results_and_invalidates_on_docs_and_content_changes() {
        let mut state = state_with_mock_docs();
        state.open_doc(DocId(0));
        let info = state.current_doc_info();
        let related = state.related_items();
        assert!(state.derived_cache.borrow().is_some());
        let key = state.derived_key();

        // Cursor movement does not affect derived projections.
        state.active_editor.cursor_line = state.active_editor.cursor_line.saturating_add(1);
        assert_eq!(state.current_doc_info(), info);
        assert_eq!(state.related_items(), related);
        assert_eq!(state.derived_key(), key);

        // Adding a document bumps docs_revision and invalidates the cache.
        let docs_revision = state.docs_revision;
        state.add_doc();
        assert_eq!(state.docs_revision, docs_revision + 1);
        assert_ne!(state.derived_key(), key);
        let _ = state.related_items();
        assert_eq!(
            state.derived_cache.borrow().as_ref().unwrap().key,
            state.derived_key()
        );

        // Editing content invalidates the cache through content_revision.
        let content_key = state.derived_key();
        state.active_editor.insert_text("# Fresh heading\n");
        assert_ne!(state.derived_key(), content_key);
        let updated = state.current_doc_info();
        assert!(updated
            .outline
            .iter()
            .any(|item| item.title == "Fresh heading"));
        assert_eq!(
            state.derived_cache.borrow().as_ref().unwrap().key,
            state.derived_key()
        );
    }

    #[test]
    fn related_detail_target_points_to_source_lines() {
        let mut state = AppState::default();
        let content = "# Recent\n## headline2\n- [ ] todo\n";
        state.active_editor.lines = content
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
            .into();
        assert_eq!(state.related_detail_target(0), Some(0));
        assert_eq!(
            state.related_detail_target(1),
            Some(content.find("## headline2").unwrap())
        );
        assert_eq!(
            state.related_detail_target(2),
            Some(content.find("- [ ] todo").unwrap())
        );
        assert_eq!(state.related_detail_target(3), None);
    }

    #[test]
    fn journals_related_tasks_cover_all_loaded_dates() {
        let root = std::env::temp_dir().join(format!(
            "plumark_related_journals_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let today = journals::today();
        for (delta, text) in [
            (-JOURNAL_RELATED_PAST_DAYS - 1, "older loaded day"),
            (-JOURNAL_RELATED_PAST_DAYS, "a week ago"),
            (0, "today"),
            (JOURNAL_RELATED_FUTURE_DAYS, "in two weeks"),
            (JOURNAL_RELATED_FUTURE_DAYS + 1, "unloaded future"),
        ] {
            let date = today.add_days(delta);
            let path = root.join(date.relative_dir()).join(date.file_name());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(
                &path,
                format!(
                    "# {}\n- [ ] {}\n",
                    date.file_name().trim_end_matches(".md"),
                    text
                ),
            )
            .unwrap();
        }

        let (mut loaded, _) = JournalState::load(&root).unwrap();
        loaded
            .ensure_date(&root, today.add_days(JOURNAL_RELATED_FUTURE_DAYS))
            .unwrap();
        let body = loaded.days[loaded.active].body.text.clone();
        let mut state = state_with_mock_docs();
        state.vault_root = root.clone();
        state.active_tab = state
            .tabs
            .iter()
            .position(|tab| *tab == TabTarget::Journals)
            .unwrap();
        state.journals = Some(loaded);
        state.active_editor.lines = body.lines().map(str::to_owned).collect::<Vec<_>>().into();

        let info = state.current_doc_info();
        let texts: Vec<&str> = info.tasks.iter().map(|task| task.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["in two weeks", "today", "a week ago", "older loaded day"]
        );
        assert!(info.tasks.iter().all(|task| task.date.is_some()));

        let outline_dates: Vec<JournalDate> = info
            .outline
            .iter()
            .map(|entry| entry.date.expect("journal outline date"))
            .collect();
        assert_eq!(
            outline_dates,
            vec![
                today.add_days(JOURNAL_RELATED_FUTURE_DAYS),
                today,
                today.add_days(-JOURNAL_RELATED_PAST_DAYS),
                today.add_days(-JOURNAL_RELATED_PAST_DAYS - 1),
            ]
        );
        assert!(info.outline[0]
            .title
            .contains(&today.add_days(JOURNAL_RELATED_FUTURE_DAYS).label()));
        assert_eq!(
            state.related_detail_jump(0).and_then(|(date, _)| date),
            Some(today.add_days(JOURNAL_RELATED_FUTURE_DAYS))
        );
        let today_index = info
            .tasks
            .iter()
            .position(|task| task.text == "today")
            .unwrap();
        let future_index = info
            .tasks
            .iter()
            .position(|task| task.text == "in two weeks")
            .unwrap();
        assert_eq!(
            state.related_detail_target(info.outline.len() + today_index),
            state.source_text().find("- [ ] today")
        );
        assert_eq!(
            state.related_detail_target(info.outline.len() + future_index),
            None
        );
        assert_eq!(
            state
                .related_detail_jump(info.outline.len() + future_index)
                .and_then(|(date, _)| date),
            Some(today.add_days(JOURNAL_RELATED_FUTURE_DAYS))
        );

        state.active_tab = 0;
        state.active_editor.lines = vec!["- [ ] current doc task".to_owned()].into();
        let info = state.current_doc_info();
        assert_eq!(info.tasks.len(), 1);
        assert_eq!(info.tasks[0].text, "current doc task");
        assert!(info.tasks[0].date.is_none());

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn journals_related_shows_dates_loaded_by_scroll_extension() {
        let root = std::env::temp_dir().join(format!(
            "plumark_related_scroll_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let older = journals::today().add_days(-(journals::DEFAULT_LOAD_DAYS + 6));
        let path = root.join(older.relative_path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "# older\n- [ ] scroll loaded task\n").unwrap();

        let mut state = state_with_mock_docs();
        state.vault_root = root.clone();
        state.active_tab = state
            .tabs
            .iter()
            .position(|tab| *tab == TabTarget::Journals)
            .unwrap();
        state.journals = Some(JournalState::load(&root).unwrap().0);
        assert!(!state
            .current_doc_info()
            .tasks
            .iter()
            .any(|task| task.text == "scroll loaded task"));

        state.scroll_journals(1.0, 0);

        let info = state.current_doc_info();
        assert!(info.outline.iter().any(|entry| entry.date == Some(older)));
        assert!(info
            .tasks
            .iter()
            .any(|task| { task.text == "scroll loaded task" && task.date == Some(older) }));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn scrolling_journals_down_at_bottom_extends_the_date_window() {
        let root = std::env::temp_dir().join(format!(
            "plumark_scroll_journals_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let today = journals::today();
        let older = today.add_days(-(journals::DEFAULT_LOAD_DAYS + 6));
        let path = root.join(older.relative_dir()).join(older.file_name());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "older entry\n").unwrap();

        let mut state = state_with_mock_docs();
        state.vault_root = root.clone();
        state.journals = Some(JournalState::load(&root).unwrap().0);
        assert!(!state
            .journals()
            .unwrap()
            .days
            .iter()
            .any(|day| day.date == older));

        // Scrolling upward should not extend the window.
        state.scroll_journals(-1.0, 0);
        assert!(!state
            .journals()
            .unwrap()
            .days
            .iter()
            .any(|day| day.date == older));

        // At the bottom and still scrolling down, load the next week's date files.
        state.scroll_journals(1.0, 0);
        assert!(state
            .journals()
            .unwrap()
            .days
            .iter()
            .any(|day| day.date == older));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn calendar_related_tasks_use_selected_date_and_hide_outline() {
        let root = std::env::temp_dir().join(format!(
            "plumark_calendar_related_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let today = journals::today();
        let selected = today.add_days(2);
        for (date, text) in [(selected, "selected task"), (today, "other task")] {
            let path = root.join(date.relative_dir()).join(date.file_name());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("# {}\n- [ ] {}\n", date.short_label(), text)).unwrap();
        }

        let mut state = state_with_mock_docs();
        state.vault_root = root.clone();
        state.active_tab = state
            .tabs
            .iter()
            .position(|tab| *tab == TabTarget::Calendar)
            .unwrap();
        state.calendar.selected = calendar::CalendarDate {
            year: selected.year,
            month: selected.month,
            day: selected.day,
        };
        state.active_editor.lines =
            vec!["# stale".to_owned(), "- [ ] stale task".to_owned()].into();
        let info = state.current_doc_info();
        assert!(info.outline.is_empty());
        let texts: Vec<&str> = info.tasks.iter().map(|task| task.text.as_str()).collect();
        assert_eq!(texts, vec!["selected task"]);
        assert_eq!(info.tasks[0].date, Some(selected));
        assert_eq!(
            state.related_detail_jump(0).and_then(|(date, _)| date),
            Some(selected)
        );

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn side_panel_page_and_related_scroll_are_clamped() {
        let mut state = AppState::default();
        assert_eq!(state.side_panel_page, SidePanelPage::Chat);
        state.set_side_panel_page(SidePanelPage::Related);
        assert_eq!(state.side_panel_page, SidePanelPage::Related);
        let max = state.max_related_scroll();
        state.scroll_related(i32::MAX);
        assert_eq!(state.related_scroll_y, max);
        state.scroll_related(-i32::MAX);
        assert_eq!(state.related_scroll_y, 0);
    }

    #[test]
    fn file_tree_expands_and_opens_notes_from_disk() {
        let root = std::env::temp_dir().join(format!("pl-core-tree-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("daily")).unwrap();
        std::fs::write(root.join("daily/note.md"), "# note").unwrap();
        let tree = vec![FileNode {
            name: "daily".to_owned(),
            path: PathBuf::from("daily"),
            is_dir: true,
            children: vec![FileNode {
                name: "note.md".to_owned(),
                path: PathBuf::from("daily/note.md"),
                is_dir: false,
                children: Vec::new(),
            }],
        }];

        let mut state = AppState::default();
        state.set_file_tree(root.clone(), tree);
        assert_eq!(state.visible_tree_rows().len(), 1);
        assert!(!state.is_dir_expanded(Path::new("daily")));
        state.toggle_tree_row(0);
        assert_eq!(state.visible_tree_rows().len(), 2);
        state.open_tree_file(1);

        assert_eq!(state.source_text(), "# note");
        assert_eq!(
            state.active_doc_path(),
            Some(root.join("daily/note.md").as_path())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sticky_tree_rows_pin_ancestors_of_first_visible_row() {
        let node = |name: &str, path: &str, is_dir: bool, children: Vec<FileNode>| FileNode {
            name: name.to_owned(),
            path: PathBuf::from(path),
            is_dir,
            children,
        };
        let tree = vec![node(
            "a",
            "a",
            true,
            vec![node(
                "b",
                "a/b",
                true,
                vec![node(
                    "c",
                    "a/b/c",
                    true,
                    vec![node("note.md", "a/b/c/note.md", false, Vec::new())]
                        .into_iter()
                        .chain((0..30).map(|index| {
                            node(
                                &format!("file-{index}.md"),
                                &format!("a/b/c/file-{index}.md"),
                                false,
                                Vec::new(),
                            )
                        }))
                        .collect(),
                )],
            )],
        )];
        let mut state = AppState::default();
        state.set_file_tree(PathBuf::from("vault"), tree);
        for path in ["a", "a/b", "a/b/c"] {
            state.expand_tree_dir(PathBuf::from(path));
        }
        let row = TREE_ROW_HEIGHT;
        let tall = row * 10;

        // With the list top at the viewport top nothing is pinned.
        state.tree_scroll_y = 0;
        assert!(state.sticky_tree_rows(tall).is_empty());
        // Folder "c" at the top keeps its ancestors a and b pinned, shallowest first.
        state.tree_scroll_y = row * 2;
        let sticky = state.sticky_tree_rows(tall);
        let names: Vec<&str> = sticky.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b"]);
        // A file inside c also keeps c itself pinned.
        state.tree_scroll_y = row * 3;
        let sticky = state.sticky_tree_rows(tall);
        let names: Vec<&str> = sticky.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b", "c"]);
        // The pinned area never fills the viewport: one regular row stays visible.
        assert_eq!(state.sticky_tree_rows(row * 2).len(), 1);
        // Overscroll clamps to the content height, matching the max-scroll sticky rows.
        state.tree_scroll_y = i32::MAX;
        let sticky_max = state.sticky_tree_rows(tall);
        state.tree_scroll_y = state.tree_max_scroll(tall);
        assert_eq!(state.sticky_tree_rows(tall), sticky_max);

        // Clicking a pinned row collapses that folder by path, leaving the rest untouched.
        state.toggle_expanded_dir(Path::new("a/b/c"));
        assert!(!state.is_dir_expanded(Path::new("a/b/c")));
        assert!(state.is_dir_expanded(Path::new("a/b")));
    }

    #[test]
    fn memory_group_toggles_whole_tree() {
        let mut state = AppState::default();
        state.set_file_tree(
            PathBuf::from("notes"),
            vec![FileNode {
                name: "daily".to_owned(),
                path: PathBuf::from("daily"),
                is_dir: true,
                children: Vec::new(),
            }],
        );
        assert!(state.is_tree_root_expanded());
        assert_eq!(state.visible_tree_rows().len(), 1);
        state.toggle_tree_root();
        assert!(!state.is_tree_root_expanded());
        assert!(state.visible_tree_rows().is_empty());
        state.toggle_tree_root();
        assert_eq!(state.visible_tree_rows().len(), 1);
    }

    #[test]
    fn tree_state_restores_expanded_dirs_and_ignores_stale_paths() {
        let mut state = AppState::default();
        state.set_file_tree(
            PathBuf::from("notes"),
            vec![
                FileNode {
                    name: "Journals".to_owned(),
                    path: PathBuf::from("Journals"),
                    is_dir: true,
                    children: Vec::new(),
                },
                FileNode {
                    name: "daily".to_owned(),
                    path: PathBuf::from("daily"),
                    is_dir: true,
                    children: Vec::new(),
                },
            ],
        );
        assert!(state.expanded_tree_dirs().is_empty());
        assert!(state.is_tree_root_expanded());

        state.set_tree_state(
            false,
            vec![PathBuf::from("daily"), PathBuf::from("removed")],
        );
        assert!(!state.is_tree_root_expanded());
        assert!(state.visible_tree_rows().is_empty());
        assert_eq!(state.expanded_tree_dirs(), vec![PathBuf::from("daily")]);

        state.set_tree_state(true, vec![PathBuf::from("Journals")]);
        assert!(state.is_tree_root_expanded());
        assert!(state.is_dir_expanded(Path::new("Journals")));
        assert!(!state.is_dir_expanded(Path::new("daily")));
    }

    #[test]
    fn tree_edit_starts_selected_and_replaces_default_name() {
        let mut state = AppState::default();
        state.begin_tree_edit(PathBuf::from("New File"), "New File".to_owned());
        assert!(state
            .tree_edit
            .as_ref()
            .is_some_and(|edit| edit.input.selection.is_some()));
        state.insert_tree_edit_text("diary");
        let edit = state.tree_edit.as_ref().unwrap();
        assert_eq!(edit.input.text, "diary");
        assert!(edit.input.selection.is_none());
        assert_eq!(edit.input.cursor, "diary".len());
    }

    #[test]
    fn tree_edit_click_clears_selection_and_clamps_cursor() {
        let mut state = AppState::default();
        state.begin_tree_edit(PathBuf::from("New File"), "New File".to_owned());
        state.set_tree_edit_cursor("N".len());
        let edit = state.tree_edit.as_ref().unwrap();
        assert!(edit.input.selection.is_none());
        assert_eq!(edit.input.cursor, "N".len());
        state.set_tree_edit_cursor(usize::MAX);
        assert_eq!(
            state.tree_edit.as_ref().unwrap().input.cursor,
            "New File".len()
        );
    }

    #[test]
    fn tree_drag_distinguishes_click_move_and_invalid_drop() {
        let mut state = AppState::default();
        state.set_file_tree(
            PathBuf::from("notes"),
            vec![FileNode {
                name: "a".to_owned(),
                path: PathBuf::from("a"),
                is_dir: true,
                children: Vec::new(),
            }],
        );

        state.begin_tree_drag(0, (0, 0));
        state.update_tree_drag((2, 2), Some(PathBuf::new()));
        assert_eq!(state.finish_tree_drag(), Some(TreeDragOutcome::Click(0)));

        state.begin_tree_drag(0, (0, 0));
        state.update_tree_drag((20, 0), Some(PathBuf::new()));
        assert_eq!(
            state.finish_tree_drag(),
            Some(TreeDragOutcome::Move {
                from: PathBuf::from("a"),
                to: PathBuf::new(),
            })
        );

        state.begin_tree_drag(0, (0, 0));
        state.update_tree_drag((20, 0), Some(PathBuf::from("a/sub")));
        assert_eq!(state.finish_tree_drag(), None);
    }

    #[test]
    fn resize_clamps_to_non_zero_viewport() {
        let mut state = AppState::default();
        state.resize(0, 0);
        assert_eq!(state.viewport_width, 1);
        assert_eq!(state.viewport_height, 1);
    }

    #[test]
    fn editor_insert_and_backspace_use_char_offsets() {
        let mut state = AppState::default();
        state.mode = ViewMode::Source;
        state.active_editor.lines = vec!["abc".to_owned()].into();
        state.active_editor.cursor_line = 0;
        state.active_editor.cursor_col = 1;
        state.insert_text("€");
        assert_eq!(state.active_editor.lines[0], "a€bc");
        state.backspace();
        assert_eq!(state.active_editor.lines[0], "abc");
    }

    #[test]
    fn editor_line_index_tracks_utf8_and_assignment() {
        let mut editor = Editor::from_source("€a\nsecond\n", 7);
        assert_eq!(editor.source_str(), "€a\nsecond\n");
        assert_eq!(
            (0..editor.lines.len())
                .map(|line| editor.line_start_byte(line))
                .collect::<Vec<_>>(),
            vec![0, 5, 12]
        );
        assert_eq!(editor.line_col_from_byte(5), (1, 0));
        assert_eq!(editor.byte_from_line_col(1, 3), 8);
        assert_eq!(
            editor.line_col_from_byte(editor.byte_from_line_col(0, 2)),
            (0, 2)
        );

        editor.lines = vec!["hello".to_owned(), "world".to_owned()].into();
        assert_eq!(editor.source_str(), "hello\nworld");
        assert_eq!(
            (0..editor.lines.len())
                .map(|line| editor.line_start_byte(line))
                .collect::<Vec<_>>(),
            vec![0, 6]
        );
        assert_eq!(editor.line_col_from_byte(8), (1, 2));
        assert_eq!(editor.byte_from_line_col(1, 2), 8);
    }

    #[test]
    fn editor_lines_replace_range_matches_full_split() {
        fn offset_of(lines: &EditorLines, needle: &str) -> usize {
            lines.source().find(needle).expect("needle present")
        }
        fn verify(lines: &EditorLines) {
            let joined = lines.lines.join("\n");
            assert_eq!(lines.source(), joined);
            assert_eq!(lines.lines, split_lines(&joined));
            assert_eq!(lines.rope.len_bytes(), joined.len());
        }

        let mut lines = EditorLines::new(split_lines("first\nsecond\nthird\nfourth"));
        verify(&lines);

        // Mid-line insert.
        let point = offset_of(&lines, "second");
        lines.replace_range(point, point, "•");
        verify(&lines);
        // Newline insert splitting a line.
        let point = offset_of(&lines, "•second");
        lines.replace_range(point, point, "\n");
        verify(&lines);
        // Multi-line replacement with an extra trailing newline.
        let start = offset_of(&lines, "third");
        let end = start + "third\n".len();
        lines.replace_range(start, end, "THREE\nMORE\n");
        verify(&lines);
        // Delete one full line including its terminator.
        let start = offset_of(&lines, "second\n");
        lines.replace_range(start, start + "second\n".len(), "");
        verify(&lines);
        // Insert at end of source.
        let end = lines.source().len();
        lines.replace_range(end, end, "!");
        verify(&lines);
        // Delete the whole document, then insert into the empty state.
        let end = lines.source().len();
        lines.replace_range(0, end, "");
        verify(&lines);
        lines.replace_range(0, 0, "rebuilt");
        verify(&lines);
        assert_eq!(lines.source(), "rebuilt");
    }

    #[test]
    fn line_patch_undo_scales_with_change_not_document_length() {
        let source = (0..5000)
            .map(|index| format!("line {index} with some padding text"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut editor = Editor::from_source(&source, 11);
        let offset = source.rfind("padding").unwrap();
        editor.set_document_cursor(offset, false);
        editor.insert_text("X");
        assert!(editor.history_bytes(false) < 256);
        assert_eq!(editor.history_len(false), 1);
        assert!(editor.undo());
        assert_eq!(editor.source_str(), source);
        assert!(editor.redo());
        assert_eq!(editor.source_str().len(), source.len() + 1);
        assert_eq!(&editor.source_str()[offset..offset + 8], "Xpadding");
    }

    #[test]
    fn rope_edit_patch_matches_full_document_diff() {
        let cases = [
            "abc",
            "a€bc",
            "line one\nline two\nline three",
            "a\r\nb\r\nc\r\n",
            "trailing\n",
            "",
        ];
        let replacements = ["", "X", "€\nY", "\n", "a\nb\n"];
        for source in cases {
            for (start, end) in [
                (0, 0),
                (0, source.len().min(2)),
                (source.len(), source.len()),
            ] {
                let start = clamp_char_boundary(source, start);
                let end = clamp_char_boundary(source, end.max(start));
                for replacement in replacements {
                    let mut next = source.to_owned();
                    next.replace_range(start..end, replacement);
                    let rope = Rope::from_str(source);
                    let expected = LinePatch::between(source, &next);
                    let actual = LinePatch::for_rope_edit(&rope, start, end, replacement);
                    let mut lines = split_lines(source);
                    actual.apply(&mut lines);
                    assert_eq!(
                        lines.join("\n"),
                        next,
                        "patch application mismatch for source={source:?} start={start} end={end} replacement={replacement:?}"
                    );
                    assert!(
                        actual.bytes() <= expected.bytes() + 2 * (actual.from.len() + 1),
                        "rope patch unexpectedly larger than full diff: {actual:?} vs {expected:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn coalesced_undo_patch_restores_original_after_multiple_edits() {
        let mut editor = Editor::from_source("hello world", 13);
        editor.set_document_cursor(0, false);
        editor.insert_text("a");
        editor.insert_text("b");
        editor.insert_text("c");
        assert_eq!(editor.history_len(false), 1);
        assert_eq!(editor.source_str(), "abchello world");
        assert!(editor.undo());
        assert_eq!(editor.source_str(), "hello world");
        assert_eq!(editor.history_len(true), 1);
        assert!(editor.redo());
        assert_eq!(editor.source_str(), "abchello world");
    }

    #[test]
    fn content_revision_tracks_edits_but_not_cursor_moves() {
        let mut state = AppState::default();
        state.mode = ViewMode::Source;
        state.active_editor.lines = vec!["abc".to_owned()].into();
        state.active_editor.cursor_line = 0;
        state.active_editor.cursor_col = 0;
        let start = state.active_editor.content_revision;

        state.set_document_cursor(1, false);
        assert_eq!(state.active_editor.content_revision, start);

        state.insert_text("X");
        assert_eq!(state.active_editor.content_revision, start + 1);
        state.backspace();
        assert_eq!(state.active_editor.content_revision, start + 2);
    }

    #[test]
    fn mode_cycle_visits_all_four_modes() {
        let mut state = AppState::default();
        assert_eq!(state.mode, ViewMode::Wysiwyg);
        state.toggle_mode();
        assert_eq!(state.mode, ViewMode::Canvas);
        state.toggle_mode();
        assert_eq!(state.mode, ViewMode::Source);
        state.toggle_mode();
        assert_eq!(state.mode, ViewMode::Split);
        state.toggle_mode();
        assert_eq!(state.mode, ViewMode::Wysiwyg);
    }

    #[test]
    fn source_edits_bump_revision_and_sync_back_to_wysiwyg_cursor() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["€€".to_owned()].into();
        state.set_wysiwyg_cursor(3);
        state.set_mode(ViewMode::Source);
        let revision = state.active_editor.doc_revision;
        state.active_editor.cursor_line = 0;
        state.active_editor.cursor_col = 0;
        state.insert_text("€");
        assert_eq!(state.active_editor.lines[0], "€€€");
        assert_eq!(state.active_editor.doc_revision, revision + 1);
        state.set_mode(ViewMode::Wysiwyg);
        assert_eq!(state.active_editor.wysiwyg_cursor, '€'.len_utf8());
    }

    #[test]
    fn chat_send_adds_user_and_pending_reply() {
        let mut state = AppState::default();
        state.chat_input.set_text("hello");
        assert_eq!(state.send_chat().as_deref(), Some("hello"));
        assert_eq!(state.chat_messages.len(), 2);
        assert_eq!(state.chat_messages[0].role, ChatRole::User);
        assert_eq!(state.chat_messages[1].role, ChatRole::Assistant);
        assert_eq!(state.chat_messages[1].state, ChatMessageState::Pending);
        assert!(state.chat_input.text.is_empty());
        state.complete_chat("answer".to_owned(), vec!["read_note".to_owned()], false);
        assert_eq!(state.chat_messages[1].text, "answer");
        assert_eq!(state.chat_messages[1].state, ChatMessageState::Done);
    }

    #[test]
    fn chat_empty_input_is_not_sent_and_mode_toggles() {
        let mut state = AppState::default();
        state.chat_input.set_text("  ");
        assert_eq!(state.send_chat(), None);
        assert!(state.chat_messages.is_empty());
        assert_eq!(state.chat_mode, ChatMode::Qa);
        state.toggle_chat_mode();
        assert_eq!(state.chat_mode, ChatMode::Agent);
        state.clear_chat();
        assert_eq!(state.chat_mode, ChatMode::Agent);
    }

    #[test]
    fn calendar_is_a_virtual_tab_without_a_document() {
        let mut state = AppState::default();
        let source = state.source_text();
        let doc_count = state.docs.len();

        state.open_calendar();
        assert!(state.is_calendar_active());
        assert_eq!(state.active_title(), "Calendar");
        assert_eq!(state.active_doc_key, VIRTUAL_DOC_KEY_BASE + 2);
        assert_eq!(state.active_doc_id(), None);
        assert_eq!(state.source_text(), source);
        assert_eq!(state.docs.len(), doc_count);
        assert_eq!(state.active_tab_target(), Some(TabTarget::Calendar));

        state.open_calendar();
        assert_eq!(
            state
                .tabs
                .iter()
                .filter(|tab| **tab == TabTarget::Calendar)
                .count(),
            1
        );
    }

    #[test]
    fn tab_close_keeps_one_tab() {
        let mut state = state_with_mock_docs();
        state.close_tab(0);
        state.close_tab(0);
        assert_eq!(state.tabs.len(), 1);
    }

    #[test]
    fn editor_from_source_starts_at_document_start() {
        let editor = Editor::from_source("# Title\n\nBody", 7);
        assert_eq!(editor.cursor_line, 0);
        assert_eq!(editor.cursor_col, 0);
        assert_eq!(editor.wysiwyg_cursor, 0);
        assert_eq!(editor.doc_scroll_y, 0);
        assert_eq!(editor.wysiwyg_scroll_y, 0);
    }

    #[test]
    fn switching_tabs_preserves_each_editors_state() {
        let mut state = state_with_mock_docs();
        state.tabs.clear();
        state.open_doc(DocId(0));
        state.insert_text_at_byte(0, "Prefix ");
        state.active_editor.doc_scroll_y = 42;
        state.active_editor.wysiwyg_scroll_y = 33;
        state.active_editor.cursor_col = 2;
        state.active_editor.collapsed_details.insert(3);
        state.active_editor.details_revision += 1;
        let doc0_text = state.source_text();
        let doc0_revision = state.active_editor.doc_revision;
        let doc0_cursor = state.active_editor.wysiwyg_cursor;
        let doc0_undo_len = state.active_editor.history_len(false);
        assert!(doc0_undo_len > 0);

        state.open_doc(DocId(1));
        assert_eq!(state.active_doc_key, 1);
        assert_eq!(state.active_editor.doc_scroll_y, 0);
        assert_eq!(state.active_editor.wysiwyg_scroll_y, 0);
        assert_eq!(state.active_editor.history_len(false), 0);
        state.active_editor.doc_scroll_y = 77;

        state.activate_tab(0);
        assert_eq!(state.active_doc_key, 0);
        assert_eq!(state.source_text(), doc0_text);
        assert_eq!(state.active_editor.doc_revision, doc0_revision);
        assert_eq!(state.active_editor.wysiwyg_cursor, doc0_cursor);
        assert_eq!(state.active_editor.cursor_col, 2);
        assert_eq!(state.active_editor.doc_scroll_y, 42);
        assert_eq!(state.active_editor.wysiwyg_scroll_y, 33);
        assert_eq!(state.active_editor.history_len(false), doc0_undo_len);
        assert!(state.active_editor.collapsed_details.contains(&3));

        state.activate_tab(1);
        assert_eq!(state.active_doc_key, 1);
        assert_eq!(state.active_editor.doc_scroll_y, 77);
        assert_eq!(state.active_editor.history_len(false), 0);
    }

    #[test]
    fn global_undo_budget_is_shared_across_editors() {
        let mut state = state_with_mock_docs();
        state.tabs.clear();
        state.open_doc(DocId(0));
        for _ in 0..20 {
            let record = EditRecord {
                patch: LinePatch {
                    start: 0,
                    from: vec!["x".repeat(512 * 1024)],
                    to: Vec::new(),
                },
                state: CursorState {
                    cursor_line: 0,
                    cursor_col: 0,
                    wysiwyg_cursor: 0,
                    selection: None,
                },
                bytes: 512 * 1024,
            };
            state.active_editor.undo_bytes += record.bytes;
            state.active_editor.undo_stack.push_back(record);
        }
        let doc0_bytes = state.active_editor.history_bytes(false);
        assert!(doc0_bytes > UNDO_MEMORY_BUDGET / 2);

        state.open_doc(DocId(1));
        for _ in 0..20 {
            let record = EditRecord {
                patch: LinePatch {
                    start: 0,
                    from: vec!["y".repeat(512 * 1024)],
                    to: Vec::new(),
                },
                state: CursorState {
                    cursor_line: 0,
                    cursor_col: 0,
                    wysiwyg_cursor: 0,
                    selection: None,
                },
                bytes: 512 * 1024,
            };
            state.active_editor.undo_bytes += record.bytes;
            state.active_editor.undo_stack.push_back(record);
        }
        assert!(
            state.active_editor.history_bytes(false)
                + state
                    .editors
                    .values()
                    .map(|editor| editor.history_bytes(false))
                    .sum::<usize>()
                > UNDO_MEMORY_BUDGET
        );
        state.enforce_undo_budget();
        let total = state.active_editor.history_bytes(false)
            + state
                .editors
                .values()
                .map(|editor| editor.history_bytes(false))
                .sum::<usize>();
        assert!(
            total <= UNDO_MEMORY_BUDGET,
            "total {total} exceeds budget (active {}, stashed {})",
            state.active_editor.history_bytes(false),
            state
                .editors
                .values()
                .map(|editor| editor.history_bytes(false))
                .sum::<usize>()
        );
    }

    #[test]
    fn tab_context_menu_tracks_target_tab() {
        let mut state = state_with_mock_docs();
        assert!(state.open_tab_context_menu((10, 20), 1));
        assert_eq!(
            state.tab_context_menu(),
            Some(TabContextMenuState {
                anchor: (10, 20),
                tab_index: 1,
            })
        );
        assert!(!state.open_tab_context_menu((10, 20), state.tabs.len()));
    }

    #[test]
    fn tab_bulk_close_keeps_active_target() {
        let mut state = state_with_mock_docs();
        state.tabs = (0..4).map(|index| TabTarget::Doc(DocId(index))).collect();
        state.active_tab = 3;

        state.close_tabs_to_left(2);
        assert_eq!(
            state.tabs,
            vec![TabTarget::Doc(DocId(2)), TabTarget::Doc(DocId(3))]
        );
        assert_eq!(state.active_tab, 1);
        assert_eq!(state.active_tab_target(), Some(TabTarget::Doc(DocId(3))));

        state.close_tabs_to_right(0);
        assert_eq!(state.tabs, vec![TabTarget::Doc(DocId(2))]);
        assert_eq!(state.active_tab, 0);
    }

    #[test]
    fn tab_close_others_and_all() {
        let mut state = state_with_mock_docs();
        state.tabs = (0..3).map(|index| TabTarget::Doc(DocId(index))).collect();
        state.active_tab = 2;

        state.close_other_tabs(1);
        assert_eq!(state.tabs, vec![TabTarget::Doc(DocId(1))]);
        assert_eq!(state.active_tab, 0);

        state.close_all_tabs();
        assert!(state.tabs.is_empty());
        assert_eq!(state.active_tab, 0);
    }

    #[test]
    fn sidebar_splitter_drag_resizes_left_column() {
        let mut state = AppState::default();
        state.begin_splitter_drag(Splitter::Sidebar, 100);
        state.update_splitter_drag(160);
        assert_eq!(state.sidebar_width, 280);
        assert_eq!(state.chat_width, DEFAULT_CHAT_WIDTH);
        assert_eq!(state.dragging_splitter(), Some(Splitter::Sidebar));
        state.end_splitter_drag();
        assert_eq!(state.dragging_splitter(), None);
    }

    #[test]
    fn chat_splitter_drag_resizes_right_column_in_reverse() {
        let mut state = AppState::default();
        state.begin_splitter_drag(Splitter::Chat, 800);
        state.update_splitter_drag(760);
        assert_eq!(state.sidebar_width, DEFAULT_SIDEBAR_WIDTH);
        assert_eq!(state.chat_width, 310);
    }

    #[test]
    fn split_divider_drag_updates_ratio_within_limits() {
        let mut state = AppState::default();
        state.begin_split_divider_drag(500, 800);
        state.update_splitter_drag(660);
        assert_eq!(state.dragging_splitter(), Some(Splitter::Middle));
        assert!((state.split_ratio - 0.7).abs() < 0.001);

        state.update_splitter_drag(-2_000);
        assert_eq!(state.split_ratio, MIN_SPLIT_RATIO);
        state.update_splitter_drag(2_000);
        assert_eq!(state.split_ratio, MAX_SPLIT_RATIO);
        state.end_splitter_drag();
        assert_eq!(state.dragging_splitter(), None);
    }

    #[test]
    fn splitter_drag_respects_minimum_widths() {
        let mut state = AppState::default();
        state.begin_splitter_drag(Splitter::Sidebar, 100);
        state.update_splitter_drag(-1_000);
        assert_eq!(state.sidebar_width, MIN_SIDEBAR_WIDTH);
        assert_eq!(state.chat_width, DEFAULT_CHAT_WIDTH);
        state.end_splitter_drag();

        state.begin_splitter_drag(Splitter::Chat, 800);
        state.update_splitter_drag(1_000);
        assert_eq!(state.chat_width, MIN_CHAT_WIDTH);
        assert_eq!(state.sidebar_width, MIN_SIDEBAR_WIDTH);
    }

    #[test]
    fn chat_input_resize_drag_adjusts_height_within_limits() {
        let mut state = AppState::default();
        assert_eq!(state.chat_input_height, DEFAULT_CHAT_INPUT_HEIGHT);
        state.begin_chat_input_resize(500);
        assert!(state.dragging_chat_input_resize());
        state.update_chat_input_resize(460);
        assert_eq!(state.chat_input_height, DEFAULT_CHAT_INPUT_HEIGHT + 40);
        state.update_chat_input_resize(2_000);
        assert_eq!(state.chat_input_height, MIN_CHAT_INPUT_HEIGHT);
        state.update_chat_input_resize(-2_000);
        assert_eq!(
            state.chat_input_height,
            state.canvas_height()
                - PANEL_INSET * 2
                - CHAT_LIST_HEADER_HEIGHT
                - CHAT_LIST_BOTTOM_GAP
                - MIN_CHAT_LIST_HEIGHT
                - CHAT_INPUT_BOTTOM_GAP
        );
        state.end_chat_input_resize();
        assert!(!state.dragging_chat_input_resize());
    }

    #[test]
    fn sidebar_drag_keeps_editor_minimum() {
        let mut state = AppState::default();
        state.begin_splitter_drag(Splitter::Sidebar, 100);
        state.update_splitter_drag(1_000);
        assert_eq!(state.chat_width, DEFAULT_CHAT_WIDTH);
        assert_eq!(
            state.canvas_width() - PANEL_INSET * 2 - state.sidebar_width - state.chat_width,
            MIN_EDITOR_WIDTH
        );
    }

    #[test]
    fn canvas_matches_viewport_in_logical_pixels() {
        let mut state = AppState::default();
        for (width, height) in [(1112, 647), (1600, 900), (800, 500)] {
            state.resize(width, height);
            assert_eq!(state.canvas_width(), width as i32);
            assert_eq!(state.canvas_height(), height as i32);
        }
    }

    #[test]
    fn resize_reclamps_side_panels_for_editor() {
        let mut state = AppState::default();
        state.set_panel_widths(300, 320);
        state.resize(900, 647);
        assert!(state.sidebar_width >= MIN_SIDEBAR_WIDTH);
        assert!(state.chat_width >= MIN_CHAT_WIDTH);
        assert_eq!(
            state.canvas_width() - PANEL_INSET * 2 - state.sidebar_width - state.chat_width,
            MIN_EDITOR_WIDTH
        );
    }

    #[test]
    fn minimize_then_restore_keeps_preferred_panel_widths() {
        let mut state = AppState::default();
        state.set_panel_widths(300, 320);
        state.resize(1, 1);
        assert_eq!(state.preferred_sidebar_width(), 300);
        assert_eq!(state.preferred_chat_width(), 320);
        state.resize(AppState::DEFAULT_WIDTH, AppState::DEFAULT_HEIGHT);
        assert_eq!(state.sidebar_width, 300);
        assert_eq!(state.chat_width, 320);
    }

    #[test]
    fn narrow_viewport_does_not_panic_or_produce_negative_widths() {
        let mut state = AppState::default();
        state.resize(1, 1);
        assert!(state.sidebar_width >= 0);
        assert!(state.chat_width >= 0);
        state.set_sidebar_width(500);
        state.set_chat_width(500);
        assert!(state.sidebar_width >= 0);
        assert!(state.chat_width >= 0);
    }

    #[test]
    fn collapse_flags_shrink_panels_and_restore_widths() {
        let mut state = AppState::default();
        state.set_sidebar_width(260);
        state.set_chat_width(300);

        state.toggle_sidebar();
        state.toggle_chat();
        assert_eq!(state.effective_sidebar_width(), 0);
        assert_eq!(state.effective_chat_width(), 0);
        state.begin_splitter_drag(Splitter::Sidebar, 100);
        state.begin_splitter_drag(Splitter::Chat, 800);
        assert_eq!(state.dragging_splitter(), None);

        state.toggle_sidebar();
        state.toggle_chat();
        assert_eq!(state.effective_sidebar_width(), 260);
        assert_eq!(state.effective_chat_width(), 300);
    }

    #[test]
    fn hover_tracks_the_hit_widget() {
        let mut state = AppState::default();
        assert!(!state.is_hovered(ids::SIDEBAR_TOGGLE));
        state.set_hovered(Some(ids::SIDEBAR_TOGGLE));
        assert!(state.is_hovered(ids::SIDEBAR_TOGGLE));
        assert!(!state.is_hovered(ids::CHAT_TOGGLE));
        state.set_hovered(None);
        assert!(!state.is_hovered(ids::SIDEBAR_TOGGLE));
    }

    #[test]
    fn drag_selection_keeps_anchor_and_moves_head() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["hello world".to_owned()].into();
        state.set_document_cursor(0, false);
        state.begin_text_drag(TextTarget::Source);
        state.extend_selection_to(5);
        assert_eq!(state.selection_range(), Some((0, 5)));
        state.extend_selection_to(2);
        assert_eq!(state.active_editor.selection.unwrap().anchor, 0);
        assert_eq!(state.selection_range(), Some((0, 2)));
        state.end_text_drag();
        assert_eq!(state.dragging_text(), None);
    }

    #[test]
    fn word_and_line_ranges_cover_clicked_text() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["hello world".to_owned(), "second line".to_owned()].into();
        let offset = state.byte_from_line_col(0, 7);
        assert_eq!(state.word_range_at(offset), (6, 11));
        assert_eq!(state.line_range_at(offset), (0, 11));
        let second = state.byte_from_line_col(1, 1);
        assert_eq!(state.line_range_at(second), (12, 12 + "second line".len()));
    }

    #[test]
    fn empty_line_range_includes_newline_and_can_be_deleted() {
        let mut state = AppState::default();
        state.active_editor.lines =
            vec!["first".to_owned(), String::new(), "last".to_owned()].into();
        let blank = state.byte_from_line_col(1, 0);
        assert_eq!(state.line_range_at(blank), (blank, blank + 1));
        state.select_document_range(blank, blank + 1);
        state.backspace();
        assert_eq!(state.source_text(), "first\nlast");
    }

    #[test]
    fn trailing_empty_line_range_can_be_deleted() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["first".to_owned(), String::new()].into();
        let blank = state.byte_from_line_col(1, 0);
        assert_eq!(state.line_range_at(blank), (blank - 1, blank));
        state.select_document_range(blank - 1, blank);
        state.backspace();
        assert_eq!(state.source_text(), "first");
    }

    #[test]
    fn inserting_text_replaces_document_selection() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["hello world".to_owned()].into();
        state.select_document_range(0, 5);
        state.insert_text("hi");
        assert_eq!(state.active_editor.lines[0], "hi world");
        assert_eq!(state.active_editor.selection, None);
        assert_eq!(state.active_editor.wysiwyg_cursor, 2);
    }

    #[test]
    fn shift_arrows_extend_and_collapse_selection() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["abc".to_owned()].into();
        state.set_document_cursor(1, false);
        state.modifiers.shift = true;
        state.move_cursor_right();
        assert_eq!(state.selection_range(), Some((1, 2)));
        state.move_cursor_right();
        assert_eq!(state.selection_range(), Some((1, 3)));
        state.modifiers.shift = false;
        state.move_cursor_left();
        assert_eq!(state.active_editor.selection, None);
        assert_eq!(state.document_offset(), 1);
    }

    #[test]
    fn chat_drag_selection_and_typed_replacement() {
        let mut state = AppState::default();
        state.chat_input.set_text("hello world");
        state.set_chat_cursor(0, false);
        state.begin_text_drag(TextTarget::Chat);
        state.extend_selection_to(5);
        assert_eq!(state.chat_selection_range(), Some((0, 5)));
        state.chat_insert_text("hi");
        assert_eq!(state.chat_input.text, "hi world");
        assert_eq!(state.chat_input.cursor, 2);
        assert_eq!(state.chat_input.selection, None);
    }

    #[test]
    fn chat_message_selection_tracks_drag_and_copy_text() {
        let mut state = AppState::default();
        state
            .chat_message_bodies
            .borrow_mut()
            .push(Some(ChatMessageBody {
                rect: RectI::new(10, 20, 200, 40),
                layout_rect: RectI::new(10, 20, 200, 40),
                markdown: false,
                text: "hello\nworld".to_owned(),
                lines: vec!["hello".to_owned(), "world".to_owned()],
            }));
        state.set_chat_message_cursor(0, 1, false);
        state.begin_text_drag(TextTarget::ChatMessage(0));
        state.extend_selection_to(4);
        assert_eq!(
            state
                .chat_message_selection()
                .map(|selection| selection.range()),
            Some((1, 4))
        );
        assert_eq!(state.selected_chat_message_text().as_deref(), Some("ell"));

        state.select_chat_message_range(0, 6, 11);
        assert_eq!(state.selected_chat_message_text().as_deref(), Some("world"));
        assert_eq!(
            state.chat_message_word_range_at(0, 8),
            (6, 11),
            "newline after wrapping should be a word boundary"
        );

        state.begin_text_drag(TextTarget::ChatMessage(0));
        state.extend_selection_to(0);
        assert_eq!(
            state
                .chat_message_selection()
                .map(|selection| selection.range()),
            Some((0, 6))
        );
        state.end_text_drag();
        state.clear_chat();
        assert_eq!(state.chat_message_selection(), None);
        assert!(state.chat_message_bodies.borrow().is_empty());
    }

    #[test]
    fn undo_redo_restore_document_and_chat_edits() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["hello".to_owned()].into();
        state.set_document_cursor(5, false);
        state.insert_text(" a");
        state.insert_text(" b");
        assert_eq!(state.active_editor.lines[0], "hello a b");
        assert!(state.undo());
        assert_eq!(state.active_editor.lines[0], "hello");
        assert!(state.redo());
        assert_eq!(state.active_editor.lines[0], "hello a b");
        assert!(!state.redo());

        state.chat_input.set_text("abc");
        state.set_chat_cursor(3, false);
        state.chat_insert_text("d");
        assert_eq!(state.chat_input.text, "abcd");
        assert!(state.undo());
        assert_eq!(state.chat_input.text, "abc");
        assert_eq!(state.active_editor.lines[0], "hello a b");
    }

    #[test]
    fn backspacing_successively_is_one_undo_step() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["abc".to_owned()].into();
        state.set_document_cursor(3, false);
        state.backspace();
        state.backspace();
        assert_eq!(state.active_editor.lines[0], "a");
        assert!(state.undo());
        assert_eq!(state.active_editor.lines[0], "abc");
    }

    #[test]
    fn word_movement_and_deletion_work_on_source() {
        let mut state = AppState::default();
        state.active_editor.lines = vec!["hello world".to_owned()].into();
        state.set_document_cursor(11, false);
        state.move_cursor_word(-1);
        assert_eq!(state.document_offset(), 6);
        state.delete_word(true);
        assert_eq!(state.active_editor.lines[0], "hello ");
        assert!(state.undo());
        assert_eq!(state.active_editor.lines[0], "hello world");

        state.set_document_cursor(0, false);
        state.delete_word(true);
        assert_eq!(state.active_editor.lines[0], "world");
    }

    #[test]
    fn scrollbar_drag_maps_travel_to_scroll() {
        let mut state = AppState::default();
        state.active_editor.lines = (0..100)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .into();
        let max_scroll = 1000;
        state.begin_scroll_drag(ScrollTarget::Doc, 100, 100);
        state.update_scroll_drag(160, max_scroll);
        assert_eq!(state.active_editor.doc_scroll_y, 60 * max_scroll / 100);
        assert_eq!(state.dragging_scroll(), Some(ScrollTarget::Doc));
        state.end_scroll_drag();
        assert_eq!(state.dragging_scroll(), None);
    }

    #[test]
    fn scrollbar_geometry_tracks_content_and_clamps() {
        let geometry = scrollbar_geometry(20, 100, 300, 0);
        assert_eq!(geometry.track_top, 28);
        assert_eq!(geometry.track_height, 84);
        assert_eq!(geometry.max_scroll, 200);
        assert_eq!(geometry.thumb_y, 28);
        assert!(geometry.thumb_height >= SCROLL_MIN_THUMB);
        assert!(geometry.thumb_height < geometry.track_height);
        assert_eq!(
            geometry.travel(),
            geometry.track_height - geometry.thumb_height
        );

        let bottom = scrollbar_geometry(20, 100, 300, 500);
        assert_eq!(bottom.thumb_y, bottom.track_top + bottom.travel());

        let fits = scrollbar_geometry(20, 100, 80, 10);
        assert_eq!(fits.max_scroll, 0);
        assert_eq!(fits.track_height, 84);
        assert_eq!(fits.thumb_height, fits.track_height);
        assert_eq!(fits.thumb_y, 28);
        assert_eq!(fits.travel(), 0);
    }

    #[test]
    fn consecutive_nearby_clicks_are_counted() {
        let mut state = AppState::default();
        assert_eq!(state.register_text_click(TextTarget::Source, (10, 10)), 1);
        assert_eq!(state.register_text_click(TextTarget::Source, (12, 10)), 2);
        assert_eq!(state.register_text_click(TextTarget::Source, (11, 12)), 3);
        assert_eq!(state.register_text_click(TextTarget::Source, (100, 100)), 1);
        assert_eq!(state.register_text_click(TextTarget::Chat, (12, 10)), 1);
    }

    #[test]
    fn opening_files_records_real_recent_paths() {
        let root = std::env::temp_dir().join(format!("pl-core-recent-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), "# a").unwrap();
        std::fs::write(root.join("b.md"), "# b").unwrap();
        let tree = vec![
            FileNode {
                name: "a.md".to_owned(),
                path: PathBuf::from("a.md"),
                is_dir: false,
                children: Vec::new(),
            },
            FileNode {
                name: "b.md".to_owned(),
                path: PathBuf::from("b.md"),
                is_dir: false,
                children: Vec::new(),
            },
        ];
        let mut state = AppState::default();
        state.set_file_tree(root.clone(), tree);

        state.open_tree_file(0);
        state.open_tree_file(1);
        let rows = state.recent_rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].path, PathBuf::from("b.md"));
        assert_eq!(rows[1].path, PathBuf::from("a.md"));

        state.open_recent_file(1);
        assert_eq!(state.recent_rows()[0].path, PathBuf::from("a.md"));
        assert_eq!(state.active_doc_path(), Some(root.join("a.md").as_path()));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recent_paths_follow_rename_and_delete() {
        let root =
            std::env::temp_dir().join(format!("pl-core-recent-path-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("old.md"), "# old").unwrap();
        let mut state = AppState::default();
        state.set_file_tree(
            root.clone(),
            vec![FileNode {
                name: "old.md".to_owned(),
                path: PathBuf::from("old.md"),
                is_dir: false,
                children: Vec::new(),
            }],
        );
        state.set_recent_paths(vec![PathBuf::from("old.md")]);
        assert_eq!(state.recent_rows()[0].path, PathBuf::from("old.md"));

        state.update_doc_paths(Path::new("old.md"), Some(Path::new("new.md")));
        std::fs::rename(root.join("old.md"), root.join("new.md")).unwrap();
        assert_eq!(state.recent_rows()[0].path, PathBuf::from("new.md"));

        state.update_doc_paths(Path::new("new.md"), None);
        assert!(state.recent_rows().is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn opened_doc_paths_and_titles_follow_relative_renames() {
        let root =
            std::env::temp_dir().join(format!("pl-core-doc-rename-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("old.md"), "# old").unwrap();
        let mut state = AppState::default();
        state.set_file_tree(root.clone(), Vec::new());
        state.docs.clear();
        state.tabs.clear();
        state.active_doc_key = 0;
        state.active_tab = 0;
        state.open_path(Path::new("old.md"));
        assert_eq!(state.docs[0].title, "old.md");
        assert_eq!(state.active_doc_path(), Some(root.join("old.md").as_path()));

        let id = state.docs[0].id;
        state.update_doc_paths(Path::new("old.md"), Some(Path::new("new.md")));
        assert_eq!(state.docs[0].id, id);
        assert_eq!(state.docs[0].title, "new.md");
        assert_eq!(
            state.docs[0].path.as_deref(),
            Some(root.join("new.md").as_path())
        );
        assert_eq!(state.active_doc_id(), Some(id));

        state.update_doc_paths(Path::new("new.md"), None);
        assert!(state.docs.is_empty());
        assert!(state.tabs.is_empty());
        assert!(state.editors.is_empty());
        assert_eq!(state.active_doc_id(), None);
        assert_eq!(state.searchable_active_doc(), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn deleted_file_leaves_no_ghost_docs_or_search_hits() {
        let root = std::env::temp_dir().join(format!("pl-core-doc-delete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("target.md"), "# Target\n\nUnique keyword\n").unwrap();
        let mut state = AppState::default();
        state.set_file_tree(root.clone(), Vec::new());
        state.open_path(Path::new("target.md"));
        let id = state.active_doc_id().unwrap();
        state.search.hits.push(SearchResult {
            hit: SearchHit {
                doc_id: Some(id),
                kind: SearchHitKind::Content,
                byte_start: 0,
                byte_end: 8,
                line: 0,
                col: 0,
            },
            title: "target.md".to_owned(),
            path: PathBuf::from("target.md"),
            snippet: SearchSnippet::default(),
        });
        state.update_doc_paths(Path::new("target.md"), None);
        assert!(state.docs.is_empty());
        assert!(state.search.hits.is_empty());
        assert!(state.related_items().is_empty());
        assert!(state.search_matches_in_active_doc().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn close_vault_clears_documents_tabs_editors_and_derived_state() {
        let mut state = state_with_mock_docs();
        state.open_doc(DocId(0));
        state.active_editor.insert_text("draft");
        state.note_recent_path(Path::new("note.md"));
        state.search.hits.push(SearchResult {
            hit: SearchHit {
                doc_id: Some(DocId(0)),
                kind: SearchHitKind::Content,
                byte_start: 0,
                byte_end: 5,
                line: 0,
                col: 0,
            },
            title: "note.md".to_owned(),
            path: PathBuf::from("note.md"),
            snippet: SearchSnippet::default(),
        });
        state.close_vault();
        assert!(state.docs.is_empty());
        assert!(state.tabs.is_empty());
        assert!(state.editors.is_empty());
        assert!(state.active_editor.source_str().is_empty());
        assert_eq!(state.active_doc_id(), None);
        assert!(state.recent_entries().is_empty());
        assert!(state.search.hits.is_empty());
        assert!(state.derived_cache.borrow().is_none());
    }

    #[test]
    fn reload_active_doc_refreshes_stashed_editor_for_same_doc_id() {
        let root = std::env::temp_dir().join(format!("pl-core-doc-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("shared.md"), "initial").unwrap();
        let mut state = AppState::default();
        state.set_file_tree(root.clone(), Vec::new());
        state.open_path(Path::new("shared.md"));
        let id = state.active_doc_id().unwrap();
        let revision = state.next_revision();
        state
            .editors
            .insert(TabTarget::Doc(id), Editor::from_source("stale", revision));
        std::fs::write(root.join("shared.md"), "updated").unwrap();
        assert!(state.reload_active_doc_from_disk());
        assert_eq!(state.active_editor.source_str(), "updated");
        assert_eq!(state.editors[&TabTarget::Doc(id)].source_str(), "updated");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recent_entries_are_capped_and_timestamped() {
        let mut state = AppState::default();
        let paths: Vec<PathBuf> = (0..9)
            .map(|index| PathBuf::from(format!("note-{index}.md")))
            .collect();
        state.set_recent_paths(paths);
        assert_eq!(state.recent_entries().len(), 7);

        state.note_recent_path(Path::new("note-8.md"));
        assert_eq!(state.recent_entries().len(), 7);
        assert_eq!(state.recent_entries()[0].path, PathBuf::from("note-8.md"));
        assert!(state.recent_entries()[0].opened_at > 0);
    }

    #[test]
    fn block_menu_tracks_anchor_and_convert_submenu() {
        let mut state = AppState::default();
        assert!(state.block_menu().is_none());

        state.open_block_menu((40, 60), 3, 12);
        let menu = state.block_menu().expect("menu should be open");
        assert_eq!(menu.anchor, (40, 60));
        assert_eq!((menu.block_start, menu.block_end), (3, 12));
        assert!(!menu.convert_open);

        state.set_block_convert_open(true);
        assert!(state.block_menu().unwrap().convert_open);
        state.close_block_menu();
        assert!(state.block_menu().is_none());
    }

    #[test]
    fn code_language_menu_tracks_anchor_and_block() {
        let mut state = AppState::default();
        assert!(state.code_language_menu().is_none());

        state.open_code_language_menu((52, 96), 128);
        let menu = state.code_language_menu().expect("menu should be open");
        assert_eq!(menu.anchor, (52, 96));
        assert_eq!(menu.block_start, 128);
        assert!(state.block_menu().is_none());

        state.close_code_language_menu();
        assert!(state.code_language_menu().is_none());
    }

    #[test]
    fn block_drag_distinguishes_click_from_move() {
        let mut state = AppState::default();
        state.begin_block_drag(2, 8, (100, 100));
        assert!(state.has_block_drag());
        assert_eq!(state.block_drag_source(), Some((2, 8)));
        assert!(!state.block_drag_moved());

        state.update_block_drag((102, 101));
        assert!(
            !state.block_drag_moved(),
            "movement within threshold should count as a click"
        );
        state.update_block_drag((104, 118));
        assert!(state.block_drag_moved());
        assert_eq!(state.block_drag_point(), Some((104, 118)));
        assert_eq!(state.finish_block_drag(), Some((2, 8)));
        assert!(!state.has_block_drag());
    }

    #[test]
    fn tab_drag_distinguishes_click_from_move() {
        let mut state = state_with_mock_docs();
        assert!(!state.has_tab_drag());

        state.begin_tab_drag(1, (100, 200));
        assert!(state.has_tab_drag());
        assert_eq!(state.tab_drag_source(), Some(1));
        assert!(!state.tab_drag_moved());
        assert_eq!(state.tab_drop_index(), None);

        state.update_tab_drag((103, 201), Some(2));
        assert!(
            !state.tab_drag_moved(),
            "movement within threshold should count as a click"
        );
        assert_eq!(state.tab_drop_index(), None);

        state.update_tab_drag((120, 202), Some(0));
        assert!(state.tab_drag_moved());
        assert_eq!(state.tab_drag_point(), Some((120, 202)));
        assert_eq!(state.tab_drop_index(), Some(0));

        state.update_tab_drag((130, 202), None);
        assert_eq!(
            state.tab_drop_index(),
            Some(0),
            "keep the last drop point when moving outside the tab bar"
        );
        assert_eq!(state.finish_tab_drag(), Some((1, true, 0)));
        assert!(!state.has_tab_drag());
    }

    #[test]
    fn reorder_tab_moves_target_and_keeps_active_tab() {
        let mut state = state_with_mock_docs();
        state.tabs = (0..4).map(|index| TabTarget::Doc(DocId(index))).collect();
        state.active_tab = 1;
        state.reorder_tab(1, 4);
        assert_eq!(
            state.tabs,
            vec![
                TabTarget::Doc(DocId(0)),
                TabTarget::Doc(DocId(2)),
                TabTarget::Doc(DocId(3)),
                TabTarget::Doc(DocId(1)),
            ]
        );
        assert_eq!(
            state.active_tab, 3,
            "active tab should follow the dragged tab"
        );

        state.reorder_tab(3, 0);
        assert_eq!(
            state.tabs,
            vec![
                TabTarget::Doc(DocId(1)),
                TabTarget::Doc(DocId(0)),
                TabTarget::Doc(DocId(2)),
                TabTarget::Doc(DocId(3)),
            ]
        );
        assert_eq!(state.active_tab, 0);

        state.active_tab = 3;
        state.reorder_tab(2, 4);
        assert_eq!(
            state.tabs,
            vec![
                TabTarget::Doc(DocId(1)),
                TabTarget::Doc(DocId(0)),
                TabTarget::Doc(DocId(3)),
                TabTarget::Doc(DocId(2)),
            ]
        );
        assert_eq!(
            state.active_tab, 2,
            "remaining tab indices should shift after a tab is dragged away"
        );

        let before = state.tabs.clone();
        state.reorder_tab(1, 2);
        assert_eq!(
            state.tabs, before,
            "dragging back to the original position produces no change"
        );
        state.reorder_tab(9, 0);
        assert_eq!(state.tabs, before, "out-of-range index produces no change");
    }

    #[test]
    fn related_excerpt_respects_utf8_boundaries() {
        let content = "# 测试 > 本文档用于全面测试 Markdown 编辑器的解析、渲染和编辑能力。 > 覆盖 CommonMark、GFM、扩展语法、HTML 和 LaTeX。";
        let excerpt = related_excerpt(content, Some("markdown"));
        assert!(excerpt.contains("Markdown"));
        assert!(excerpt.starts_with('…'));
        assert!(excerpt.ends_with('…'));
        assert_eq!(related_excerpt("短文本", None), "短文本");
    }
}
