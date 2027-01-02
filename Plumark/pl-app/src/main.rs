//! pl-app — Binary entry point: binds the rr-shell event loop and assembles the modules
//!
//! Keyboard, IME, wheel, and hit-region events are dispatched uniformly to the source or WYSIWYG pane.

// Start with the GUI subsystem so double-clicking the executable does not first pop up a Cmd window.
#![cfg_attr(windows, windows_subsystem = "windows")]

use pl_agent::{AgentEvent, AgentMode, AgentRequest, AgentResponse, LlmConfig as AgentLlmConfig};
use pl_canvas::Tool as CanvasTool;
use pl_core::{
    calendar::CalendarTaskDrag,
    ids,
    journals::JournalDate,
    mock::{self, ChatMessage, ChatMessageState},
    scrollbar_geometry,
    settings::{self, SettingControl, SettingId},
    AppState, ChatMode, EditorPane, EmojiTarget, LinkEditField, LinkInfo, ScrollTarget,
    SettingsCategory, SidePanelPage, Splitter, TabTarget, TableMenuContext, TextTarget,
    TreeDragOutcome, ViewMode,
};
use pl_markdown::{BlockContent, BlockKind, MarkdownCache};
use pl_view::source_editor::SourceLayoutCache;
use pl_view::wysiwyg::LayoutCache;
use rr_core::{scrollbar_click_scroll_y, Result, WidgetId};
use rr_frame::Frame;
use rr_input::{CursorKind, Event, FocusState};
use rr_shell::{
    run_with_setup, App, ResizeEdge, TextMeasurer, WindowAction, WindowConfig, WindowGeometry,
};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    time::{Duration, Instant},
};

/// Incremental events returned by background Agent tasks.
type AgentOutcome = AgentEvent;
/// Polling interval when background tasks are running.
const AGENT_POLL_INTERVAL: Duration = Duration::from_millis(120);

/// Delay after the last search query change before dispatching a background search pass.
const SEARCH_DEBOUNCE_DELAY: Duration = Duration::from_millis(90);
/// Maximum number of results returned by one search pass (within the search-result WidgetId range).
const SEARCH_RESULT_LIMIT: usize = 2000;

/// One incrementally delivered chunk of a background search pass. Only chunks whose
/// generation is current are applied on the main thread; `done` closes the pass.
struct SearchOutcome {
    generation: u64,
    results: Vec<pl_core::SearchResult>,
    /// File tree snapshot, attached to the first outcome of a pass only.
    file_tree: Option<Vec<pl_core::vault::FileNode>>,
    done: bool,
}

/// Run one search pass in a background thread: refresh the file tree on disk, then stream
/// result chunks as files are scanned so the UI shows matches before the pass completes.
fn spawn_search_worker(
    mut request: pl_search::SearchRequest,
    cancel: pl_search::SearchCancel,
    tx: Sender<SearchOutcome>,
) {
    std::thread::spawn(move || {
        let mut file_tree = if request.vault_root.as_os_str().is_empty() {
            None
        } else {
            let tree = pl_vault::scan_tree(&request.vault_root);
            let mut files = Vec::new();
            pl_vault::collect_file_paths(&tree, &mut files);
            request.files = files;
            Some(tree)
        };
        pl_search::search_stream_with(&request, &cancel, |results| {
            let _ = tx.send(SearchOutcome {
                generation: request.generation,
                results,
                file_tree: file_tree.take(),
                done: false,
            });
            pl_view::request_redraw();
        });
        let _ = tx.send(SearchOutcome {
            generation: request.generation,
            results: Vec::new(),
            file_tree: file_tree.take(),
            done: true,
        });
        pl_view::request_redraw();
    });
}

/// How long to wait after editing stops before writing to disk; each content change resets the timer.
const AUTO_SAVE_DELAY: Duration = Duration::from_millis(1000);

/// Maximum delay before flushing config/session changes made during a drag, in case no pointer-up arrives.
const PERSIST_DEBOUNCE_DELAY: Duration = Duration::from_millis(400);

/// Call the native Windows folder-picker dialog; return None when the user cancels.
#[cfg(windows)]
fn pick_folder() -> Option<PathBuf> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileDialog, IShellItem, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
        FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };

    unsafe fn show_picker() -> Option<PathBuf> {
        let dialog: IFileDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        dialog
            .SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR)
            .ok()?;
        dialog.Show(HWND::default()).ok()?;
        let item: IShellItem = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        Some(PathBuf::from(name.to_string().ok()?))
    }

    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let picked = show_picker();
        if initialized {
            CoUninitialize();
        }
        picked
    }
}

#[cfg(not(windows))]
fn pick_folder() -> Option<PathBuf> {
    None
}

/// Native Windows save/open dialog for canvas scene JSON; `save = true` shows a Save dialog.
#[cfg(windows)]
fn pick_canvas_json(save: bool) -> Option<PathBuf> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, FileSaveDialog, IFileDialog, IShellItem, FOS_FORCEFILESYSTEM,
        FOS_NOCHANGEDIR, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, SIGDN_FILESYSPATH,
    };

    unsafe fn show_picker(save: bool) -> Option<PathBuf> {
        let dialog: IFileDialog = if save {
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL).ok()?
        } else {
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?
        };
        let options = FOS_FORCEFILESYSTEM
            | FOS_NOCHANGEDIR
            | if save {
                FOS_OVERWRITEPROMPT
            } else {
                FOS_PATHMUSTEXIST
            };
        dialog.SetOptions(options).ok()?;
        dialog.Show(HWND::default()).ok()?;
        let item: IShellItem = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        Some(PathBuf::from(name.to_string().ok()?))
    }

    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let picked = show_picker(save);
        if initialized {
            CoUninitialize();
        }
        picked
    }
}

#[cfg(not(windows))]
fn pick_canvas_json(_save: bool) -> Option<PathBuf> {
    None
}

struct PlumarkApp {
    state: AppState,
    cache: MarkdownCache,
    layout_cache: LayoutCache,
    source_cache: SourceLayoutCache,
    saved_config_revision: u64,
    saved_session_revision: u64,
    saved_chat_history_revision: u64,
    /// Journal date to which `state.lines` is currently projected; None means journal editing is not active.
    journal_day: Option<usize>,
    /// Native window operation waiting for the shell to run after the next event.
    window_action: Option<WindowAction>,
    /// Time and position of the last title-bar press, used to detect double-click maximize.
    title_click: Option<(Instant, (i32, i32))>,
    /// Deadline for debounced autosave; None means there are no pending content changes.
    auto_save_deadline: Option<Instant>,
    /// Content version already included in the current debounce timer, used to detect new edits.
    auto_save_revision: u64,
    /// Deadline for the debounced config/session/chat-history write scheduled during pointer drags.
    persist_deadline: Option<Instant>,
    /// Sender and receiver for background Agent results; tasks report back only through the channel and never modify state directly.
    agent_tx: Sender<AgentOutcome>,
    agent_rx: Receiver<AgentOutcome>,
    /// Number of background tasks whose results have not been collected yet.
    agent_pending: usize,
    /// Polling time for background Agent results; it must be an absolute time, otherwise the event loop never reaches it.
    agent_poll_deadline: Option<Instant>,
    /// Window geometry synced by the shell, written to disk on exit and restored at next startup.
    window_geometry: pl_config::WindowGeometryState,
    /// Channel for background search results; worker threads never mutate application state directly.
    search_tx: Sender<SearchOutcome>,
    search_rx: Receiver<SearchOutcome>,
    /// Generation of the newest scheduled search; older outcomes are discarded.
    search_generation: u64,
    /// Generation whose result chunks are currently accumulated in `state.search.hits`.
    search_result_generation: u64,
    /// Shared cancellation signal checked by background passes.
    search_cancel: pl_search::SearchCancel,
    /// Debounce deadline before dispatching the scheduled search.
    search_deadline: Option<Instant>,
    /// Whether a background search worker is currently running.
    search_worker_running: bool,
    /// Request waiting for the current worker to finish; only the newest one is kept.
    search_pending: Option<pl_search::SearchRequest>,
}

/// List-conversion target in the context menu.
#[derive(Debug, Clone, Copy)]
enum ListKind {
    Ordered,
    Unordered,
    Task,
}

/// Length of the list marker at the start of a line; `trimmed` excludes indentation.
fn list_marker_len(trimmed: &str, kind: ListKind) -> Option<usize> {
    match kind {
        ListKind::Ordered => {
            let digits = trimmed
                .chars()
                .take_while(|character| character.is_ascii_digit())
                .count();
            (digits > 0 && trimmed[digits..].starts_with(". ")).then_some(digits + 2)
        }
        ListKind::Unordered => ["- ", "* ", "+ "].into_iter().find_map(|bullet| {
            let rest = trimmed.strip_prefix(bullet)?;
            (!rest.starts_with('[')).then_some(bullet.len())
        }),
        ListKind::Task => ["- ", "* ", "+ "].into_iter().find_map(|bullet| {
            let rest = trimmed.strip_prefix(bullet)?;
            if rest.starts_with("[ ] ") || rest.starts_with("[x] ") || rest.starts_with("[X] ") {
                Some(bullet.len() + 4)
            } else {
                None
            }
        }),
    }
}

/// Length of any Markdown list marker, used to replace the old marker when changing list type.
fn any_list_marker_len(trimmed: &str) -> Option<usize> {
    list_marker_len(trimmed, ListKind::Task)
        .or_else(|| list_marker_len(trimmed, ListKind::Ordered))
        .or_else(|| list_marker_len(trimmed, ListKind::Unordered))
}

/// List marker text; ordered lists are numbered by the current item's position.
fn list_prefix(kind: ListKind, number: usize) -> String {
    match kind {
        ListKind::Ordered => format!("{number}. "),
        ListKind::Unordered => "- ".to_owned(),
        ListKind::Task => "- [ ] ".to_owned(),
    }
}

/// Target types of the block menu's "Convert to" submenu, indexed in the same order as `ids::BLOCK_CONVERT_ITEMS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockConvertKind {
    Paragraph,
    Heading(u8),
    Bullet,
    Ordered,
    Task,
    Quote,
    Code,
}

fn block_convert_kind(index: usize) -> Option<BlockConvertKind> {
    Some(match index {
        0 => BlockConvertKind::Paragraph,
        1 => BlockConvertKind::Heading(1),
        2 => BlockConvertKind::Heading(2),
        3 => BlockConvertKind::Heading(3),
        4 => BlockConvertKind::Bullet,
        5 => BlockConvertKind::Ordered,
        6 => BlockConvertKind::Task,
        7 => BlockConvertKind::Quote,
        8 => BlockConvertKind::Code,
        _ => return None,
    })
}

/// Repeatedly strip leading quote, heading, and list markers and return the plain body text.
fn strip_block_markers(line: &str) -> &str {
    let mut rest = line.trim_start();
    loop {
        let next = if let Some(after) = rest.strip_prefix("> ") {
            Some(after.trim_start())
        } else if let Some(after) = rest.strip_prefix('>') {
            Some(after.trim_start())
        } else {
            let hashes = rest
                .chars()
                .take_while(|character| *character == '#')
                .count();
            if (1..=6).contains(&hashes) && rest[hashes..].starts_with(' ') {
                Some(rest[hashes..].trim_start())
            } else {
                any_list_marker_len(rest).map(|len| rest[len..].trim_start())
            }
        };
        match next {
            Some(value) if value.len() < rest.len() => rest = value,
            _ => break,
        }
    }
    rest
}

fn is_fence(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}

/// Fence delimiter and length of a fenced code-block line.
fn fence_marker(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let marker = trimmed.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let count = trimmed
        .chars()
        .take_while(|character| *character == marker)
        .count();
    (count >= 3).then_some((marker, count))
}

/// Fence that is open immediately before `offset`, so a selection starting inside a code block does not format its lines.
fn open_fence_before(source: &str, offset: usize) -> Option<(char, usize)> {
    let mut fence = None;
    let mut cursor = 0;
    while cursor < offset {
        let line_end = source[cursor..offset]
            .find('\n')
            .map_or(offset, |index| cursor + index);
        let line = &source[cursor..line_end];
        if let Some((marker, count)) = fence {
            if fence_marker(line).is_some_and(|(other, len)| other == marker && len >= count) {
                fence = None;
            }
        } else {
            fence = fence_marker(line);
        }
        cursor = line_end + 1;
    }
    fence
}

/// Build non-overlapping source edits that apply inline markers to each line of a multi-line selection.
///
/// Leading indentation, blockquote, heading, and list markers are preserved and fenced code
/// blocks are left untouched, so the resulting Markdown stays valid for every block. When
/// every non-empty line is already formatted, the markers are removed instead; mixed selections
/// are uniformly formatted.
fn multiline_markdown_edits(
    source: &str,
    start: usize,
    end: usize,
    prefix: &str,
    suffix: &str,
) -> Vec<(usize, usize, String)> {
    struct LineContent {
        start: usize,
        end: usize,
        unwrap_from: usize,
        unwrap_to: usize,
        wrapped: bool,
    }

    let mut lines = Vec::new();
    let mut fence = open_fence_before(source, start);
    let mut cursor = start;
    while cursor < end {
        let line_end = source[cursor..end]
            .find('\n')
            .map_or(end, |index| cursor + index);
        let crlf = line_end > cursor && source.as_bytes()[line_end - 1] == b'\r';
        let content_end = if crlf { line_end - 1 } else { line_end };
        let line = &source[cursor..content_end];
        if let Some((marker, count)) = fence {
            if fence_marker(line).is_some_and(|(other, len)| other == marker && len >= count) {
                fence = None;
            }
        } else if let Some(marker) = fence_marker(line) {
            fence = Some(marker);
        } else {
            let content_start = cursor + (line.len() - strip_block_markers(line).len());
            if content_start < content_end && !source[content_start..content_end].trim().is_empty()
            {
                let content = &source[content_start..content_end];
                let inner_wrapped = content.len() >= prefix.len() + suffix.len()
                    && content.starts_with(prefix)
                    && content.ends_with(suffix);
                let outer_wrapped = !inner_wrapped
                    && content_start.checked_sub(prefix.len()).is_some_and(|from| {
                        source.get(from..content_start) == Some(prefix)
                            && content_end
                                .checked_add(suffix.len())
                                .and_then(|to| source.get(content_end..to))
                                == Some(suffix)
                    });
                lines.push(LineContent {
                    start: content_start,
                    end: content_end,
                    unwrap_from: if outer_wrapped {
                        content_start - prefix.len()
                    } else {
                        content_start
                    },
                    unwrap_to: if outer_wrapped {
                        content_end + suffix.len()
                    } else {
                        content_end
                    },
                    wrapped: inner_wrapped || outer_wrapped,
                });
            }
        }
        cursor = if line_end < end { line_end + 1 } else { end };
    }

    let all_wrapped = !lines.is_empty() && lines.iter().all(|line| line.wrapped);
    lines
        .into_iter()
        .filter(|line| all_wrapped || !line.wrapped)
        .map(|line| {
            let content = &source[line.start..line.end];
            if all_wrapped {
                let inner = if content.len() >= prefix.len() + suffix.len()
                    && content.starts_with(prefix)
                    && content.ends_with(suffix)
                {
                    &content[prefix.len()..content.len() - suffix.len()]
                } else {
                    content
                };
                (line.unwrap_from, line.unwrap_to, inner.to_owned())
            } else {
                (line.start, line.end, format!("{prefix}{content}{suffix}"))
            }
        })
        .collect()
}

/// Rewrite each line of a block to the target type; code blocks are wrapped with their original language tag.
fn convert_block_lines(lines: &mut Vec<String>, first: usize, last: usize, kind: BlockConvertKind) {
    let language = lines[first..=last]
        .iter()
        .find(|line| is_fence(line))
        .map(|line| {
            line.trim_start()
                .trim_start_matches("```")
                .trim_start_matches("~~~")
                .trim()
                .to_owned()
        })
        .unwrap_or_default();
    let content: Vec<String> = lines[first..=last]
        .iter()
        .filter(|line| !is_fence(line))
        .map(|line| strip_block_markers(line).to_owned())
        .collect();
    let mut number = 1usize;
    let mut converted: Vec<String> = content
        .into_iter()
        .map(|line| {
            if line.is_empty() {
                return line;
            }
            match kind {
                BlockConvertKind::Paragraph | BlockConvertKind::Code => line,
                BlockConvertKind::Heading(level) => {
                    format!("{} {line}", "#".repeat(level as usize))
                }
                BlockConvertKind::Bullet => format!("- {line}"),
                BlockConvertKind::Ordered => {
                    let prefixed = format!("{number}. {line}");
                    number += 1;
                    prefixed
                }
                BlockConvertKind::Task => format!("- [ ] {line}"),
                BlockConvertKind::Quote => format!("> {line}"),
            }
        })
        .collect();
    if converted.is_empty() {
        converted.push(String::new());
    }
    if kind == BlockConvertKind::Code {
        converted.insert(0, format!("```{language}"));
        converted.push("```".to_owned());
    }
    lines.splice(first..=last, converted);
}

fn is_splitter_hit(hit: Option<WidgetId>) -> bool {
    matches!(
        hit,
        Some(ids::SIDEBAR_SPLITTER)
            | Some(ids::CHAT_SPLITTER)
            | Some(ids::CHAT_INPUT_RESIZER)
            | Some(ids::SPLIT_DIVIDER)
    )
}

/// Native window resize direction corresponding to a hit region.
fn resize_edge_for_hit(hit: Option<WidgetId>) -> Option<ResizeEdge> {
    match hit {
        Some(ids::RESIZE_TOP) => Some(ResizeEdge::Top),
        Some(ids::RESIZE_BOTTOM) => Some(ResizeEdge::Bottom),
        Some(ids::RESIZE_LEFT) => Some(ResizeEdge::Left),
        Some(ids::RESIZE_RIGHT) => Some(ResizeEdge::Right),
        Some(ids::RESIZE_TOP_LEFT) => Some(ResizeEdge::TopLeft),
        Some(ids::RESIZE_TOP_RIGHT) => Some(ResizeEdge::TopRight),
        Some(ids::RESIZE_BOTTOM_LEFT) => Some(ResizeEdge::BottomLeft),
        Some(ids::RESIZE_BOTTOM_RIGHT) => Some(ResizeEdge::BottomRight),
        _ => None,
    }
}

/// Cursor shape corresponding to a window edge.
fn resize_cursor(hit: Option<WidgetId>) -> Option<CursorKind> {
    match hit {
        Some(ids::RESIZE_TOP) | Some(ids::RESIZE_BOTTOM) => Some(CursorKind::NsResize),
        Some(ids::RESIZE_LEFT) | Some(ids::RESIZE_RIGHT) => Some(CursorKind::EwResize),
        Some(ids::RESIZE_TOP_LEFT) | Some(ids::RESIZE_BOTTOM_RIGHT) => Some(CursorKind::NwseResize),
        Some(ids::RESIZE_TOP_RIGHT) | Some(ids::RESIZE_BOTTOM_LEFT) => Some(CursorKind::NeswResize),
        _ => None,
    }
}

/// Extract session information from app state that must persist across launches; documents are represented by paths relative to the vault.
fn session_state(state: &AppState) -> pl_config::SessionState {
    let mut tabs = Vec::new();
    let mut tab_editors = Vec::new();
    for target in &state.tabs {
        let session_tab = match target {
            TabTarget::Journals => pl_config::SessionTab::Journals,
            TabTarget::Calendar => pl_config::SessionTab::Calendar,
            TabTarget::Doc(id) => {
                let Some(path) = state
                    .doc_by_id(*id)
                    .and_then(|doc| doc.path.as_deref())
                    .and_then(|path| path.strip_prefix(&state.vault_root).ok())
                else {
                    continue;
                };
                pl_config::SessionTab::Doc(path.to_path_buf())
            }
        };
        tabs.push(session_tab);
        // Only record editor state when the tab is actually persisted, keeping `tab_editors` aligned with `tabs`.
        if let Some(editor) = state.editor_for_tab(*target) {
            tab_editors.push(pl_config::TabEditorState {
                source_cursor: editor.document_offset(),
                wysiwyg_cursor: editor.wysiwyg_cursor,
                doc_scroll_y: editor.doc_scroll_y,
                wysiwyg_scroll_y: editor.wysiwyg_scroll_y,
            });
        } else {
            tab_editors.push(pl_config::TabEditorState::default());
        }
    }
    pl_config::SessionState {
        tabs,
        tab_editors,
        active_tab: state.active_tab,
        sidebar_collapsed: state.sidebar_collapsed,
        chat_collapsed: state.chat_collapsed,
        sidebar_width: state.preferred_sidebar_width(),
        chat_width: state.preferred_chat_width(),
        side_panel_page: state.side_panel_page,
        view_mode: state.mode,
        source_cursor: state.document_offset(),
        wysiwyg_cursor: state.active_editor.wysiwyg_cursor,
        doc_scroll_y: state.active_editor.doc_scroll_y,
        wysiwyg_scroll_y: state.active_editor.wysiwyg_scroll_y,
        tree_root_expanded: state.is_tree_root_expanded(),
        expanded_dirs: state.expanded_tree_dirs(),
        recent: state.recent_entries().to_vec(),
    }
}

fn session_revision(session: &pl_config::SessionState) -> u64 {
    let mut hasher = DefaultHasher::new();
    pl_config::render_session(session).hash(&mut hasher);
    hasher.finish()
}

fn chat_history_revision(history: &pl_core::ChatHistoryState) -> u64 {
    let mut hasher = DefaultHasher::new();
    pl_config::render_chat_history(history).hash(&mut hasher);
    hasher.finish()
}

/// Load the current vault's chat history and restore the session that was in progress.
fn restore_chat_history(state: &mut AppState) {
    let history = pl_config::load_chat_history(&state.vault_root);
    state.restore_chat_history(history);
}

/// Restore the collapsed state and widths of the left and right columns; apply this on all session branches, including when there are no tabs.
fn restore_panel_state(state: &mut AppState, session: &pl_config::SessionState) {
    state.sidebar_collapsed = session.sidebar_collapsed;
    state.chat_collapsed = session.chat_collapsed;
    state.side_panel_page = session.side_panel_page;
    state.restore_panel_widths(session.sidebar_width, session.chat_width);
}

/// Restore the last session; open Journals by default when there are no tabs to restore.
fn restore_session(state: &mut AppState, session: pl_config::SessionState) {
    restore_panel_state(state, &session);
    let limit = state.recent_limit();
    let recent = session
        .recent
        .iter()
        .take(limit)
        .map(|entry| (entry.path.clone(), entry.opened_at))
        .collect();
    state.set_recent_entries(recent);
    if state.vault_root.as_os_str().is_empty() {
        // With no folder open, expand the empty-state group by default and do not restore file tabs.
        state.set_tree_state(true, Vec::new());
        state.set_mode(session.view_mode);
        return;
    }
    // When switching vaults, clear the old documents and tabs so nothing from the previous vault leaks into the new session.
    state.clear_vault_documents();
    state.set_tree_state(session.tree_root_expanded, session.expanded_dirs);
    if session.tabs.is_empty() {
        state.open_journals();
        return;
    }
    for tab in session.tabs {
        match tab {
            pl_config::SessionTab::Doc(path) => {
                if state.vault_root.join(&path).is_file() {
                    state.open_path(&path);
                }
            }
            pl_config::SessionTab::Journals => {
                state.open_journals();
            }
            pl_config::SessionTab::Calendar => {
                state.open_calendar();
            }
        }
    }
    if state.tabs.is_empty() {
        state.open_journals();
        return;
    }
    state.activate_tab(session.active_tab.min(state.tabs.len() - 1));
    state.set_mode(session.view_mode);
    if !session.tab_editors.is_empty() {
        for (index, target) in state.tabs.clone().into_iter().enumerate() {
            let Some(saved) = session.tab_editors.get(index) else {
                continue;
            };
            let Some(editor) = state.editor_for_tab_mut(target) else {
                continue;
            };
            let source_len = editor.source_text().len();
            let cursor = if editor.active_pane == EditorPane::Wysiwyg {
                saved.wysiwyg_cursor
            } else {
                saved.source_cursor
            };
            editor.set_document_cursor(cursor.min(source_len), false);
            editor.doc_scroll_y = saved.doc_scroll_y.max(0);
            editor.wysiwyg_scroll_y = saved.wysiwyg_scroll_y.max(0);
        }
        return;
    }
    let source_len = state.source_text().len();
    let cursor = if state.active_editor.active_pane == EditorPane::Wysiwyg {
        session.wysiwyg_cursor
    } else {
        session.source_cursor
    };
    state.set_document_cursor(cursor.min(source_len), false);
    state.active_editor.doc_scroll_y = session.doc_scroll_y.max(0);
    state.active_editor.wysiwyg_scroll_y = session.wysiwyg_scroll_y.max(0);
}

fn pane_id(pane: EditorPane) -> WidgetId {
    match pane {
        EditorPane::Source => ids::EDITOR,
        EditorPane::Wysiwyg => ids::WYSIWYG_PANE,
    }
}

/// Focus widget corresponding to a text target; the context menu must return focus to it after execution.
fn pane_id_for_target(target: TextTarget) -> WidgetId {
    match target {
        TextTarget::Source => ids::EDITOR,
        TextTarget::Wysiwyg => ids::WYSIWYG_PANE,
        TextTarget::Chat => ids::CHAT_INPUT,
        TextTarget::ChatMessage(index) => ids::chat_message(index),
        TextTarget::Input(id) => id,
    }
}

fn text_target(id: WidgetId) -> Option<TextTarget> {
    match id {
        ids::EDITOR => Some(TextTarget::Source),
        ids::WYSIWYG_PANE => Some(TextTarget::Wysiwyg),
        ids::CHAT_INPUT => Some(TextTarget::Chat),
        _ if ids::code_block_hover_offset(id).is_some() => Some(TextTarget::Wysiwyg),
        _ => ids::chat_message_index(id).map(TextTarget::ChatMessage),
    }
}

fn scroll_target(id: WidgetId) -> Option<ScrollTarget> {
    match id {
        ids::DOC_SCROLL => Some(ScrollTarget::Doc),
        ids::WYSIWYG_SCROLL => Some(ScrollTarget::Wysiwyg),
        ids::CHAT_SCROLL => Some(ScrollTarget::Chat),
        ids::TREE_SCROLL => Some(ScrollTarget::Tree),
        ids::JOURNALS_SCROLL => Some(ScrollTarget::Journals),
        ids::SEARCH_SCROLL => Some(ScrollTarget::Search),
        ids::SLASH_MENU_SCROLL => Some(ScrollTarget::SlashMenu),
        _ => None,
    }
}

/// Get the link's display text from the current source; if the source changed, fall back to the recorded text range.
fn link_label<'a>(source: &'a str, link: &LinkInfo) -> &'a str {
    let start = link.label.start.min(source.len());
    let end = link.label.end.min(source.len()).max(start);
    source.get(start..end).unwrap_or("")
}

fn escape_link_label(value: &str) -> String {
    value.replace('\\', "\\\\").replace(']', "\\]")
}

fn escape_link_destination(value: &str) -> String {
    let escaped = value.replace(')', "%29");
    if escaped.chars().any(char::is_whitespace) {
        format!("<{}>", escaped)
    } else {
        escaped
    }
}

/// Line index of the table divider row inside a table block.
const TABLE_DIVIDER_LINE: usize = 1;

/// Byte range of cell `col`'s text within a table line (whitespace-trimmed), or `None`
/// when the line has fewer cells.
fn table_cell_range(line: &str, col: usize) -> Option<(usize, usize)> {
    let trimmed = line.trim();
    let base = line.len() - trimmed.len();
    let inner = trimmed.strip_prefix('|')?;
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    // Cell content starts one byte past the leading '|' of `trimmed`.
    let mut cell_start = 1usize;
    let mut chars = inner.char_indices().peekable();
    while let Some((byte, character)) = chars.next() {
        if character == '\\' && chars.peek().copied().map(|(_, next)| next) == Some('|') {
            chars.next();
            continue;
        }
        if character == '|' {
            ranges.push((cell_start, byte + 1));
            cell_start = byte + 2;
        }
    }
    ranges.push((cell_start, inner.len() + 1));
    let (start, end) = *ranges.get(col)?;
    let text = &trimmed[start..end];
    let lead = text.len() - text.trim_start().len();
    let trail = text.len() - text.trim_end().len();
    Some((base + start + lead, base + end - trail))
}

/// Map the clicked cell to its position after a table operation, so the caret can follow
/// the cell content. Deleted cells fall back to the nearest surviving position.
fn map_cell_after_operation(
    row: usize,
    col: usize,
    operation: usize,
    columns: usize,
    body_rows_after: usize,
) -> (usize, usize) {
    match operation {
        // Header clicks insert the new row below the header, so the header cell stays put.
        0 => (if row == 0 { 0 } else { row + 1 }, col),
        1 => (row, col),
        2 => (row, col + 1),
        3 => (row, col),
        4 => (
            if row == 0 {
                0
            } else {
                row.min(body_rows_after)
            },
            col.min(columns.saturating_sub(1)),
        ),
        5 => (row, col.min(columns.saturating_sub(2))),
        _ => (row, col),
    }
}

/// Byte offset relative to the table block start where the caret should land so it stays
/// in the clicked cell after the operation; `None` falls back to the block start.
fn table_caret_offset(
    old_lines: &[&str],
    new_lines: &[String],
    table: TableMenuContext,
    operation: usize,
    columns: usize,
) -> Option<usize> {
    if new_lines.is_empty() {
        return None;
    }
    let body_rows_after = new_lines.len().saturating_sub(2);
    let (row, col) =
        map_cell_after_operation(table.row, table.col, operation, columns, body_rows_after);
    let new_line_index = if row == 0 {
        0
    } else {
        (row + 1).min(new_lines.len() - 1)
    };
    let (cell_start, cell_end) = table_cell_range(&new_lines[new_line_index], col)?;
    // Keep the caret's offset within the old cell content, clamped to the mapped cell.
    let caret_in_block = table.caret.saturating_sub(table.block_start);
    let old_line_index = if table.row == 0 {
        0
    } else {
        (table.row + 1).min(old_lines.len().saturating_sub(1))
    };
    let relative = old_lines
        .get(old_line_index)
        .and_then(|line| table_cell_range(line, table.col))
        .map(|(old_start, old_end)| {
            let old_line_offset: usize = old_lines[..old_line_index]
                .iter()
                .map(|line| line.len())
                .sum::<usize>()
                + old_line_index;
            caret_in_block.clamp(old_start + old_line_offset, old_end + old_line_offset)
                - (old_start + old_line_offset)
        })
        .unwrap_or(0);
    let new_line_offset: usize = new_lines[..new_line_index]
        .iter()
        .map(|line| line.len())
        .sum::<usize>()
        + new_line_index;
    Some(new_line_offset + cell_start + relative.min(cell_end - cell_start))
}

/// Rewrite a table block's lines for a context-menu operation, in the order of
/// `pl_core::ids::CONTEXT_MENU_TABLE_ITEMS`. Returns `None` for malformed tables;
/// an empty result means the whole table was removed.
fn edit_table_lines(
    lines: &[&str],
    table: TableMenuContext,
    operation: usize,
) -> Option<Vec<String>> {
    if lines.len() < 2 {
        return None;
    }
    let is_table_line = |line: &str| line.trim_start().starts_with('|');
    if !is_table_line(lines[0]) || !is_table_line(lines[TABLE_DIVIDER_LINE]) {
        return None;
    }
    let columns = split_table_cells(lines[TABLE_DIVIDER_LINE]).len();
    if columns == 0 {
        return None;
    }
    match operation {
        0 => {
            // Keep the header/divider pair intact, so a click on the header inserts
            // the new row as the first body row instead.
            let at = match table.row {
                0 => TABLE_DIVIDER_LINE + 1,
                row => (row + 1).min(lines.len() - 1),
            };
            let mut result: Vec<String> = lines.iter().map(|value| (*value).to_owned()).collect();
            result.insert(at, join_table_cells(&vec![String::new(); columns]));
            Some(result)
        }
        1 => {
            let at = match table.row {
                0 => TABLE_DIVIDER_LINE + 1,
                row => (row + 2).min(lines.len()),
            };
            let mut result: Vec<String> = lines.iter().map(|value| (*value).to_owned()).collect();
            result.insert(at, join_table_cells(&vec![String::new(); columns]));
            Some(result)
        }
        2 => insert_table_column(lines, table.col, columns, false),
        3 => insert_table_column(lines, table.col, columns, true),
        4 => delete_table_row(lines, table.row),
        5 => delete_table_column(lines, table.col),
        _ => None,
    }
}

/// Insert an empty column at `col` (or after it when `right`); the divider gains a `---` cell.
fn insert_table_column(
    lines: &[&str],
    col: usize,
    columns: usize,
    right: bool,
) -> Option<Vec<String>> {
    let insert_at = if right { col + 1 } else { col };
    let mut result = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let mut cells = split_table_cells(line);
        let cell = if index == TABLE_DIVIDER_LINE && cells.len() == columns {
            "---".to_owned()
        } else {
            String::new()
        };
        cells.insert(insert_at.min(cells.len()), cell);
        result.push(join_table_cells(&cells));
    }
    Some(result)
}

/// Delete the clicked row; deleting the header also removes the divider and promotes
/// the first body row to header, and a table reduced to header + divider is removed entirely.
fn delete_table_row(lines: &[&str], row: usize) -> Option<Vec<String>> {
    if row == 0 {
        if lines.len() <= 2 {
            return Some(Vec::new());
        }
        let mut result: Vec<String> = lines
            .iter()
            .skip(2)
            .map(|value| (*value).to_owned())
            .collect();
        result.insert(1, lines[TABLE_DIVIDER_LINE].to_owned());
        Some(result)
    } else {
        let at = (row + 1).min(lines.len() - 1);
        Some(
            lines
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != at)
                .map(|(_, value)| (*value).to_owned())
                .collect(),
        )
    }
}

/// Delete the clicked column from every line; deleting the last column removes the whole table.
fn delete_table_column(lines: &[&str], col: usize) -> Option<Vec<String>> {
    let mut result = Vec::with_capacity(lines.len());
    for line in lines {
        let mut cells = split_table_cells(line);
        if cells.len() <= 1 {
            return Some(Vec::new());
        }
        cells.remove(col.min(cells.len() - 1));
        result.push(join_table_cells(&cells));
    }
    Some(result)
}

/// Split a table line into trimmed cell texts, treating `\|` as a literal pipe.
fn split_table_cells(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = trimmed.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\\' {
            if chars.peek() == Some(&'|') {
                current.push('|');
                chars.next();
            } else {
                current.push(character);
            }
        } else if character == '|' {
            cells.push(current.trim().to_owned());
            current = String::new();
        } else {
            current.push(character);
        }
    }
    cells.push(current.trim().to_owned());
    cells
}

/// Join cell texts back into a single-line markdown table row.
fn join_table_cells(cells: &[String]) -> String {
    let mut line = String::from("|");
    for cell in cells {
        line.push(' ');
        line.push_str(cell);
        line.push_str(" |");
    }
    line
}

/// Open an external link with the system's default handler; the Windows backend uses `rundll32` to avoid shell parsing of the address.
fn launch_external_link(url: &str) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("rundll32")
            .arg("url.dll,FileProtocolHandler")
            .arg(url)
            .spawn()
            .is_ok()
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .is_ok()
    }
}

/// Byte offset where a `/` would be inserted at the start of the current line's content
/// (only indentation or a block marker before it), or `None` if no selection or IME preedit is active.
fn slash_line_start(state: &AppState) -> Option<usize> {
    if state.active_editor.selection.is_some() || !state.active_editor.wysiwyg_preedit.is_empty() {
        return None;
    }
    let source = state.source_text();
    let offset = state.active_editor.wysiwyg_cursor;
    if offset > source.len() || !source.is_char_boundary(offset) {
        return None;
    }
    let (line, _) = state.line_col_from_byte(offset);
    let line_start = state.byte_from_line_col(line, 0);
    pl_core::is_slash_trigger_prefix(&source[line_start..offset]).then_some(offset)
}

fn is_modifier_key(key: &str) -> bool {
    matches!(
        key,
        "Shift"
            | "ShiftLeft"
            | "ShiftRight"
            | "Control"
            | "ControlLeft"
            | "ControlRight"
            | "Alt"
            | "AltLeft"
            | "AltRight"
            | "Meta"
            | "Super"
            | "MetaLeft"
            | "MetaRight"
    )
}

impl App for PlumarkApp {
    fn draw(
        &self,
        frame: &mut Frame,
        scratch: &mut Frame,
        focus: &FocusState,
        measurer: &mut dyn TextMeasurer,
        dpi_scale: f32,
    ) {
        let language = pl_i18n::Language::from_index(self.state.settings.values.language);
        pl_i18n::set_language(language);
        pl_view::draw(
            &self.state,
            frame,
            scratch,
            focus,
            &self.cache,
            &self.layout_cache,
            &self.source_cache,
            measurer,
            dpi_scale,
        );
    }

    fn cursor(&self) -> CursorKind {
        if self.state.mode == ViewMode::Canvas {
            let canvas = &self.state.canvas;
            let point = [self.state.pointer.0 as f64, self.state.pointer.1 as f64];
            if matches!(canvas.drag, pl_canvas::CanvasDrag::Pan { .. })
                || canvas.tool == CanvasTool::Hand
                || canvas.space_held
            {
                return CursorKind::Grabbing;
            }
            if canvas.resize_handle_at(point).is_some() {
                return CursorKind::NwseResize;
            }
            if canvas.text_editor().is_some()
                || canvas.link_editor().is_some()
                || canvas.tool == CanvasTool::Text
            {
                return CursorKind::Text;
            }
        }
        if let Some(kind) = resize_cursor(self.state.hovered()) {
            return kind;
        }
        if self.state.dragging_tree() || self.state.calendar().task_drag().is_some() {
            CursorKind::Grabbing
        } else if self.state.hovered() == Some(ids::CHAT_INPUT_RESIZER)
            || self.state.dragging_chat_input_resize()
        {
            CursorKind::NsResize
        } else if self.state.show_resize_cursor() {
            CursorKind::EwResize
        } else if self.state.dragging_text().is_some()
            || matches!(
                self.state.hovered(),
                Some(ids::EDITOR)
                    | Some(ids::WYSIWYG_PANE)
                    | Some(ids::CHAT_INPUT)
                    | Some(ids::JOURNALS_PANE)
                    | Some(ids::SETTINGS_LLM_BASE_URL)
                    | Some(ids::SETTINGS_LLM_API_KEY)
                    | Some(ids::SETTINGS_LLM_MODEL)
                    | Some(ids::SETTINGS_SEARCH_INPUT)
            )
        {
            CursorKind::Text
        } else {
            CursorKind::Default
        }
    }

    /// Return whether an event changed what is drawn. Mouse movement skips a full repaint only when the hit item is unchanged and no drag is active;
    /// drawing such as hover backgrounds depends on `AppState::hovered`, so a changed hit item must trigger a repaint.
    fn event(
        &mut self,
        event: Event,
        focus: &mut FocusState,
        hit: Option<WidgetId>,
        measurer: &mut dyn TextMeasurer,
    ) -> bool {
        let dragging = self.state.has_tree_drag()
            || self.state.has_block_drag()
            || self.state.has_tab_drag()
            || self.state.calendar().task_drag().is_some()
            || self.state.dragging_text().is_some()
            || self.state.dragging_scroll().is_some()
            || self.state.dragging_splitter().is_some()
            || self.state.dragging_chat_input_resize()
            || self.state.settings.dragging_input.is_some()
            || self.state.canvas.drag.is_active()
            || self.state.canvas.opacity_drag;
        let pointer_move = matches!(event, Event::PointerMove { .. });
        let is_wheel = matches!(event, Event::Wheel { .. });
        let hovered = self.state.hovered();
        let editor_cursor_before = (
            self.state.active_editor.active_pane,
            self.state.active_editor.cursor_line,
            self.state.active_editor.cursor_col,
            self.state.active_editor.wysiwyg_cursor,
            self.state.active_editor.doc_revision,
            self.state.active_doc_key,
        );
        let editor_target_before = self.state.active_editor_target;
        // Pure hovering does not change the journal body; skipping the projection avoids copying the whole source on every move.
        if !pointer_move || dragging {
            self.sync_journal_day();
        }
        self.dispatch_event(event, focus, hit, measurer);
        self.state.enforce_undo_budget();
        let editor_cursor_after = (
            self.state.active_editor.active_pane,
            self.state.active_editor.cursor_line,
            self.state.active_editor.cursor_col,
            self.state.active_editor.wysiwyg_cursor,
            self.state.active_editor.doc_revision,
            self.state.active_doc_key,
        );
        // A tab switch installs a different Editor with its own scroll position; do not
        // override it with a scroll-to-caret pass triggered by the changed cursor fields.
        if editor_cursor_before != editor_cursor_after
            && !is_wheel
            && self.state.active_editor_target == editor_target_before
            && self.state.dragging_text().is_none()
            && self.state.dragging_scroll().is_none()
        {
            let scroll_before = (
                self.state.active_editor.doc_scroll_y,
                self.state.active_editor.wysiwyg_scroll_y,
            );
            if pl_view::ensure_editor_cursor_visible(
                &mut self.state,
                &self.cache,
                &self.layout_cache,
                &self.source_cache,
                measurer,
            ) && self.state.mode == ViewMode::Split
            {
                let changed = if self.state.active_editor.doc_scroll_y != scroll_before.0 {
                    ScrollTarget::Doc
                } else {
                    ScrollTarget::Wysiwyg
                };
                self.sync_split_scroll(changed, measurer);
            }
        }
        if !pointer_move || dragging {
            self.sync_journal_day();
        }
        if pointer_move {
            // Dragging resizes splitters or scrolls panes, which changes session state.
            // Avoid full serialization/hashing and disk writes on every move; the drag end
            // (pointer up) commits once, and this deadline flushes if pointer up is missed.
            if dragging {
                self.persist_deadline = Some(Instant::now() + PERSIST_DEBOUNCE_DELAY);
            }
        } else {
            self.persist_state();
            self.persist_deadline = None;
        }
        self.track_auto_save();
        let search_changed = self.drain_search_results();
        !pointer_move || dragging || self.state.hovered() != hovered || search_changed
    }

    fn take_window_action(&mut self) -> Option<WindowAction> {
        self.window_action.take()
    }

    fn set_window_maximized(&mut self, maximized: bool) {
        self.state.window_maximized = maximized;
    }

    fn set_window_geometry(&mut self, geometry: WindowGeometry) {
        self.state.window_maximized = geometry.maximized;
        self.window_geometry = pl_config::WindowGeometryState {
            width: geometry.width,
            height: geometry.height,
            position: geometry.position,
            maximized: geometry.maximized,
        };
    }

    fn next_deadline(&self) -> Option<Instant> {
        let mut deadline = self.auto_save_deadline;
        if let Some(persist) = self.persist_deadline {
            deadline = Some(deadline.map_or(persist, |value| value.min(persist)));
        }
        if let Some(poll) = self.agent_poll_deadline {
            deadline = Some(deadline.map_or(poll, |value| value.min(poll)));
        }
        if let Some(search) = self.search_deadline {
            deadline = Some(deadline.map_or(search, |value| value.min(search)));
        }
        deadline
    }

    fn tick(&mut self, now: Instant) -> bool {
        let mut changed = self.drain_agent_results();
        changed |= self.drain_search_results();
        if self.search_deadline.is_some_and(|deadline| now >= deadline) {
            self.dispatch_search();
        }
        if changed {
            self.persist_chat_history();
        }
        if self.agent_pending == 0 {
            self.agent_poll_deadline = None;
        } else if self
            .agent_poll_deadline
            .map_or(true, |deadline| now >= deadline)
        {
            self.agent_poll_deadline = Some(now + AGENT_POLL_INTERVAL);
        }
        if self
            .persist_deadline
            .is_some_and(|deadline| now >= deadline)
        {
            self.persist_deadline = None;
            self.persist_state();
        }
        if self
            .auto_save_deadline
            .is_some_and(|deadline| now >= deadline)
        {
            self.flush();
        }
        changed
    }

    fn flush(&mut self) {
        self.auto_save_deadline = None;
        self.persist_deadline = None;
        if let Some(day_index) = self.journal_day {
            if self.state.is_journals_active() {
                self.sync_journal_day();
            }
            self.flush_journal_day(day_index);
        }
        self.state.save_current_doc();
        self.persist_state();
    }
}

impl PlumarkApp {
    /// Convert the LLM settings in the settings panel into the snapshot needed by the Agent runtime.
    fn agent_llm_config(&self) -> AgentLlmConfig {
        let llm = &self.state.settings.values.llm;
        AgentLlmConfig {
            base_url: llm.base_url.clone(),
            api_key: llm.api_key.clone(),
            model: llm.model.clone(),
            timeout_secs: 60,
        }
    }

    /// Submit chat input and run the Agent on a background thread; empty input starts no task.
    fn submit_chat(&mut self) -> Option<String> {
        let question = self.state.send_chat()?;
        let mode = match self.state.chat_mode {
            ChatMode::Qa => AgentMode::Qa,
            ChatMode::Agent => AgentMode::Agent,
        };
        // Exclude the user message just inserted and the Pending assistant message so the question is not duplicated in the context.
        let history_end = self.state.chat_messages.len().saturating_sub(2);
        let history: Vec<ChatMessage> = self.state.chat_messages[..history_end]
            .iter()
            .filter(|message| {
                message.state == ChatMessageState::Done && !message.text.trim().is_empty()
            })
            .cloned()
            .collect();
        let request = AgentRequest {
            mode,
            question: question.clone(),
            history,
            vault_root: self.state.vault_root.clone(),
            config: self.agent_llm_config(),
        };
        let tx = self.agent_tx.clone();
        self.agent_pending = self.agent_pending.saturating_add(1);
        self.agent_poll_deadline = Some(Instant::now() + AGENT_POLL_INTERVAL);
        std::thread::spawn(move || {
            let emit = |event: AgentEvent| {
                let _ = tx.send(event);
            };
            pl_agent::runtime::run_stream(request, &emit);
        });
        Some(question)
    }

    /// Collect background task results; application state is modified only on the main thread.
    fn drain_agent_results(&mut self) -> bool {
        let mut changed = false;
        let mut grew = false;
        loop {
            match self.agent_rx.try_recv() {
                Ok(AgentEvent::Delta(text)) => {
                    grew |= self.state.append_chat_delta(&text);
                    changed = true;
                }
                Ok(AgentEvent::Tool(line)) => {
                    grew |= self.state.append_chat_tool(line);
                    changed = true;
                }
                Ok(AgentEvent::Done(response)) => {
                    self.agent_pending = self.agent_pending.saturating_sub(1);
                    if response.wrote_files {
                        self.refresh_after_agent_write(&response);
                    }
                    self.state
                        .complete_chat(response.text, response.tool_log, false);
                    changed = true;
                }
                Ok(AgentEvent::Failed(error)) => {
                    self.agent_pending = self.agent_pending.saturating_sub(1);
                    self.state.complete_chat(error.message(), Vec::new(), true);
                    changed = true;
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
        if grew {
            self.state.scroll_chat_to_bottom();
        }
        changed
    }

    /// Refresh the file tree after the Agent writes files; if the current document was rewritten, reload it to avoid stale content being written back.
    fn refresh_after_agent_write(&mut self, response: &AgentResponse) {
        if self.state.vault_root.as_os_str().is_empty() {
            return;
        }
        let tree = pl_vault::scan_tree(&self.state.vault_root);
        self.state.refresh_file_tree(tree);
        self.invalidate_layouts();
        let root = self.state.vault_root.clone();
        let Some(active) = self.state.active_doc_path().map(Path::to_path_buf) else {
            return;
        };
        let Ok(relative) = active.strip_prefix(&root) else {
            return;
        };
        if response
            .written_paths
            .iter()
            .any(|path| Path::new(path) == relative)
        {
            self.state.reload_active_doc_from_disk();
        }
    }

    /// Left-button press on the custom title bar: window buttons, edge resizing, dragging, and double-click maximize.
    /// Return true to indicate the event was consumed and is not passed to ordinary widgets.
    fn handle_title_bar_pointer_down(&mut self, hit: Option<WidgetId>, point: (i32, i32)) -> bool {
        if let Some(edge) = resize_edge_for_hit(hit) {
            self.window_action = Some(WindowAction::Resize(edge));
            return true;
        }
        match hit {
            Some(ids::WINDOW_MINIMIZE) => {
                self.window_action = Some(WindowAction::Minimize);
            }
            Some(ids::WINDOW_MAXIMIZE) => {
                self.window_action = Some(WindowAction::ToggleMaximize);
            }
            Some(ids::WINDOW_CLOSE) => {
                self.window_action = Some(WindowAction::Close);
            }
            Some(ids::TITLE_BAR) => {
                let now = Instant::now();
                let double_click = self.title_click.is_some_and(|(at, origin)| {
                    now.duration_since(at) < Duration::from_millis(500)
                        && (origin.0 - point.0).abs() < 8
                        && (origin.1 - point.1).abs() < 8
                });
                if double_click {
                    self.title_click = None;
                    self.window_action = Some(WindowAction::ToggleMaximize);
                } else {
                    self.title_click = Some((now, point));
                    self.window_action = Some(WindowAction::Drag);
                }
            }
            _ => return false,
        }
        true
    }

    /// Project the active date's body into the shared source so journal editing reuses the single-file Markdown editor pipeline.
    fn project_journal_day(&mut self) {
        let Some(journals) = self.state.journals() else {
            self.journal_day = None;
            return;
        };
        let day_index = journals.active;
        let Some(day) = journals.active_day() else {
            self.journal_day = None;
            return;
        };
        let body = day.body.text.clone();
        let cursor = day.body.cursor;
        let selection = day.body.selection;
        let preedit = day.body.preedit.clone();

        let mut lines: Vec<String> = body.split('\n').map(str::to_owned).collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        let virtual_index = pl_view::journals::doc_index(&self.state, day_index);
        self.state.active_editor.lines = lines.into();
        self.state.bump_doc_revision();
        self.state.active_doc_key = virtual_index;
        self.state.clear_edit_history();
        self.state.set_document_cursor(cursor, false);
        if let Some(selection) = selection {
            self.state
                .select_document_range(selection.start(), selection.end());
        }
        self.state.active_editor.wysiwyg_preedit = preedit;
        self.state.active_editor.editor_preedit.clear();
        self.journal_day = Some(day_index);
    }

    /// Project the active journal date after session restore so Journals opened at startup is immediately editable.
    /// Without this step, input goes only into the empty shared source and is never synced to the journal body.
    fn prepare_journal_editing(&mut self) {
        if self.state.is_journals_active() {
            self.project_journal_day();
        }
    }

    /// Reset the debounce timer when the content version changes; cancel the pending save when autosave is off.
    fn track_auto_save(&mut self) {
        if !self.state.settings.values.auto_save {
            self.auto_save_deadline = None;
            return;
        }
        let revision = self.state.active_editor.content_revision;
        if revision != self.auto_save_revision {
            self.auto_save_revision = revision;
            self.auto_save_deadline = Some(Instant::now() + AUTO_SAVE_DELAY);
        }
    }

    /// Write the body of the given date to disk.
    fn flush_journal_day(&mut self, day_index: usize) {
        if let Some(day) = self
            .state
            .journals_mut()
            .and_then(|journals| journals.days.get(day_index))
        {
            let _ = day.save();
        }
    }

    /// Write the shared source back to the current date and sync the caret, selection, and pre-edit text; disk writes are handled by the debounce task.
    fn sync_journal_day(&mut self) {
        let Some(day_index) = self.journal_day else {
            return;
        };
        if !self.state.is_journals_active() {
            // Flush to disk immediately before switching tabs so the body is not overwritten by the document loaded next.
            self.flush_journal_day(day_index);
            self.journal_day = None;
            return;
        }
        let source = self.state.source_text();
        let cursor = self.state.active_editor.wysiwyg_cursor;
        let selection = self.state.selection_range();
        let preedit = self.state.active_editor.wysiwyg_preedit.clone();
        let revision = self.state.active_editor.doc_revision;
        if let Some(journals) = self.state.journals_mut() {
            if let Some(day) = journals.days.get_mut(day_index) {
                if day.body.text != source {
                    day.body.text = source;
                }
                day.body.set_cursor(cursor, false);
                day.body.selection = selection.map(|(start, end)| pl_core::TextSelection {
                    anchor: start,
                    head: end,
                });
                day.body.set_preedit(preedit);
            }
            journals.revision = revision;
        }
        self.journal_day = Some(day_index);
    }

    /// Explicit save (Ctrl+S): persist the active document and journal day even when auto-save is disabled.
    fn save_document_now(&mut self) {
        if let Some(day_index) = self.journal_day {
            if self.state.is_journals_active() {
                self.sync_journal_day();
            }
            self.flush_journal_day(day_index);
        }
        self.state.project_current_doc();
        self.state.write_current_doc_to_disk();
        self.auto_save_deadline = None;
        self.auto_save_revision = self.state.active_editor.content_revision;
        self.persist_state();
    }

    /// Select a vault folder through the system dialog, scan it, and switch to that vault's own session.
    fn open_folder(&mut self) {
        let Some(root) = pick_folder() else {
            return;
        };
        self.sync_journal_day();
        self.state.save_current_doc();
        // Before switching, save the old vault's session and chat history so its tabs and session records do not leak into the new vault.
        self.persist_session();
        self.persist_chat_history();
        self.journal_day = None;
        self.state.journals = None;
        let tree = pl_vault::scan_tree(&root);
        self.state.set_file_tree(root, tree);
        self.persist_config();
        let session = pl_config::load_session(&self.state.vault_root);
        restore_session(&mut self.state, session);
        restore_chat_history(&mut self.state);
        self.saved_config_revision = self.config_revision();
        self.saved_session_revision = session_revision(&session_state(&self.state));
        self.saved_chat_history_revision = chat_history_revision(&self.state.chat_history);
    }

    fn dispatch_event(
        &mut self,
        event: Event,
        focus: &mut FocusState,
        hit: Option<WidgetId>,
        measurer: &mut dyn TextMeasurer,
    ) {
        match event {
            Event::Resized { width, height } => {
                self.state.resize(width, height);
                self.state.cancel_tab_drag();
                self.state.close_context_menu();
                self.state.close_canvas_context_menu();
                self.state.close_tab_menu();
                self.state.close_slash_menu();
            }
            Event::ModifiersChanged { modifiers } => self.state.modifiers = modifiers,
            Event::PointerMove { x, y } => {
                self.state.pointer = (x, y);
                self.state.set_hovered(hit);
                if self.state.canvas.opacity_drag {
                    self.update_canvas_opacity(x);
                    return;
                }
                if self.state.mode == ViewMode::Canvas {
                    self.state.canvas.last_screen = [x as f64, y as f64];
                }
                if self.state.mode == ViewMode::Canvas && self.state.canvas.drag.is_active() {
                    self.state.canvas.pointer_move([x as f64, y as f64]);
                    return;
                }
                if self.state.has_tab_drag() {
                    self.state.set_resize_cursor(false);
                    let design_point = pl_view::viewport_to_design(&self.state, (x, y));
                    let insert_at = pl_ui::tab_drop_index(
                        &self.state,
                        pl_view::tab_bar_rect(&self.state),
                        design_point,
                        self.state.chat_collapsed,
                    );
                    self.state.update_tab_drag(design_point, insert_at);
                } else if self.state.has_block_drag() {
                    self.state.set_resize_cursor(false);
                    let design_point = pl_view::viewport_to_design(&self.state, (x, y));
                    self.state.update_block_drag(design_point);
                } else if self.state.has_tree_drag() {
                    self.state.set_resize_cursor(false);
                    let design_point = pl_view::viewport_to_design(&self.state, (x, y));
                    let target = hit
                        .and_then(ids::tree_node_index)
                        .and_then(|index| self.state.visible_tree_rows().into_iter().nth(index))
                        .filter(|row| row.is_dir)
                        .map(|row| row.path);
                    self.state.update_tree_drag(design_point, target);
                } else if self.state.calendar().task_drag().is_some() {
                    self.state.set_resize_cursor(false);
                    let design_point = pl_view::viewport_to_design(&self.state, (x, y));
                    let target = hit
                        .and_then(ids::calendar_task_index)
                        .map(|(cell, _)| cell)
                        .or_else(|| hit.and_then(ids::calendar_day_index));
                    self.state
                        .calendar_mut()
                        .update_task_drag(design_point, target);
                } else if let Some(target) = self.state.dragging_text() {
                    self.state.set_resize_cursor(false);
                    self.update_text_drag(target, (x, y), measurer);
                } else if let Some(target) = self.state.dragging_scroll() {
                    self.state.set_resize_cursor(false);
                    let design_y = pl_view::viewport_to_design(&self.state, (x, y)).1;
                    let max_scroll = match target {
                        ScrollTarget::Doc => {
                            let (source, _) = pl_view::panes(&self.state);
                            pl_view::source_editor::source_max_scroll(
                                &self.state,
                                source,
                                &self.source_cache,
                                measurer,
                            )
                        }
                        ScrollTarget::Wysiwyg => pl_view::wysiwyg_max_scroll(
                            &self.state,
                            &self.cache,
                            &self.layout_cache,
                            measurer,
                        ),
                        ScrollTarget::Chat => self.state.max_chat_scroll(),
                        ScrollTarget::Tree => pl_view::sidebar_tree_max_scroll(&self.state),
                        ScrollTarget::Journals => {
                            let rect = pl_view::content_rect(&self.state);
                            let layout = pl_view::journals::layout(
                                &self.state,
                                rect,
                                &self.cache,
                                &self.layout_cache,
                                measurer,
                            );
                            pl_view::journals::max_scroll(&layout, rect)
                        }
                        ScrollTarget::Search => {
                            let dialog = pl_ui::dialog_rect(&self.state);
                            pl_ui::max_result_scroll(&self.state, dialog)
                        }
                        ScrollTarget::SlashMenu => pl_ui::slash_menu::max_scroll(&self.state),
                    };
                    self.state.update_scroll_drag(design_y, max_scroll);
                    self.sync_split_scroll(target, measurer);
                } else if self.state.dragging_chat_input_resize() {
                    self.state.set_resize_cursor(false);
                    let design_point = pl_view::viewport_to_design(&self.state, (x, y));
                    self.state.update_chat_input_resize(design_point.1);
                } else {
                    let over_splitter = is_splitter_hit(hit);
                    let dragging = self.state.dragging_splitter().is_some();
                    self.state.set_resize_cursor(over_splitter || dragging);
                    if dragging {
                        let design_point = pl_view::viewport_to_design(&self.state, (x, y));
                        self.state.update_splitter_drag(design_point.0);
                    }
                }
            }
            Event::PointerDown { x, y, button } => {
                self.state.pointer = (x, y);
                self.state.set_hovered(hit);
                self.state.cancel_tab_drag();
                self.state.set_resize_cursor(is_splitter_hit(hit));
                if button == rr_input::PointerButton::Left
                    && self.handle_title_bar_pointer_down(hit, (x, y))
                {
                    return;
                }
                if self.state.emoji_picker.open {
                    if button == rr_input::PointerButton::Left {
                        self.handle_emoji_picker_click(hit, focus, (x, y), measurer);
                    }
                    return;
                }
                if self.state.settings.open {
                    if button == rr_input::PointerButton::Left {
                        self.handle_settings_click(hit, focus, (x, y), measurer);
                    }
                    return;
                }
                if self.state.link_edit().is_some() {
                    if button == rr_input::PointerButton::Left {
                        self.handle_link_dialog_click(hit, focus, (x, y), measurer);
                    }
                    return;
                }
                if hit == Some(ids::CANVAS_PROP_OPACITY) {
                    self.state.canvas.opacity_drag = true;
                    self.update_canvas_opacity(x);
                    return;
                }
                if self.state.mode == ViewMode::Canvas
                    && button == rr_input::PointerButton::Right
                    && pl_view::canvas::is_canvas_design_point(&self.state, (x, y))
                    && matches!(hit, None | Some(ids::CANVAS_PANE))
                {
                    let anchor = pl_view::viewport_to_design(&self.state, (x, y));
                    self.state.open_canvas_context_menu(anchor);
                    focus.focus(ids::CANVAS_PANE);
                    return;
                }
                if button == rr_input::PointerButton::Left
                    && self.state.canvas_context_menu().is_some()
                    && hit.and_then(ids::canvas_menu_index).is_none()
                {
                    self.state.close_canvas_context_menu();
                    return;
                }
                if self.state.mode == ViewMode::Canvas
                    && (hit == Some(ids::CANVAS_PANE) || button == rr_input::PointerButton::Middle)
                {
                    if button == rr_input::PointerButton::Left
                        && self.state.modifiers.control
                        && self.state.canvas.link_editor().is_none()
                    {
                        let link = self
                            .state
                            .canvas
                            .hit_test([x as f64, y as f64])
                            .and_then(|id| self.state.canvas.scene.get(id))
                            .and_then(|element| element.link.clone());
                        if let Some(link) = link {
                            self.open_link_destination(&link, focus);
                            return;
                        }
                    }
                    if self.state.canvas.pointer_down(
                        [x as f64, y as f64],
                        button,
                        self.state.modifiers,
                    ) {
                        focus.focus(ids::CANVAS_PANE);
                        return;
                    }
                }
                if button == rr_input::PointerButton::Right {
                    self.state.close_tab_menu();
                    self.state.close_tab_context_menu();
                    self.state.close_chat_mode_menu();
                    self.handle_right_pointer_down(hit, focus, measurer);
                } else if button == rr_input::PointerButton::Left {
                    if self.state.search.open {
                        if hit == Some(ids::SEARCH_SCROLL) {
                            let design_y = pl_view::viewport_to_design(&self.state, (x, y)).1;
                            self.press_scrollbar(ScrollTarget::Search, design_y, measurer);
                        } else if let Some(index) = hit.and_then(ids::search_result_index) {
                            if self.state.search.showing_recent() {
                                self.open_search_recent(index, focus);
                            } else {
                                self.jump_to_search_hit(index, focus);
                            }
                        } else if hit == Some(ids::SEARCH_CASE_TOGGLE) {
                            self.state.search.case_sensitive = !self.state.search.case_sensitive;
                            self.refresh_search();
                        } else if hit == Some(ids::SEARCH_CLOSE) {
                            self.state.close_search();
                            focus.clear();
                        } else if hit == Some(ids::SEARCH_INPUT) || hit == Some(ids::SEARCH_DIALOG)
                        {
                            // Clicking blank space inside the dialog only returns focus to the input box; it does not close the overlay.
                            self.handle_shared_input_pointer_down(
                                ids::SEARCH_INPUT,
                                focus,
                                (x, y),
                                measurer,
                            );
                        } else {
                            // Clicking the scrim or another panel closes the dialog and is not passed through to lower layers.
                            self.state.close_search();
                            focus.clear();
                        }
                        return;
                    }
                    if let Some(index) = hit.and_then(ids::slash_item_index) {
                        let Some(menu) = self.state.slash_menu().cloned() else {
                            return;
                        };
                        let results = pl_core::filter_slash_items(&menu.query);
                        if let Some(&item_index) = results.get(index) {
                            self.state.set_slash_selection(index);
                            let kind = pl_core::SLASH_ITEMS[item_index].kind;
                            self.apply_slash_item(kind, menu.slash_offset, focus);
                        }
                        return;
                    }
                    if hit == Some(ids::SLASH_MENU_SCROLL) {
                        let design_y = pl_view::viewport_to_design(&self.state, (x, y)).1;
                        self.press_scrollbar(ScrollTarget::SlashMenu, design_y, measurer);
                        return;
                    }
                    if hit == Some(ids::SLASH_MENU) {
                        return;
                    }
                    if let Some(index) = hit.and_then(ids::selection_toolbar_index) {
                        self.handle_selection_toolbar_action(index, focus);
                        return;
                    }
                    if let Some(index) = hit.and_then(ids::block_menu_index) {
                        self.handle_block_menu_action(index, focus);
                        return;
                    }
                    if let Some(index) = hit.and_then(ids::canvas_menu_index) {
                        self.handle_canvas_menu_action(index, focus);
                        return;
                    }
                    if let Some(index) = hit.and_then(ids::block_convert_index) {
                        self.handle_block_convert_action(index, focus);
                        return;
                    }
                    if let Some(index) = hit.and_then(ids::code_language_menu_index) {
                        let Some(language) = pl_ui::LANGUAGES.get(index).copied() else {
                            return;
                        };
                        let Some(start) =
                            self.state.code_language_menu().map(|menu| menu.block_start)
                        else {
                            return;
                        };
                        self.set_code_language(start, language);
                        return;
                    }
                    self.state.close_selection_toolbar();
                    if hit.and_then(ids::link_toolbar_index).is_none() {
                        self.state.close_link_toolbar();
                    }
                    let on_menu = hit.and_then(ids::context_menu_index).is_some()
                        || hit.and_then(ids::block_menu_index).is_some()
                        || hit.and_then(ids::block_convert_index).is_some()
                        || hit.and_then(ids::block_handle_offset).is_some()
                        || hit.and_then(ids::link_toolbar_index).is_some()
                        || hit.and_then(ids::tree_menu_index).is_some()
                        || hit.and_then(ids::tab_menu_index).is_some()
                        || hit.and_then(ids::tab_context_menu_index).is_some()
                        || hit.and_then(ids::chat_mode_menu_index).is_some()
                        || hit.and_then(ids::code_language_menu_index).is_some()
                        || hit.and_then(ids::canvas_menu_index).is_some()
                        || hit.and_then(ids::code_language_toggle_offset).is_some()
                        || hit.and_then(ids::code_copy_offset).is_some();
                    if !on_menu
                        && (self.state.context_menu().is_some()
                            || self.state.canvas_context_menu().is_some()
                            || self.state.block_menu().is_some()
                            || self.state.tree_menu().is_some()
                            || self.state.tab_menu().is_some()
                            || self.state.tab_context_menu().is_some()
                            || self.state.chat_mode_menu().is_some()
                            || self.state.code_language_menu().is_some()
                            || self.state.slash_menu().is_some())
                    {
                        self.state.close_context_menu();
                        self.state.close_canvas_context_menu();
                        self.state.close_block_menu();
                        self.state.close_tree_menu();
                        self.state.close_tab_menu();
                        self.state.close_tab_context_menu();
                        self.state.close_chat_mode_menu();
                        self.state.close_code_language_menu();
                        self.state.close_slash_menu();
                        return;
                    }
                    if hit != Some(ids::TREE_EDIT) && self.state.tree_edit.is_some() {
                        self.state.close_tree_edit();
                        return;
                    }
                    if let Some((cell, row)) = hit
                        .and_then(ids::calendar_task_index)
                        .filter(|_| self.state.is_calendar_active())
                    {
                        let design_point = pl_view::viewport_to_design(&self.state, (x, y));
                        let layout = pl_view::calendar::layout(
                            &self.state,
                            pl_view::content_rect(&self.state),
                            measurer,
                        );
                        if let Some((cell_info, task)) = layout
                            .cells
                            .get(cell)
                            .and_then(|info| info.tasks.get(row).map(|task| (info, task)))
                        {
                            self.state.calendar_mut().begin_task_drag(
                                cell,
                                row,
                                cell_info.date,
                                task,
                                design_point,
                            );
                            return;
                        }
                    }
                    if let Some(slot) = hit.and_then(ids::tree_sticky_slot) {
                        self.handle_tree_sticky_click(slot);
                        return;
                    }
                    if let Some(index) = hit.and_then(ids::tree_node_index) {
                        let design_point = pl_view::viewport_to_design(&self.state, (x, y));
                        self.state.begin_tree_drag(index, design_point);
                        return;
                    }
                    if let Some(start) = hit.and_then(ids::block_handle_offset) {
                        let range = pl_view::block_source_range(
                            &self.state,
                            &self.cache,
                            &self.layout_cache,
                            measurer,
                            start,
                        );
                        if let Some((start, end)) = range {
                            let design_point = pl_view::viewport_to_design(&self.state, (x, y));
                            self.state.begin_block_drag(start, end, design_point);
                            return;
                        }
                    }
                    let journal_checkbox = hit.filter(|id| {
                        self.state.is_journals_active() && ids::task_checkbox_offset(*id).is_some()
                    });
                    if let Some(id) = journal_checkbox {
                        self.handle_journal_checkbox_click(id, (x, y), focus, measurer);
                    } else if hit == Some(ids::JOURNALS_PANE) && self.state.is_journals_active() {
                        self.handle_journals_pointer_down((x, y), focus, measurer);
                    } else if hit == Some(ids::SPLIT_DIVIDER) {
                        let point = pl_view::viewport_to_design(&self.state, (x, y));
                        let content = pl_view::content_rect(&self.state);
                        let track_width = (content.width - pl_theme::SPLIT_DIVIDER_WIDTH).max(0);
                        self.state.begin_split_divider_drag(point.0, track_width);
                    } else if let Some(target) = hit.and_then(text_target) {
                        // First place the caret as for ordinary text, then decide from the click position whether to show the link toolbar.
                        self.handle_text_pointer_down(target, measurer);
                        if target == TextTarget::Wysiwyg {
                            let point = pl_view::viewport_to_design(&self.state, (x, y));
                            if let Some(link) = pl_view::wysiwyg_link_at(
                                &self.state,
                                &self.cache,
                                &self.layout_cache,
                                measurer,
                                point,
                            ) {
                                self.state.open_link_toolbar(link, point);
                            }
                        }
                    } else if let Some(target) = hit.and_then(scroll_target) {
                        let design_y = pl_view::viewport_to_design(&self.state, (x, y)).1;
                        self.press_scrollbar(target, design_y, measurer);
                    } else if let Some(index) = hit.and_then(ids::tab_index) {
                        let design_point = pl_view::viewport_to_design(&self.state, (x, y));
                        self.state.begin_tab_drag(index, design_point);
                    } else {
                        self.handle_click(hit, focus, measurer);
                    }
                }
            }
            Event::PointerUp { x, y, .. } => {
                self.state.pointer = (x, y);
                if self.state.canvas.opacity_drag {
                    self.state.canvas.opacity_drag = false;
                    return;
                }
                if self.state.canvas.drag.is_active() {
                    self.state.canvas.pointer_up([x as f64, y as f64]);
                    return;
                }
                if let Some(field) = self.state.settings.dragging_input.take() {
                    self.state.settings.commit_text_field(field);
                }
                if let Some((from, moved, insert_at)) = self.state.finish_tab_drag() {
                    if moved {
                        self.state.reorder_tab(from, insert_at);
                    } else {
                        self.activate_tab_clicked(from, focus);
                    }
                }
                if self.state.has_block_drag() {
                    let source = self.state.block_drag_source();
                    let moved = self.state.block_drag_moved();
                    self.state.finish_block_drag();
                    let point = pl_view::viewport_to_design(&self.state, (x, y));
                    if let Some((start, end)) = source {
                        if moved {
                            if let Some(target) = pl_view::wysiwyg_drop_line(
                                &self.state,
                                &self.cache,
                                &self.layout_cache,
                                measurer,
                                point,
                            ) {
                                self.move_block(start, end, target, focus);
                            }
                        } else {
                            self.state.open_block_menu(point, start, end);
                        }
                    }
                }
                let text_drag = self.state.dragging_text();
                if let Some(outcome) = self.state.finish_tree_drag() {
                    match outcome {
                        TreeDragOutcome::Click(index) => self.handle_tree_click(index),
                        TreeDragOutcome::Move { from, to } => self.handle_tree_move(&from, &to),
                    }
                }
                if let Some(drag) = self.state.calendar_mut().finish_task_drag() {
                    if drag.moved {
                        if let Some(target) = drag.target {
                            self.handle_calendar_task_drop(&drag, target);
                        }
                    } else {
                        self.handle_calendar_click(ids::calendar_day(drag.cell), focus, measurer);
                    }
                }
                self.state.end_text_drag();
                if let Some(target) = text_drag {
                    // Only when a selection was actually dragged out should the selection toolbar replace the link toolbar.
                    let has_selection = self
                        .state
                        .selection_range()
                        .is_some_and(|(start, end)| end > start)
                        || self
                            .state
                            .chat_message_selection()
                            .is_some_and(|selection| {
                                let (start, end) = selection.range();
                                end > start
                            });
                    if has_selection {
                        self.state.close_link_toolbar();
                    }
                    let anchor = pl_view::viewport_to_design(&self.state, (x, y));
                    self.state.refresh_selection_toolbar(target, anchor);
                }
                self.state.end_scroll_drag();
                self.state.end_chat_input_resize();
                if self.state.dragging_splitter().is_some() {
                    self.state.end_splitter_drag();
                    focus.clear();
                }
                self.state.set_resize_cursor(is_splitter_hit(hit));
                self.state.set_hovered(hit);
            }
            Event::Wheel { delta, .. } => {
                if self.state.mode == ViewMode::Canvas
                    && pl_view::canvas::is_canvas_design_point(&self.state, self.state.pointer)
                {
                    self.state.close_canvas_context_menu();
                    self.state.canvas.wheel(
                        [self.state.pointer.0 as f64, self.state.pointer.1 as f64],
                        -delta,
                        self.state.modifiers,
                    );
                    return;
                }
                self.state.close_context_menu();
                self.state.close_selection_toolbar();
                self.state.close_block_menu();
                self.state.close_link_toolbar();
                self.state.close_link_edit();
                self.state.close_chat_mode_menu();
                self.state.close_code_language_menu();
                if self.state.emoji_picker.open {
                    let dialog = pl_ui::emoji_dialog_rect(&self.state);
                    let max = pl_ui::emoji_picker::max_scroll(&self.state, dialog);
                    let steps = delta.round() as i32;
                    self.state.emoji_picker.scroll_y =
                        (self.state.emoji_picker.scroll_y - steps).clamp(0, max);
                    return;
                }
                if self.state.chat_history.open {
                    let panel = pl_view::chat_panel_rect(&self.state);
                    let max = pl_ui::max_chat_history_scroll(&self.state, panel);
                    let steps = delta.round() as i32;
                    self.state.chat_history.scroll_y =
                        (self.state.chat_history.scroll_y - steps).clamp(0, max);
                    return;
                }
                if self.state.settings.open {
                    let max = pl_ui::max_settings_scroll(&self.state);
                    let steps = delta.round() as i32;
                    self.state.settings.scroll_y =
                        (self.state.settings.scroll_y - steps).clamp(0, max);
                    return;
                }
                if self.state.search.open {
                    pl_ui::scroll_search_results(&mut self.state, delta);
                    return;
                }
                // The mouse wheel direction is opposite to the content scroll direction; after negation, a positive delta means scrolling down.
                let delta = -delta;
                if self.state.slash_menu().is_some() {
                    let max = pl_ui::slash_menu::max_scroll(&self.state);
                    self.state
                        .scroll_slash_menu(pl_ui::slash_menu::wheel_pixels(delta), max);
                    return;
                }
                let design_point = pl_view::viewport_to_design(&self.state, self.state.pointer);
                if pl_view::is_sidebar_tree_design_point(&self.state, design_point) {
                    let max_scroll = pl_view::sidebar_tree_max_scroll(&self.state);
                    self.state.scroll_tree(delta, max_scroll);
                } else if pl_view::is_chat_design_point(&self.state, design_point) {
                    if self.state.side_panel_page == SidePanelPage::Related {
                        self.state.scroll_related((delta * 16.0).round() as i32);
                    } else {
                        let input = pl_ui::chat_input_text_rect(
                            pl_view::chat_panel_rect(&self.state),
                            self.state.chat_input_height,
                        );
                        let over_input = design_point.0 >= input.x
                            && design_point.0 < input.right()
                            && design_point.1 >= input.y
                            && design_point.1 < input.bottom();
                        if over_input {
                            let display = self.state.chat_display_text();
                            let lines = pl_core::text_layout::wrap_ranges(
                                &display,
                                input.width as f32,
                                pl_theme::FONT_HINT,
                            );
                            let content_height =
                                lines.len() as i32 * pl_core::CHAT_INPUT_LINE_HEIGHT;
                            let max_scroll = (content_height - input.height).max(0);
                            self.state.scroll_chat_input(
                                (delta * pl_core::CHAT_INPUT_LINE_HEIGHT as f32).round() as i32,
                                max_scroll,
                            );
                        } else {
                            self.state.scroll_chat(delta);
                        }
                    }
                } else if pl_view::is_journals_design_point(&self.state, design_point) {
                    let rect = pl_view::content_rect(&self.state);
                    let layout = pl_view::journals::layout(
                        &self.state,
                        rect,
                        &self.cache,
                        &self.layout_cache,
                        measurer,
                    );
                    let max_scroll = pl_view::journals::max_scroll(&layout, rect);
                    self.state.scroll_journals(delta, max_scroll);
                } else if pl_view::is_calendar_design_point(&self.state, design_point) {
                    // The calendar page fits in one screen and needs no scrolling.
                } else if pl_view::is_wysiwyg_design_point(&self.state, design_point) {
                    let max_scroll = pl_view::wysiwyg_max_scroll(
                        &self.state,
                        &self.cache,
                        &self.layout_cache,
                        measurer,
                    );
                    self.state.scroll_wysiwyg(delta, max_scroll);
                    self.sync_split_scroll(ScrollTarget::Wysiwyg, measurer);
                } else {
                    let (source, _) = pl_view::panes(&self.state);
                    let max_scroll = pl_view::source_editor::source_max_scroll(
                        &self.state,
                        source,
                        &self.source_cache,
                        measurer,
                    );
                    self.state.scroll_doc(delta, max_scroll);
                    self.sync_split_scroll(ScrollTarget::Doc, measurer);
                }
            }
            Event::KeyDown { key, text } => {
                if key.starts_with("Shift") {
                    self.state.modifiers.shift = true;
                } else if key.starts_with("Control") {
                    self.state.modifiers.control = true;
                } else if key.starts_with("Alt") {
                    self.state.modifiers.alt = true;
                } else if key.starts_with("Meta") || key.starts_with("Super") {
                    self.state.modifiers.meta = true;
                }
                if self.state.mode == ViewMode::Canvas {
                    if key == "Escape" && self.state.canvas_context_menu().is_some() {
                        self.state.close_canvas_context_menu();
                        return;
                    }
                    let viewport = pl_view::canvas::canvas_viewport(&self.state);
                    let handled = match key.as_str() {
                        "+" | "=" => {
                            self.state.canvas.zoom_by(viewport, 1.2);
                            true
                        }
                        "-" | "_" => {
                            self.state.canvas.zoom_by(viewport, 1.0 / 1.2);
                            true
                        }
                        " " | "Space" => {
                            self.state.canvas.set_space_held(true);
                            true
                        }
                        _ => {
                            self.state
                                .canvas
                                .key_down(&key, self.state.modifiers, text.as_deref())
                        }
                    };
                    if handled {
                        return;
                    }
                }
                let scroll_before = (
                    self.state.active_editor.doc_scroll_y,
                    self.state.active_editor.wysiwyg_scroll_y,
                );
                self.handle_key(&key, text.as_deref(), focus);
                self.state.refresh_slash_menu();
                if self.state.mode == ViewMode::Split {
                    if self.state.active_editor.doc_scroll_y != scroll_before.0 {
                        self.sync_split_scroll(ScrollTarget::Doc, measurer);
                    } else if self.state.active_editor.wysiwyg_scroll_y != scroll_before.1 {
                        self.sync_split_scroll(ScrollTarget::Wysiwyg, measurer);
                    }
                }
            }
            Event::KeyUp { key, .. } => {
                if is_modifier_key(&key) {
                    if key.starts_with("Shift") {
                        self.state.modifiers.shift = false;
                    } else if key.starts_with("Control") {
                        self.state.modifiers.control = false;
                    } else if key.starts_with("Alt") {
                        self.state.modifiers.alt = false;
                    } else if key.starts_with("Meta") || key.starts_with("Super") {
                        self.state.modifiers.meta = false;
                    }
                }
                self.state.canvas.key_up(&key);
            }
            Event::ImeEnabled => {}
            Event::ImeDisabled => {
                self.state.canvas.set_preedit("");
                self.state.active_editor.editor_preedit.clear();
                self.state.active_editor.wysiwyg_preedit.clear();
                self.state.chat_input.clear_preedit();
                self.state.chat_history.input.clear_preedit();
                self.state.search.input.clear_preedit();
                self.state.emoji_picker.input.clear_preedit();
                self.state.settings.input.clear_preedit();
                self.state.settings.llm_base_url.clear_preedit();
                self.state.settings.llm_api_key.clear_preedit();
                self.state.settings.llm_model.clear_preedit();
                if let Some(edit) = self.state.link_edit_mut() {
                    edit.label.clear_preedit();
                    edit.destination.clear_preedit();
                }
                if let Some(edit) = self.state.tree_edit.as_mut() {
                    edit.input.clear_preedit();
                }
                if let Some(journals) = self.state.journals_mut() {
                    journals.clear_preedit();
                }
            }
            Event::ImePreedit { text, .. } => {
                if self.state.mode == ViewMode::Canvas && self.state.canvas.text_editor().is_some()
                {
                    self.state.canvas.ime_preedit(&text);
                    return;
                }
                if !text.is_empty() {
                    self.state.close_slash_menu();
                }
                if self.state.tree_edit.is_none() {
                    if self.state.chat_history.open
                        && focus.is_focused(ids::CHAT_HISTORY_SEARCH_INPUT)
                    {
                        self.state.chat_history.set_preedit(text);
                    } else if let Some(edit) = self.state.link_edit_mut() {
                        edit.active_field_mut().set_preedit(text);
                    } else if self.state.settings.open {
                        if let Some(field_id) = self.state.settings.focused_input {
                            if let Some(field) = self.state.settings.text_field_mut(field_id) {
                                field.set_preedit(text);
                            }
                        } else {
                            self.state.settings.set_preedit(text);
                        }
                    } else if self.state.search.open {
                        self.state.search.set_preedit(text);
                    } else if self.state.emoji_picker.open {
                        self.state.emoji_picker.set_preedit(text);
                    } else if focus.is_focused(ids::EDITOR) {
                        self.state.set_editor_preedit(text);
                    } else if focus.is_focused(ids::WYSIWYG_PANE) {
                        self.state.set_wysiwyg_preedit(text);
                    } else if focus.is_focused(ids::CHAT_INPUT) {
                        self.state.set_chat_preedit(text);
                    } else if focus.is_focused(ids::JOURNALS_PANE) {
                        if let Some(journals) = self.state.journals_mut() {
                            journals.set_preedit(text);
                        }
                    }
                }
            }
            Event::ImeCommit { text } => {
                if self.state.mode == ViewMode::Canvas && self.state.canvas.text_editor().is_some()
                {
                    self.state.canvas.ime_commit(&text);
                    return;
                }
                if self.state.tree_edit.is_some() {
                    self.state.insert_tree_edit_text(&text);
                } else if self.state.chat_history.open
                    && focus.is_focused(ids::CHAT_HISTORY_SEARCH_INPUT)
                {
                    self.state.chat_history.commit_preedit(&text);
                } else if let Some(edit) = self.state.link_edit_mut() {
                    edit.active_field_mut().commit_preedit(&text);
                } else if self.state.settings.open {
                    if let Some(field_id) = self.state.settings.focused_input {
                        if let Some(field) = self.state.settings.text_field_mut(field_id) {
                            field.commit_preedit(&text);
                        }
                        self.state.settings.commit_text_field(field_id);
                    } else {
                        self.state.settings.commit_preedit(&text);
                    }
                } else if self.state.search.open {
                    self.state.search.commit_preedit(&text);
                    self.refresh_search();
                } else if self.state.emoji_picker.open {
                    self.state.emoji_picker.commit_preedit(&text);
                } else if focus.is_focused(ids::EDITOR) {
                    self.state.commit_editor_preedit(&text);
                } else if focus.is_focused(ids::WYSIWYG_PANE) {
                    self.state.commit_wysiwyg_preedit(&text);
                } else if focus.is_focused(ids::CHAT_INPUT) {
                    self.state.commit_chat_preedit(&text);
                } else if focus.is_focused(ids::JOURNALS_PANE) {
                    if let Some(journals) = self.state.journals_mut() {
                        journals.commit_preedit(&text);
                    }
                }
                self.state.refresh_slash_menu();
            }
        }
    }
}

impl PlumarkApp {
    /// Build the current global config: setting values, window geometry, and the last opened vault.
    fn app_config(&self) -> pl_config::AppConfig {
        pl_config::AppConfig {
            values: self.state.settings.values.clone(),
            window: self.window_geometry.clone(),
            last_vault: if self.state.vault_root.as_os_str().is_empty() {
                None
            } else {
                Some(self.state.vault_root.clone())
            },
        }
    }

    /// Revision of the current global config, used to avoid redundant disk writes.
    fn config_revision(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        pl_config::render_config(&self.app_config()).hash(&mut hasher);
        hasher.finish()
    }

    /// Flush config, session, and chat history with revision checks to avoid redundant writes.
    fn persist_state(&mut self) {
        self.persist_config();
        self.persist_session();
        self.persist_chat_history();
    }

    /// Write back the unified settings.json after settings or window geometry change.
    fn persist_config(&mut self) {
        let revision = self.config_revision();
        if revision == self.saved_config_revision {
            return;
        }
        self.saved_config_revision = revision;
        pl_config::save_config(&self.app_config());
    }

    /// Write back the current vault's session when session state changes, for restoration at next startup.
    fn persist_session(&mut self) {
        let session = session_state(&self.state);
        let revision = session_revision(&session);
        if revision == self.saved_session_revision {
            return;
        }
        self.saved_session_revision = revision;
        pl_config::save_session(&self.state.vault_root, &session);
    }

    /// When chat messages change, sync the current session into history and write it into the current vault's session directory.
    fn persist_chat_history(&mut self) {
        self.state.sync_chat_history();
        let revision = chat_history_revision(&self.state.chat_history);
        if revision == self.saved_chat_history_revision {
            return;
        }
        self.saved_chat_history_revision = revision;
        pl_config::save_chat_history(&self.state.vault_root, &self.state.chat_history);
    }

    /// Open the settings panel; works from any editing focus or IME state.
    /// Ctrl+Shift+E: infer the insertion target from the current focus and give the search box keyboard focus.
    fn open_emoji_picker(&mut self, focus: &mut FocusState) {
        let target = if focus.is_focused(ids::EDITOR) {
            EmojiTarget::Source
        } else if focus.is_focused(ids::CHAT_INPUT) {
            EmojiTarget::Chat
        } else {
            EmojiTarget::Wysiwyg
        };
        self.state.close_tree_edit();
        self.state.close_slash_menu();
        self.state.open_emoji_picker(target);
        focus.focus(ids::EMOJI_SEARCH_INPUT);
    }

    /// Insert the selected emoji shortcode into the input box that was focused before the panel opened.
    fn insert_emoji(&mut self, index: usize, focus: &mut FocusState) {
        let Some(emoji) = pl_emoji::search(self.state.emoji_picker.query())
            .get(index)
            .copied()
        else {
            return;
        };
        let code = emoji.code();
        match self.state.emoji_picker.target {
            EmojiTarget::Source => {
                self.state.insert_text(&code);
                focus.focus(ids::EDITOR);
            }
            EmojiTarget::Wysiwyg => {
                pl_edit::insert_at_cursor(self.state.editor_mut(), &code);
                focus.focus(ids::WYSIWYG_PANE);
            }
            EmojiTarget::Chat => {
                self.state.chat_insert_text(&code);
                focus.focus(ids::CHAT_INPUT);
            }
        }
        self.state.close_emoji_picker();
    }

    /// Key handling while the emoji panel is open: all keys are consumed here and not passed to the editor below.
    fn handle_emoji_key(&mut self, key: &str, text: Option<&str>, focus: &mut FocusState) {
        let count = pl_emoji::search(self.state.emoji_picker.query()).len();
        match key {
            "Escape" => {
                self.state.close_emoji_picker();
                focus.clear();
                return;
            }
            "Enter" | "NumpadEnter" => {
                self.insert_emoji(self.state.emoji_picker.selected, focus);
                return;
            }
            "ArrowUp" | "ArrowDown" => {
                if count == 0 {
                    return;
                }
                let delta = if key == "ArrowUp" { -1 } else { 1 };
                let selected = self.state.emoji_picker.selected;
                let next = (selected as isize + delta).clamp(0, count as isize - 1) as usize;
                self.state.emoji_picker.select(next, count);
                pl_ui::emoji_picker::reveal_selected(&mut self.state);
                return;
            }
            "Tab" => return,
            _ => {}
        }
        self.handle_shared_input_key(ids::EMOJI_SEARCH_INPUT, key, text);
        self.state.emoji_picker.select(0, count);
    }

    /// Clicks in the emoji panel: insert an entry, focus the input box; clicking outside closes the panel.
    fn handle_emoji_picker_click(
        &mut self,
        hit: Option<WidgetId>,
        focus: &mut FocusState,
        point: (i32, i32),
        measurer: &mut dyn TextMeasurer,
    ) {
        if let Some(index) = hit.and_then(ids::emoji_item_index) {
            if index < pl_emoji::search(self.state.emoji_picker.query()).len() {
                self.state.emoji_picker.select(index, usize::MAX);
                self.insert_emoji(index, focus);
            }
            return;
        }
        match hit {
            Some(ids::EMOJI_CLOSE) => {
                self.state.close_emoji_picker();
                focus.clear();
            }
            Some(ids::EMOJI_SEARCH_INPUT) | Some(ids::EMOJI_DIALOG) => {
                self.handle_shared_input_pointer_down(
                    ids::EMOJI_SEARCH_INPUT,
                    focus,
                    point,
                    measurer,
                );
            }
            _ => {
                self.state.close_emoji_picker();
                focus.clear();
            }
        }
    }

    /// Click handling for the Chat page's inline history view: focus the search box, open a session, or drag the scrollbar.
    fn handle_chat_history_click(
        &mut self,
        hit: Option<WidgetId>,
        focus: &mut FocusState,
        point: (i32, i32),
        measurer: &mut dyn TextMeasurer,
    ) {
        let Some(id) = hit else {
            return;
        };
        let panel = pl_view::chat_panel_rect(&self.state);
        if id == ids::CHAT_HISTORY_SEARCH_INPUT {
            self.handle_shared_input_pointer_down(
                ids::CHAT_HISTORY_SEARCH_INPUT,
                focus,
                point,
                measurer,
            );
            return;
        }
        if let Some(filtered) = ids::chat_history_entry_index(id) {
            let Some(index) = self
                .state
                .chat_history
                .visible_indices()
                .get(filtered)
                .copied()
            else {
                return;
            };
            if self.state.switch_chat_history(index) {
                self.persist_chat_history();
                focus.clear();
            }
            return;
        }
        if id == ids::CHAT_HISTORY_SCROLL {
            let track = pl_ui::chat_history_scroll_track_rect(panel);
            let max = pl_ui::max_chat_history_scroll(&self.state, panel);
            let y = pl_view::viewport_to_design(&self.state, point).1;
            let ratio = (y - track.y) as f32 / track.height.max(1) as f32;
            self.state.chat_history.scroll_y =
                (ratio * max as f32).round().clamp(0.0, max as f32) as i32;
        }
    }

    fn open_settings(&mut self, focus: &mut FocusState) {
        self.state.close_tree_edit();
        self.state.close_selection_toolbar();
        self.state.close_link_toolbar();
        self.state.close_link_edit();
        self.state.close_slash_menu();
        self.state.close_canvas_context_menu();
        if self.state.search.open {
            self.state.close_search();
        }
        self.state.settings.open();
        focus.focus(ids::SETTINGS_SEARCH_INPUT);
    }

    fn close_settings(&mut self, focus: &mut FocusState) {
        self.state.settings.close();
        focus.clear();
    }

    /// While the settings panel is open, all mouse clicks are consumed here and not passed to the editor below.
    fn handle_settings_click(
        &mut self,
        hit: Option<WidgetId>,
        focus: &mut FocusState,
        point: (i32, i32),
        measurer: &mut dyn TextMeasurer,
    ) {
        let Some(id) = hit else {
            return;
        };
        if id == ids::SETTINGS_CLOSE {
            self.close_settings(focus);
            return;
        }
        if id == ids::SETTINGS_SEARCH_INPUT {
            self.state.settings.focused_input = None;
            self.handle_shared_input_pointer_down(
                ids::SETTINGS_SEARCH_INPUT,
                focus,
                point,
                measurer,
            );
            return;
        }
        if matches!(
            id,
            ids::SETTINGS_LLM_BASE_URL | ids::SETTINGS_LLM_API_KEY | ids::SETTINGS_LLM_MODEL
        ) {
            let field = match id {
                ids::SETTINGS_LLM_BASE_URL => SettingId::LlmBaseUrl,
                ids::SETTINGS_LLM_API_KEY => SettingId::LlmApiKey,
                _ => SettingId::LlmModel,
            };
            self.state.settings.focused_input = Some(field);
            self.handle_shared_input_pointer_down(id, focus, point, measurer);
            self.state.settings.dragging_input = Some(field);
            return;
        }
        if let Some(index) = ids::settings_category_index(id) {
            if let Some(category) = SettingsCategory::ALL.get(index) {
                self.state.settings.select_category(*category);
            }
            return;
        }
        if let Some((index, delta)) = ids::settings_step_index(id) {
            let Some(row) = settings::visible_rows(&self.state).into_iter().nth(index) else {
                return;
            };
            if matches!(row.control, SettingControl::Stepper { .. }) {
                self.state.settings.values.step(row.id, delta);
                self.state.settings.bump_revision();
                self.apply_setting(row.id);
            }
            return;
        }
        if let Some(index) = ids::settings_row_index(id) {
            let Some(row) = settings::visible_rows(&self.state).into_iter().nth(index) else {
                return;
            };
            match row.control {
                SettingControl::Toggle => {
                    self.state.settings.values.toggle(row.id);
                }
                SettingControl::Choice(_) => {
                    self.state.settings.values.cycle_choice(row.id);
                }
                SettingControl::Stepper { .. } => {
                    self.state.settings.values.step(row.id, 1);
                }
                SettingControl::Text { .. } => {
                    self.state.settings.focused_input = Some(row.id);
                    focus.focus(ids::settings_llm_input(row.id));
                    return;
                }
                SettingControl::Info => return,
            }
            self.state.settings.bump_revision();
            self.apply_setting(row.id);
            return;
        }
        if id == ids::SETTINGS_SCROLL {
            let max = pl_ui::max_settings_scroll(&self.state);
            let dialog = pl_ui::settings_dialog::dialog_rect(&self.state);
            let track = pl_ui::settings_dialog::scroll_track_rect(dialog);
            let y = pl_view::viewport_to_design(&self.state, point).1;
            let ratio = (y - track.y) as f32 / track.height.max(1) as f32;
            self.state.settings.scroll_y = (ratio * max as f32).round() as i32;
        }
    }

    /// Apply changed setting values to layout, search, and panel state.
    fn apply_setting(&mut self, id: SettingId) {
        let values = self.state.settings.values.clone();
        match id {
            SettingId::Theme => pl_theme::set_theme(pl_theme::Theme::from_index(values.theme)),
            SettingId::Language => {
                pl_i18n::set_language(pl_i18n::Language::from_index(values.language));
            }
            SettingId::ShowSidebar => {
                if values.show_sidebar == self.state.sidebar_collapsed {
                    self.state.toggle_sidebar();
                }
            }
            SettingId::ShowChat => {
                if values.show_chat == self.state.chat_collapsed {
                    self.state.toggle_chat();
                }
            }
            SettingId::DefaultMode => self.state.set_mode(values.view_mode()),
            SettingId::FontSize => {
                pl_theme::set_body_font_size(values.font_size);
                self.invalidate_layouts();
            }
            SettingId::WordWrap | SettingId::ShowRemoteImages => self.invalidate_layouts(),
            SettingId::SearchCaseSensitive => {
                self.state.search.case_sensitive = values.search_case_sensitive;
                self.refresh_search();
            }
            SettingId::RecentLimit => {
                let limit = self.state.recent_limit();
                let entries: Vec<_> = self
                    .state
                    .recent_entries()
                    .iter()
                    .take(limit)
                    .map(|entry| (entry.path.clone(), entry.opened_at))
                    .collect();
                self.state.set_recent_entries(entries);
            }
            _ => {}
        }
    }

    /// Invalidate layout caches when font, wrapping, or image settings change.
    fn invalidate_layouts(&mut self) {
        self.state.invalidate_all_editor_revisions();
        if let Some(journals) = self.state.journals_mut() {
            journals.revision = journals.revision.wrapping_add(1);
        }
        self.layout_cache.clear();
    }

    /// Key handling while the settings panel is open: search-box input and content scrolling are consumed here.
    fn handle_settings_key(&mut self, key: &str, text: Option<&str>, focus: &mut FocusState) {
        let Some(field_id) = self.state.settings.focused_input else {
            self.handle_settings_search_key(key, text, focus);
            return;
        };
        if key == "Escape" {
            self.close_settings(focus);
            return;
        }
        self.handle_shared_input_key(ids::settings_llm_input(field_id), key, text);
        self.state.settings.commit_text_field(field_id);
    }

    /// Key handling for the settings panel's search box: search-box input and content scrolling are consumed here.
    fn handle_settings_search_key(
        &mut self,
        key: &str,
        text: Option<&str>,
        focus: &mut FocusState,
    ) {
        match key {
            "Escape" => {
                self.close_settings(focus);
                return;
            }
            "ArrowDown" | "ArrowUp" => {
                let delta = if key == "ArrowDown" { 32 } else { -32 };
                let max = pl_ui::max_settings_scroll(&self.state);
                self.state.settings.scroll_y = (self.state.settings.scroll_y + delta).clamp(0, max);
                return;
            }
            "PageDown" | "PageUp" => {
                let delta = if key == "PageDown" { 240 } else { -240 };
                let max = pl_ui::max_settings_scroll(&self.state);
                self.state.settings.scroll_y = (self.state.settings.scroll_y + delta).clamp(0, max);
                return;
            }
            "Tab" => return,
            _ => {}
        }
        self.handle_shared_input_key(ids::SETTINGS_SEARCH_INPUT, key, text);
    }

    /// Press in a text area: single click places the caret, double click selects a word, triple click selects a line; also starts a drag selection.
    fn handle_text_pointer_down(&mut self, target: TextTarget, measurer: &mut dyn TextMeasurer) {
        if matches!(target, TextTarget::Source | TextTarget::Wysiwyg) {
            let pane = match target {
                TextTarget::Source => EditorPane::Source,
                _ => EditorPane::Wysiwyg,
            };
            self.state.set_active_pane(pane);
        }
        let point = pl_view::viewport_to_design(&self.state, self.state.pointer);
        let offset = match target {
            TextTarget::Source => {
                pl_view::editor_position_to_cursor(&self.state, &self.source_cache, measurer, point)
                    .map(|(line, col)| self.state.byte_from_line_col(line, col))
            }
            TextTarget::Wysiwyg => pl_view::wysiwyg_hit_offset(
                &self.state,
                &self.cache,
                &self.layout_cache,
                measurer,
                point,
            ),
            TextTarget::Chat => Some(pl_view::chat_position_to_cursor(
                &self.state,
                measurer,
                point,
            )),
            TextTarget::ChatMessage(index) => pl_view::chat_message_hit_offset(
                &self.state,
                &self.cache,
                &self.layout_cache,
                measurer,
                index,
                point,
            ),
            TextTarget::Input(id) => Some(pl_ui::input_cursor_at(&self.state, id, point, measurer)),
        };
        let Some(offset) = offset else {
            return;
        };

        let click_count = self.state.register_text_click(target, self.state.pointer);
        match target {
            TextTarget::Source | TextTarget::Wysiwyg => match click_count {
                2 => {
                    let (start, end) = self.state.word_range_at(offset);
                    self.state.select_document_range(start, end);
                }
                3 => {
                    let (start, end) = self.state.line_range_at(offset);
                    self.state.select_document_range(start, end);
                }
                _ => self
                    .state
                    .set_document_cursor(offset, self.state.modifiers.shift),
            },
            TextTarget::Chat => match click_count {
                2 => {
                    let (start, end) = self.state.chat_word_range_at(offset);
                    self.state.select_chat_range(start, end);
                }
                3 => {
                    let len = self.state.chat_input.text.len();
                    self.state.select_chat_range(0, len);
                }
                _ => self
                    .state
                    .set_chat_cursor(offset, self.state.modifiers.shift),
            },
            TextTarget::ChatMessage(index) => match click_count {
                2 => {
                    let (start, end) = self.state.chat_message_word_range_at(index, offset);
                    self.state.select_chat_message_range(index, start, end);
                }
                3 => {
                    let len = self.state.chat_message_text_len(index);
                    self.state.select_chat_message_range(index, 0, len);
                }
                _ => self
                    .state
                    .set_chat_message_cursor(index, offset, self.state.modifiers.shift),
            },
            TextTarget::Input(id) => {
                let extend = self.state.modifiers.shift;
                if let Some(input) = self.state.input_mut(id) {
                    rr_widget::apply_text_click(input, click_count, offset, extend);
                }
            }
        }
        self.state.begin_text_drag(target);
    }

    /// Right-click: place the caret in a text area and open the menu; elsewhere, only close any existing menu.
    fn handle_right_pointer_down(
        &mut self,
        hit: Option<WidgetId>,
        focus: &mut FocusState,
        measurer: &mut dyn TextMeasurer,
    ) {
        self.state.close_context_menu();
        self.state.close_canvas_context_menu();
        self.state.close_selection_toolbar();
        self.state.close_link_toolbar();
        self.state.close_link_edit();
        self.state.close_tree_menu();
        self.state.close_tree_edit();
        self.state.close_tab_context_menu();
        self.state.cancel_tree_drag();
        if let Some(index) = hit.and_then(ids::tree_node_index) {
            let design_point = pl_view::viewport_to_design(&self.state, self.state.pointer);
            self.state.open_tree_menu(design_point, index);
            return;
        }
        let tab_index = hit.and_then(|id| ids::tab_index(id).or_else(|| ids::tab_close_index(id)));
        if let Some(index) = tab_index {
            let design_point = pl_view::viewport_to_design(&self.state, self.state.pointer);
            self.state.open_tab_context_menu(design_point, index);
            return;
        }
        let journal_body = self.state.is_journals_active() && hit == Some(ids::JOURNALS_PANE);
        let Some(target) = hit
            .and_then(text_target)
            .or_else(|| journal_body.then_some(TextTarget::Wysiwyg))
        else {
            return;
        };
        let design_point = pl_view::viewport_to_design(&self.state, self.state.pointer);
        if journal_body {
            let rect = pl_view::content_rect(&self.state);
            let layout = pl_view::journals::layout(
                &self.state,
                rect,
                &self.cache,
                &self.layout_cache,
                measurer,
            );
            if let Some((day_index, offset)) =
                pl_view::journals::hit_to_offset(&self.state, &layout, rect, design_point, false)
            {
                if self
                    .state
                    .journals()
                    .is_some_and(|journals| journals.active != day_index)
                {
                    self.sync_journal_day();
                    if let Some(journals) = self.state.journals_mut() {
                        journals.set_active(day_index);
                    }
                    self.project_journal_day();
                }
                self.state.set_active_pane(EditorPane::Wysiwyg);
                let inside_selection = self
                    .state
                    .selection_range()
                    .is_some_and(|(start, end)| offset > start && offset < end);
                if !inside_selection {
                    self.state.set_document_cursor(offset, false);
                }
            }
        } else {
            self.place_context_menu_caret(target, design_point, measurer);
        }
        if matches!(target, TextTarget::Source | TextTarget::Wysiwyg) {
            let pane = match target {
                TextTarget::Source => EditorPane::Source,
                _ => EditorPane::Wysiwyg,
            };
            self.state.set_active_pane(pane);
        }
        focus.focus(pane_id_for_target(target));
        let click_offset = self.click_offset_for_target(target, design_point, measurer);
        let table = click_offset.and_then(|offset| self.table_context_at(offset));
        self.state.open_context_menu(target, design_point, table);
    }

    /// Byte offset a right-click landed at, used to detect whether it happened inside a table.
    fn click_offset_for_target(
        &self,
        target: TextTarget,
        design_point: (i32, i32),
        measurer: &mut dyn TextMeasurer,
    ) -> Option<usize> {
        match target {
            TextTarget::Source => pl_view::editor_position_to_cursor(
                &self.state,
                &self.source_cache,
                measurer,
                design_point,
            )
            .map(|(line, col)| self.state.byte_from_line_col(line, col)),
            TextTarget::Wysiwyg => pl_view::wysiwyg_hit_offset(
                &self.state,
                &self.cache,
                &self.layout_cache,
                measurer,
                design_point,
            ),
            _ => None,
        }
    }

    /// Locate the table block containing `offset` and map it to the clicked row and column.
    fn table_context_at(&self, offset: usize) -> Option<TableMenuContext> {
        let source = self.state.source_text();
        let doc = pl_markdown::parse(&source);
        let block = doc
            .blocks
            .iter()
            .find(|block| block.kind == BlockKind::Table && block.source.contains(&offset))?;
        let BlockContent::Table {
            header_sources,
            row_sources,
            ..
        } = &block.content
        else {
            return None;
        };
        // Pick the cell whose source range is closest to the click: zero distance for
        // offsets inside a cell, distance to the nearest boundary otherwise.
        let mut best: Option<(usize, usize, usize)> = None;
        for (row, cells) in header_sources.iter().chain(row_sources.iter()).enumerate() {
            for (col, cell) in cells.iter().enumerate() {
                let distance = if cell.contains(&offset) {
                    0
                } else if offset < cell.start {
                    cell.start - offset
                } else {
                    offset - cell.end.saturating_sub(1)
                };
                if best.map_or(true, |(best_distance, _, _)| distance < best_distance) {
                    best = Some((distance, row, col));
                }
            }
        }
        let (_, row, col) = best?;
        Some(TableMenuContext {
            block_start: block.source.start,
            block_end: block.source.end,
            caret: offset,
            row,
            col,
        })
    }

    /// Keep the selection when a right-click lands inside it; otherwise place the caret at the click position.
    fn place_context_menu_caret(
        &mut self,
        target: TextTarget,
        design_point: (i32, i32),
        measurer: &mut dyn TextMeasurer,
    ) {
        let offset = match target {
            TextTarget::Source => pl_view::editor_position_to_cursor(
                &self.state,
                &self.source_cache,
                measurer,
                design_point,
            )
            .map(|(line, col)| self.state.byte_from_line_col(line, col)),
            TextTarget::Wysiwyg => pl_view::wysiwyg_hit_offset(
                &self.state,
                &self.cache,
                &self.layout_cache,
                measurer,
                design_point,
            ),
            TextTarget::Chat => Some(pl_view::chat_position_to_cursor(
                &self.state,
                measurer,
                design_point,
            )),
            TextTarget::ChatMessage(index) => pl_view::chat_message_hit_offset(
                &self.state,
                &self.cache,
                &self.layout_cache,
                measurer,
                index,
                design_point,
            ),
            TextTarget::Input(id) => Some(pl_ui::input_cursor_at(
                &self.state,
                id,
                design_point,
                measurer,
            )),
        };
        let Some(offset) = offset else {
            return;
        };
        let (start, end) = match target {
            TextTarget::Chat => self
                .state
                .chat_selection_range()
                .unwrap_or((self.state.chat_input.cursor, self.state.chat_input.cursor)),
            TextTarget::ChatMessage(index) => self
                .state
                .chat_message_selection
                .filter(|selection| selection.message == index)
                .map(|selection| selection.range())
                .unwrap_or((offset, offset)),
            _ => self
                .state
                .selection_range()
                .unwrap_or((self.state.document_offset(), self.state.document_offset())),
        };
        if offset <= start || offset >= end {
            match target {
                TextTarget::Chat => self.state.set_chat_cursor(offset, false),
                TextTarget::ChatMessage(index) => {
                    self.state.set_chat_message_cursor(index, offset, false)
                }
                _ => self.state.set_document_cursor(offset, false),
            }
        }
    }

    /// Execute a selection-toolbar button and return focus to the input box that produced the selection.
    fn handle_selection_toolbar_action(&mut self, index: usize, focus: &mut FocusState) {
        let Some(toolbar) = self.state.selection_toolbar() else {
            return;
        };
        let target = toolbar.target;
        let anchor = toolbar.anchor;
        self.state.close_selection_toolbar();
        focus.focus(pane_id_for_target(target));
        let Some((prefix, suffix, placeholder)) = pl_ui::selection_toolbar::markdown_markers(index)
        else {
            return;
        };
        self.toggle_markdown(prefix, suffix, placeholder, focus);
        self.state.refresh_selection_toolbar(target, anchor);
    }

    /// Execute a context-menu item and return focus to the corresponding input box.
    fn handle_context_menu_action(&mut self, index: usize, focus: &mut FocusState) {
        let Some(menu) = self.state.context_menu() else {
            return;
        };
        let target = menu.target;
        let table = menu.table;
        // Table item Ids decode to 10..16 but sit in menu rows 7..13; dispatch by row.
        let index = pl_ui::context_menu::menu_position(index, table.is_some());
        // Decide enablement before closing: the table-mode item set lives on the open menu.
        let enabled = pl_ui::context_menu::is_enabled(&self.state, target, index);
        self.state.close_context_menu();
        focus.focus(pane_id_for_target(target));
        if !enabled {
            return;
        }
        match index {
            0 => {
                self.state.undo();
            }
            1 => {
                self.state.redo();
            }
            2 => {
                if self.copy_selection(focus) {
                    self.cut_selection(focus);
                }
            }
            3 => {
                self.copy_selection(focus);
            }
            4 => self.paste_text(focus),
            5 => match target {
                TextTarget::ChatMessage(_) => {}
                TextTarget::Chat => {
                    if self
                        .state
                        .chat_selection_range()
                        .is_some_and(|(start, end)| end > start)
                    {
                        self.state.chat_backspace();
                    } else {
                        self.state.chat_delete_forward();
                    }
                }
                _ => {
                    if self
                        .state
                        .selection_range()
                        .is_some_and(|(start, end)| end > start)
                    {
                        self.state.backspace();
                    } else {
                        self.state.delete_forward();
                    }
                }
            },
            6 => match target {
                TextTarget::ChatMessage(index) => {
                    let len = self.state.chat_message_text_len(index);
                    self.state.select_chat_message_range(index, 0, len);
                }
                TextTarget::Chat => self.state.chat_select_all(),
                _ => {
                    let len = self.state.source_text().len();
                    self.state.select_document_range(0, len);
                }
            },
            7..=12 if table.is_some() => {
                self.apply_table_operation(table.expect("checked above"), index - 7);
            }
            7 => self.toggle_list(ListKind::Ordered, focus),
            8 => self.toggle_list(ListKind::Unordered, focus),
            9 => self.toggle_list(ListKind::Task, focus),
            _ => {}
        }
    }

    /// Apply a table context-menu operation (index into `pl_core::ids::CONTEXT_MENU_TABLE_ITEMS`).
    fn apply_table_operation(&mut self, table: TableMenuContext, operation: usize) {
        let source = self.state.source_text();
        let start = table.block_start.min(source.len());
        let end = table.block_end.min(source.len()).max(start);
        let block = source.get(start..end).unwrap_or("");
        let trailing_newline = block.ends_with('\n');
        let body = block.strip_suffix('\n').unwrap_or(block);
        let lines: Vec<&str> = body.split('\n').collect();
        let columns = lines
            .get(TABLE_DIVIDER_LINE)
            .map_or(0, |line| split_table_cells(line).len());
        let Some(new_lines) = edit_table_lines(&lines, table, operation) else {
            return;
        };
        let mut new_text = new_lines.join("\n");
        if trailing_newline && !new_lines.is_empty() {
            new_text.push('\n');
        }
        self.state.replace_document_bytes(start, end, &new_text);
        // Move the caret with the clicked cell so the user can keep typing where they were.
        let caret = table_caret_offset(&lines, &new_lines, table, operation, columns)
            .map_or(start, |offset| start + offset);
        self.state.set_document_cursor(caret, false);
    }

    /// Execute a link-toolbar button; the source offset comes from the layout snapshot taken when the toolbar was shown.
    fn handle_link_toolbar_action(&mut self, index: usize, focus: &mut FocusState) {
        let Some(toolbar) = self.state.link_toolbar().cloned() else {
            return;
        };
        self.state.close_link_toolbar();
        let source = self.state.source_text();
        let label = link_label(&source, &toolbar.link);
        match index {
            0 => {
                self.open_link_destination(&toolbar.link.destination, focus);
                focus.focus(ids::WYSIWYG_PANE);
            }
            1 => {
                self.state
                    .open_link_edit(toolbar.link.clone(), label.to_owned());
                focus.focus(ids::LINK_DIALOG_LABEL_INPUT);
            }
            2 => {
                pl_clipboard::write_text(&toolbar.link.destination);
                focus.focus(ids::WYSIWYG_PANE);
            }
            3 => {
                self.state.replace_document_bytes(
                    toolbar.link.source.start,
                    toolbar.link.source.end,
                    label,
                );
                focus.focus(ids::WYSIWYG_PANE);
            }
            _ => {}
        }
    }

    /// While the edit dialog is open, all mouse clicks are consumed inside it and not passed to the editor below.
    fn handle_link_dialog_click(
        &mut self,
        hit: Option<WidgetId>,
        focus: &mut FocusState,
        point: (i32, i32),
        measurer: &mut dyn TextMeasurer,
    ) {
        match hit {
            Some(ids::LINK_DIALOG_SAVE) => self.save_link_edit(focus),
            Some(ids::LINK_DIALOG_CANCEL) => {
                self.state.close_link_edit();
                focus.focus(ids::WYSIWYG_PANE);
            }
            Some(ids::LINK_DIALOG_LABEL_INPUT) => {
                if let Some(edit) = self.state.link_edit_mut() {
                    edit.field = LinkEditField::Label;
                }
                self.handle_shared_input_pointer_down(
                    ids::LINK_DIALOG_LABEL_INPUT,
                    focus,
                    point,
                    measurer,
                );
            }
            Some(ids::LINK_DIALOG_DESTINATION_INPUT) => {
                if let Some(edit) = self.state.link_edit_mut() {
                    edit.field = LinkEditField::Destination;
                }
                self.handle_shared_input_pointer_down(
                    ids::LINK_DIALOG_DESTINATION_INPUT,
                    focus,
                    point,
                    measurer,
                );
            }
            _ => {}
        }
    }

    /// Keyboard interaction in the edit dialog: Tab switches fields, Enter saves, Esc cancels.
    fn handle_link_dialog_key(&mut self, key: &str, text: Option<&str>, focus: &mut FocusState) {
        match key {
            "Escape" => {
                self.state.close_link_edit();
                focus.focus(ids::WYSIWYG_PANE);
                return;
            }
            "Enter" | "NumpadEnter" => {
                self.save_link_edit(focus);
                return;
            }
            "Tab" => {
                if let Some(edit) = self.state.link_edit_mut() {
                    edit.toggle_field();
                }
                let field = self.state.link_edit().map(|edit| edit.field);
                focus.focus(match field {
                    Some(LinkEditField::Destination) => ids::LINK_DIALOG_DESTINATION_INPUT,
                    _ => ids::LINK_DIALOG_LABEL_INPUT,
                });
                return;
            }
            _ => {}
        }
        let Some(id) = self.state.link_edit().map(|edit| match edit.field {
            LinkEditField::Label => ids::LINK_DIALOG_LABEL_INPUT,
            LinkEditField::Destination => ids::LINK_DIALOG_DESTINATION_INPUT,
        }) else {
            return;
        };
        self.handle_shared_input_key(id, key, text);
    }

    /// Write the edited text and address back into the original link's source range.
    fn save_link_edit(&mut self, focus: &mut FocusState) {
        let Some(edit) = self.state.link_edit().cloned() else {
            return;
        };
        let label = edit.label.text.trim();
        if label.is_empty() || edit.destination.text.trim().is_empty() {
            return;
        }
        let replacement = format!(
            "[{}]({})",
            escape_link_label(label),
            escape_link_destination(edit.destination.text.trim())
        );
        self.state.close_link_edit();
        self.state.replace_document_bytes(
            edit.link.source.start,
            edit.link.source.end,
            &replacement,
        );
        focus.focus(ids::WYSIWYG_PANE);
    }

    /// Open http(s)/mailto links with the system; `.md` files or same-name notes navigate within the current vault.
    fn open_link_destination(&mut self, destination: &str, focus: &mut FocusState) -> bool {
        let target = destination.trim();
        if target.is_empty() {
            return false;
        }
        if target.starts_with("http://")
            || target.starts_with("https://")
            || target.starts_with("mailto:")
        {
            return launch_external_link(target);
        }
        if target.contains('@') {
            return launch_external_link(&format!("mailto:{target}"));
        }
        let path_part = target.split('#').next().unwrap_or("").trim();
        if path_part.is_empty() {
            return false;
        }
        let path = Path::new(path_part);
        let is_note = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
            || self.state.docs.iter().any(|doc| doc.title == path_part);
        if !is_note {
            return false;
        }
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.state.vault_root.join(path)
        };
        let id =
            self.state.docs.iter().find(|doc| {
                doc.path.as_deref() == Some(absolute.as_path()) || doc.title == path_part
            });
        if let Some(id) = id.map(|doc| doc.id) {
            self.state.open_doc(id);
        } else if absolute.exists() {
            self.state.open_path(path);
        } else {
            return false;
        }
        focus.focus(pane_id(self.state.active_editor.active_pane));
        true
    }

    /// In Split mode, synchronize the other pane's scroll by content position.
    fn sync_split_scroll(&mut self, target: ScrollTarget, measurer: &mut dyn TextMeasurer) {
        pl_view::sync_split_scroll(
            &mut self.state,
            target,
            &self.cache,
            &self.layout_cache,
            &self.source_cache,
            measurer,
        );
    }

    /// Press on a scrollbar: clicking outside the thumb jumps directly, and the thumb travel is recorded for dragging.
    fn press_scrollbar(
        &mut self,
        target: ScrollTarget,
        design_y: i32,
        measurer: &mut dyn TextMeasurer,
    ) {
        let (geometry, current) = match target {
            ScrollTarget::Doc => {
                let (pane, _) = pl_view::panes(&self.state);
                let max_scroll = pl_view::source_editor::source_max_scroll(
                    &self.state,
                    pane,
                    &self.source_cache,
                    measurer,
                );
                let geometry = scrollbar_geometry(
                    pane.y,
                    pane.height,
                    pane.height + max_scroll,
                    self.state.active_editor.doc_scroll_y,
                );
                (geometry, self.state.active_editor.doc_scroll_y)
            }
            ScrollTarget::Wysiwyg => {
                let (_, pane) = pl_view::panes(&self.state);
                let max_scroll = pl_view::wysiwyg_max_scroll(
                    &self.state,
                    &self.cache,
                    &self.layout_cache,
                    measurer,
                );
                let geometry = scrollbar_geometry(
                    pane.y,
                    pane.height,
                    pane.height + max_scroll,
                    self.state.active_editor.wysiwyg_scroll_y,
                );
                (geometry, self.state.active_editor.wysiwyg_scroll_y)
            }
            ScrollTarget::Tree => {
                let viewport = pl_view::sidebar_tree_rect(&self.state);
                let max_scroll = pl_view::sidebar_tree_max_scroll(&self.state);
                let geometry = scrollbar_geometry(
                    viewport.y,
                    viewport.height,
                    viewport.height + max_scroll,
                    self.state.tree_scroll_y,
                );
                (geometry, self.state.tree_scroll_y)
            }
            ScrollTarget::Chat => {
                let travel = pl_ui::chat::chat_scroll_travel(
                    pl_view::chat_panel_rect(&self.state),
                    self.state.chat_input_height,
                );
                self.state.begin_scroll_drag(target, design_y, travel);
                return;
            }
            ScrollTarget::Journals => {
                let rect = pl_view::content_rect(&self.state);
                let layout = pl_view::journals::layout(
                    &self.state,
                    rect,
                    &self.cache,
                    &self.layout_cache,
                    measurer,
                );
                let max_scroll = pl_view::journals::max_scroll(&layout, rect);
                let current = self.state.journals().map_or(0, |state| state.scroll_y);
                let geometry =
                    scrollbar_geometry(rect.y, rect.height, rect.height + max_scroll, current);
                (geometry, current)
            }
            ScrollTarget::Search => {
                let dialog = pl_ui::dialog_rect(&self.state);
                let list = pl_ui::search_dialog::result_list_rect(dialog);
                let max_scroll = pl_ui::max_result_scroll(&self.state, dialog);
                let current = self.state.search.scroll_y;
                let geometry =
                    scrollbar_geometry(list.y, list.height, list.height + max_scroll, current);
                (geometry, current)
            }
            ScrollTarget::SlashMenu => {
                let Some(geometry) = pl_ui::slash_menu::scrollbar_geometry(&self.state) else {
                    return;
                };
                let current = self.state.slash_menu().map_or(0, |menu| menu.scroll_y);
                (geometry, current)
            }
        };

        let travel = geometry.travel();
        let scroll_y = scrollbar_click_scroll_y(geometry, design_y).unwrap_or(current);
        self.state.scroll_to(target, scroll_y, geometry.max_scroll);
        self.sync_split_scroll(target, measurer);
        self.state.begin_scroll_drag(target, design_y, travel);
    }

    /// Click the journal aggregation page: switch the active date, then reuse the single-file WYSIWYG caret positioning.
    /// Click a task checkbox on the journals page: locate the corresponding date, then reuse the editor's task toggle.
    fn handle_journal_checkbox_click(
        &mut self,
        id: WidgetId,
        point: (i32, i32),
        focus: &mut FocusState,
        measurer: &mut dyn TextMeasurer,
    ) {
        let Some(offset) = ids::task_checkbox_offset(id) else {
            return;
        };
        let design_point = pl_view::viewport_to_design(&self.state, point);
        let rect = pl_view::content_rect(&self.state);
        let layout =
            pl_view::journals::layout(&self.state, rect, &self.cache, &self.layout_cache, measurer);
        let Some(day_index) =
            pl_view::journals::section_at_point(&self.state, &layout, rect, design_point)
        else {
            return;
        };
        if self
            .state
            .journals()
            .is_some_and(|journals| journals.active != day_index)
        {
            self.sync_journal_day();
            if let Some(journals) = self.state.journals_mut() {
                journals.set_active(day_index);
            }
            self.project_journal_day();
        }
        let offset = offset.min(self.state.source_text().len());
        self.state.set_active_pane(EditorPane::Wysiwyg);
        self.state.set_wysiwyg_cursor(offset);
        pl_edit::toggle_task_at_cursor(self.state.editor_mut());
        self.state.set_wysiwyg_cursor(offset);
        focus.focus(ids::WYSIWYG_PANE);
        self.sync_journal_day();
    }

    fn handle_journals_pointer_down(
        &mut self,
        point: (i32, i32),
        focus: &mut FocusState,
        measurer: &mut dyn TextMeasurer,
    ) {
        let design_point = pl_view::viewport_to_design(&self.state, point);
        let rect = pl_view::content_rect(&self.state);
        let layout =
            pl_view::journals::layout(&self.state, rect, &self.cache, &self.layout_cache, measurer);
        focus.focus(ids::WYSIWYG_PANE);
        let Some((day_index, offset)) =
            pl_view::journals::hit_to_offset(&self.state, &layout, rect, design_point, false)
        else {
            return;
        };
        if self
            .state
            .journals()
            .is_some_and(|journals| journals.active != day_index)
        {
            self.sync_journal_day();
            if let Some(journals) = self.state.journals_mut() {
                journals.set_active(day_index);
            }
            self.project_journal_day();
        }
        self.state.set_active_pane(EditorPane::Wysiwyg);
        let click_count = self
            .state
            .register_text_click(TextTarget::Wysiwyg, self.state.pointer);
        match click_count {
            2 => {
                let (start, end) = self.state.word_range_at(offset);
                self.state.select_document_range(start, end);
            }
            3 => {
                let (start, end) = self.state.line_range_at(offset);
                self.state.select_document_range(start, end);
            }
            _ => self
                .state
                .set_document_cursor(offset, self.state.modifiers.shift),
        }
        self.state.begin_text_drag(TextTarget::Wysiwyg);
    }

    /// Click a calendar widget: change month, return to today, or select a date cell.
    fn handle_calendar_click(
        &mut self,
        id: WidgetId,
        focus: &mut FocusState,
        measurer: &mut dyn TextMeasurer,
    ) {
        match id {
            ids::CALENDAR_PREV_MONTH => self.state.calendar_mut().shift_month(-1),
            ids::CALENDAR_NEXT_MONTH => self.state.calendar_mut().shift_month(1),
            ids::CALENDAR_TODAY => self.state.calendar_mut().go_today(),
            _ => {
                if let Some(index) = ids::calendar_day_index(id) {
                    let rect = pl_view::content_rect(&self.state);
                    let layout = pl_view::calendar::layout(&self.state, rect, measurer);
                    if let Some(date) = pl_view::calendar::cell_date(&layout, index) {
                        self.state.calendar_mut().select(date);
                    }
                }
            }
        }
        focus.focus(ids::CALENDAR_PANE);
    }

    /// Calendar task drag-and-drop: move a task row from the source date file to the target date file.
    fn handle_calendar_task_drop(&mut self, drag: &CalendarTaskDrag, target_cell: usize) {
        if self.state.vault_root.as_os_str().is_empty() {
            return;
        }
        let Some(target_date) = self
            .state
            .calendar()
            .visible_days()
            .get(target_cell)
            .copied()
        else {
            return;
        };
        let source = JournalDate::from(drag.date);
        let target = JournalDate::from(target_date);
        let root = self.state.vault_root.clone();
        let Ok(Some(moved)) = pl_core::journals::move_task(&root, source, target, drag.task) else {
            return;
        };
        if let Some(journals) = self.state.journals_mut() {
            journals.reload_body(source, moved.source_body);
            journals.reload_body(target, moved.target_body);
        }
        self.state.refresh_file_tree(pl_vault::scan_tree(&root));
        self.state.calendar_mut().select(target_date);
    }

    /// Keyboard navigation on the calendar page: arrow keys move the selected date by day/week, Home returns to today.
    fn handle_calendar_key(&mut self, key: &str, focus: &mut FocusState) {
        match key {
            "ArrowLeft" => self.state.calendar_mut().move_selected(-1),
            "ArrowRight" => self.state.calendar_mut().move_selected(1),
            "ArrowUp" => self.state.calendar_mut().move_selected(-7),
            "ArrowDown" => self.state.calendar_mut().move_selected(7),
            "Home" => self.state.calendar_mut().go_today(),
            "Escape" => {
                focus.clear();
                return;
            }
            _ => {}
        }
        focus.focus(ids::CALENDAR_PANE);
    }

    /// Keyboard input for the Journals virtual page; it does not touch ordinary documents' undo or edit state.
    fn handle_journals_key(&mut self, key: &str, text: Option<&str>, focus: &mut FocusState) {
        let cmd = self.state.modifiers.control || self.state.modifiers.meta;
        let extend = self.state.modifiers.shift;

        if cmd {
            match key.to_ascii_lowercase().as_str() {
                "a" => {
                    if let Some(journals) = self.state.journals_mut() {
                        journals.select_all();
                    }
                    return;
                }
                "c" => {
                    if let Some(journals) = self.state.journals() {
                        if let Some(selected) = journals.selection_text() {
                            if !selected.is_empty() {
                                pl_clipboard::write_text(&selected);
                            }
                        }
                    }
                    return;
                }
                "x" => {
                    let selected = self
                        .state
                        .journals()
                        .and_then(|journals| journals.selection_text())
                        .unwrap_or_default();
                    if !selected.is_empty() {
                        pl_clipboard::write_text(&selected);
                        if let Some(journals) = self.state.journals_mut() {
                            journals.insert_text("");
                        }
                    }
                    return;
                }
                "v" => {
                    if self.paste_image(focus) {
                        return;
                    }
                    if let Some(value) = pl_clipboard::read_text() {
                        if let Some(journals) = self.state.journals_mut() {
                            journals.insert_text(&value);
                        }
                    }
                    return;
                }
                _ => {}
            }
            if key.to_ascii_lowercase().chars().count() == 1 {
                return;
            }
        }

        if let Some(journals) = self.state.journals_mut() {
            match key {
                "Backspace" => journals.backspace(),
                "Delete" => journals.delete_forward(),
                "Enter" | "NumpadEnter" => journals.insert_text("\n"),
                "ArrowLeft" => journals.move_cursor(-1, extend),
                "ArrowRight" => journals.move_cursor(1, extend),
                "ArrowUp" => journals.move_vertical(-1),
                "ArrowDown" => journals.move_vertical(1),
                "Home" => journals.move_home(),
                "End" => journals.move_end(),
                "Escape" => {
                    journals.clear_selection();
                    journals.clear_preedit();
                    focus.clear();
                }
                _ => {
                    if !cmd {
                        if let Some(value) = text {
                            journals.insert_text(value);
                        }
                    }
                }
            }
        }
    }

    /// Update the selection's active end during a drag; auto-scroll near the top or bottom edge.
    fn update_text_drag(
        &mut self,
        target: TextTarget,
        point: (i32, i32),
        measurer: &mut dyn TextMeasurer,
    ) {
        let design_point = pl_view::viewport_to_design(&self.state, point);
        if self.state.is_journals_active() {
            let rect = pl_view::content_rect(&self.state);
            let layout = pl_view::journals::layout(
                &self.state,
                rect,
                &self.cache,
                &self.layout_cache,
                measurer,
            );
            let max_scroll = pl_view::journals::max_scroll(&layout, rect);
            if design_point.1 >= rect.bottom() - 18 {
                self.state.scroll_journals(1.0, max_scroll);
            } else if design_point.1 <= rect.y + 18 {
                self.state.scroll_journals(-1.0, max_scroll);
            }
            if let Some((_, offset)) =
                pl_view::journals::hit_to_offset(&self.state, &layout, rect, design_point, true)
            {
                self.state.extend_selection_to(offset);
            }
            return;
        }
        let (source, wysiwyg) = pl_view::panes(&self.state);
        match target {
            TextTarget::Source => {
                let max_scroll = pl_view::source_editor::source_max_scroll(
                    &self.state,
                    source,
                    &self.source_cache,
                    measurer,
                );
                if design_point.1 >= source.bottom() - 18 {
                    self.state.scroll_doc(1.0, max_scroll);
                } else if design_point.1 <= source.y + 18 {
                    self.state.scroll_doc(-1.0, max_scroll);
                }
                self.sync_split_scroll(ScrollTarget::Doc, measurer);
            }
            TextTarget::Wysiwyg => {
                let max_scroll = pl_view::wysiwyg_max_scroll(
                    &self.state,
                    &self.cache,
                    &self.layout_cache,
                    measurer,
                );
                if design_point.1 >= wysiwyg.bottom() - 18 {
                    self.state.scroll_wysiwyg(1.0, max_scroll);
                } else if design_point.1 <= wysiwyg.y + 18 {
                    self.state.scroll_wysiwyg(-1.0, max_scroll);
                }
                self.sync_split_scroll(ScrollTarget::Wysiwyg, measurer);
            }
            TextTarget::Chat | TextTarget::ChatMessage(_) | TextTarget::Input(_) => {}
        }

        let offset = match target {
            TextTarget::Source => pl_view::clamped_editor_position_to_cursor(
                &self.state,
                &self.source_cache,
                measurer,
                design_point,
            )
            .map(|(line, col)| self.state.byte_from_line_col(line, col)),
            TextTarget::Wysiwyg => pl_view::clamped_wysiwyg_hit_offset(
                &self.state,
                &self.cache,
                &self.layout_cache,
                measurer,
                design_point,
            ),
            TextTarget::Chat => Some(pl_view::chat_position_to_cursor(
                &self.state,
                measurer,
                design_point,
            )),
            TextTarget::ChatMessage(index) => pl_view::chat_message_hit_offset(
                &self.state,
                &self.cache,
                &self.layout_cache,
                measurer,
                index,
                design_point,
            ),
            TextTarget::Input(id) => Some(pl_ui::input_cursor_at(
                &self.state,
                id,
                design_point,
                measurer,
            )),
        };
        if let Some(offset) = offset {
            self.state.extend_selection_to(offset);
        }
    }

    /// Single-click a tree row: expand/collapse a folder, or open a file in the editor.
    fn handle_tree_click(&mut self, index: usize) {
        if self
            .state
            .visible_tree_rows()
            .get(index)
            .is_some_and(|row| row.is_dir)
        {
            self.state.toggle_tree_row(index);
            let max_scroll = pl_view::sidebar_tree_max_scroll(&self.state);
            self.state.clamp_tree_scroll(max_scroll);
        } else {
            self.state.open_tree_file(index);
        }
    }

    /// Click a pinned (sticky) ancestor row: expand/collapse that folder, like clicking the
    /// row itself while it is scrolled into view.
    fn handle_tree_sticky_click(&mut self, slot: usize) {
        let viewport_height = pl_view::sidebar_tree_rect(&self.state).height;
        let sticky = self.state.sticky_tree_rows(viewport_height);
        let Some(row) = sticky.get(slot) else {
            return;
        };
        let path = row.path.clone();
        self.state.toggle_expanded_dir(&path);
        let max_scroll = pl_view::sidebar_tree_max_scroll(&self.state);
        self.state.clamp_tree_scroll(max_scroll);
    }

    /// Drag-and-drop: move the entry to the target folder and refresh the tree.
    fn handle_tree_move(&mut self, from: &Path, to: &Path) {
        let root = self.state.vault_root.clone();
        let Ok(path) = pl_vault::move_entry(&root, from, to) else {
            return;
        };
        self.state.update_doc_paths(from, Some(&path));
        self.state.rename_expanded_dir(from, &path);
        self.state.refresh_file_tree(pl_vault::scan_tree(&root));
        self.state.expand_tree_dir(to.to_path_buf());
        if root.join(&path).is_dir() {
            self.state.expand_tree_dir(path);
        }
    }

    /// Action buttons on the right of the Vault row: create at root, refresh, collapse all, close folder.
    fn handle_vault_action(&mut self, index: usize) {
        let root = self.state.vault_root.clone();
        if root.as_os_str().is_empty() {
            return;
        }
        match index {
            0 | 1 => {
                let created = if index == 0 {
                    pl_vault::create_file(&root, Path::new(""), "New File")
                } else {
                    pl_vault::create_dir(&root, Path::new(""), "New Folder")
                };
                if let Ok(path) = created {
                    self.state.refresh_file_tree(pl_vault::scan_tree(&root));
                    self.state.expand_tree_dir(PathBuf::new());
                    if index == 1 {
                        self.state.expand_tree_dir(path.clone());
                    }
                    self.begin_row_rename(path);
                }
            }
            2 => {
                self.state.refresh_file_tree(pl_vault::scan_tree(&root));
            }
            3 => {
                self.state.set_tree_state(true, Vec::new());
            }
            4 => {
                self.sync_journal_day();
                self.state.save_current_doc();
                self.persist_session();
                self.state.close_vault();
                self.persist_config();
                self.saved_config_revision = self.config_revision();
                self.saved_session_revision = session_revision(&session_state(&self.state));
            }
            _ => {}
        }
    }

    /// File-tree context-menu actions.
    /// Put an existing entry into rename state at its tree row.
    fn begin_row_rename(&mut self, path: PathBuf) {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(index) = self.state.tree_row_index(&path) {
            let viewport_height = pl_view::sidebar_tree_rect(&self.state).height;
            self.state.scroll_tree_row_into_view(index, viewport_height);
        }
        self.state.begin_tree_edit(path, name);
    }

    fn handle_tree_menu_action(&mut self, index: usize) {
        let Some(menu) = self.state.tree_menu().cloned() else {
            return;
        };
        // Availability of rename/delete depends on the current menu path and must be checked before closing the menu.
        let enabled = pl_ui::tree_menu::is_enabled(&self.state, index);
        self.state.close_tree_menu();
        if !enabled {
            return;
        }
        match index {
            0 | 1 => {
                let parent = if menu.is_dir {
                    menu.path.clone()
                } else {
                    menu.path
                        .parent()
                        .unwrap_or_else(|| Path::new(""))
                        .to_path_buf()
                };
                let root = self.state.vault_root.clone();
                let created = if index == 0 {
                    pl_vault::create_file(&root, &parent, "New File")
                } else {
                    pl_vault::create_dir(&root, &parent, "New Folder")
                };
                if let Ok(path) = created {
                    self.state.refresh_file_tree(pl_vault::scan_tree(&root));
                    self.state.expand_tree_dir(parent);
                    if index == 1 {
                        self.state.expand_tree_dir(path.clone());
                    }
                    self.begin_row_rename(path);
                }
            }
            2 => self.begin_row_rename(menu.path.clone()),
            3 => {
                let root = self.state.vault_root.clone();
                if pl_vault::trash_entry(&root, &menu.path).is_ok() {
                    self.state.update_doc_paths(&menu.path, None);
                    self.state.remove_expanded_under(&menu.path);
                    self.state.refresh_file_tree(pl_vault::scan_tree(&root));
                }
            }
            _ => {}
        }
    }

    /// Tab context menu: close a tab or copy the target tab's path.
    fn handle_tab_context_menu_action(&mut self, index: usize) {
        let Some(menu) = self.state.tab_context_menu() else {
            return;
        };
        let enabled = pl_ui::chrome::tab_context_menu_is_enabled(&self.state, index);
        self.state.close_tab_context_menu();
        if !enabled {
            return;
        }
        let tab_index = menu.tab_index;
        match index {
            0 => self.state.close_tab(tab_index),
            1 => self.state.close_all_tabs(),
            2 => self.state.close_other_tabs(tab_index),
            3 => self.state.close_tabs_to_right(tab_index),
            4 => self.state.close_tabs_to_left(tab_index),
            5 | 6 => {
                let Some(path) = self.state.tab_doc_path(tab_index).map(Path::to_path_buf) else {
                    return;
                };
                let value = if index == 5 {
                    path.strip_prefix(&self.state.vault_root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .into_owned()
                } else {
                    path.to_string_lossy().into_owned()
                };
                pl_clipboard::write_text(&value);
            }
            _ => {}
        }
    }

    /// Commit an in-place rename and synchronize open documents.
    fn commit_tree_edit(&mut self) {
        let Some(edit) = self.state.tree_edit.take() else {
            return;
        };
        let name = edit.input.text.trim();
        if name.is_empty() {
            return;
        }
        let root = self.state.vault_root.clone();
        let Ok(path) = pl_vault::rename_entry(&root, &edit.target, name) else {
            return;
        };
        self.state.update_doc_paths(&edit.target, Some(&path));
        self.state.rename_expanded_dir(&edit.target, &path);
        self.state.refresh_file_tree(pl_vault::scan_tree(&root));
        if root.join(&path).is_dir() {
            self.state.expand_tree_dir(path);
        }
    }

    /// Switch tabs; on first load of the Journal virtual page, refresh the file tree and set focus accordingly.
    fn activate_tab_clicked(&mut self, index: usize, focus: &mut FocusState) {
        let creates_journal = matches!(self.state.tabs.get(index), Some(TabTarget::Journals))
            && self.state.journals.is_none();
        self.sync_journal_day();
        self.state.activate_tab(index);
        if creates_journal {
            let root = self.state.vault_root.clone();
            self.state.refresh_file_tree(pl_vault::scan_tree(&root));
        }
        if self.state.is_journals_active() {
            // The Journals tab owns its own Editor; only project when the date's body changed.
            let body_changed = self
                .state
                .journals()
                .and_then(|journals| journals.active_day())
                .is_some_and(|day| day.body.text != self.state.active_editor.source_text());
            if body_changed {
                self.project_journal_day();
            }
            focus.focus(ids::WYSIWYG_PANE);
        }
        if self.state.is_calendar_active() {
            focus.focus(ids::CALENDAR_PANE);
        }
    }

    fn handle_click(
        &mut self,
        hit: Option<WidgetId>,
        focus: &mut FocusState,
        measurer: &mut dyn TextMeasurer,
    ) {
        let Some(id) = hit else {
            return;
        };
        if self.state.chat_history.open
            && (id == ids::CHAT_HISTORY_SEARCH_INPUT
                || id == ids::CHAT_HISTORY_SCROLL
                || ids::chat_history_entry_index(id).is_some())
        {
            self.handle_chat_history_click(hit, focus, self.state.pointer, measurer);
            return;
        }
        if self.state.mode == ViewMode::Canvas && self.handle_canvas_toolbar_click(id, focus) {
            return;
        }
        if self.handle_canvas_property_click(id, focus) {
            return;
        }
        if let Some(slot) = ids::canvas_embedded_index(id) {
            self.open_embedded_canvas(slot);
            return;
        }
        // Task-row Ids numerically fall in the checkbox range; on the calendar page always treat them as date cells to avoid toggling task marks by mistake.
        if self.state.is_calendar_active() {
            if let Some((cell, _)) = ids::calendar_task_index(id) {
                self.handle_calendar_click(ids::calendar_day(cell), focus, measurer);
                return;
            }
        }
        if let Some(index) = ids::link_toolbar_index(id) {
            self.handle_link_toolbar_action(index, focus);
            return;
        }
        match id {
            ids::LINK_DIALOG_SAVE
            | ids::LINK_DIALOG_CANCEL
            | ids::LINK_DIALOG_LABEL_INPUT
            | ids::LINK_DIALOG_DESTINATION_INPUT => {
                self.handle_link_dialog_click(Some(id), focus, self.state.pointer, measurer);
                return;
            }
            ids::LINK_DIALOG => return,
            _ => {}
        }
        if let Some(start) = ids::code_language_toggle_offset(id) {
            if self
                .state
                .code_language_menu()
                .is_some_and(|menu| menu.block_start == start)
            {
                self.state.close_code_language_menu();
            } else {
                let anchor = pl_view::viewport_to_design(&self.state, self.state.pointer);
                self.state.open_code_language_menu(anchor, start);
            }
            return;
        }
        if let Some(start) = ids::code_copy_offset(id) {
            self.copy_code_block(start);
            return;
        }
        if let Some(start) = ids::details_toggle_offset(id) {
            self.state.toggle_details(start);
            return;
        }
        if let Some(target) = ids::footnote_jump_offset(id) {
            if self.state.modifiers.control {
                self.handle_text_pointer_down(TextTarget::Wysiwyg, measurer);
            } else {
                self.jump_to_footnote(target, focus, measurer);
            }
            return;
        }
        if let Some(offset) = ids::task_checkbox_offset(id) {
            let offset = offset.min(self.state.source_text().len());
            self.state.set_active_pane(EditorPane::Wysiwyg);
            self.state.set_wysiwyg_cursor(offset);
            pl_edit::toggle_task_at_cursor(self.state.editor_mut());
            self.state.set_wysiwyg_cursor(offset);
            focus.focus(ids::WYSIWYG_PANE);
            return;
        }
        if let Some(index) = ids::search_result_index(id) {
            if self.state.search.showing_recent() {
                self.open_search_recent(index, focus);
            } else {
                self.jump_to_search_hit(index, focus);
            }
            return;
        }
        if let Some(index) = ids::related_detail_row_index(id) {
            self.jump_to_related_detail(index, focus, measurer);
            return;
        }
        if let Some(index) = ids::related_doc_index(id) {
            let Some(doc_id) = self
                .state
                .related_items()
                .get(index)
                .map(|item| item.doc_id)
            else {
                return;
            };
            self.state.open_doc(doc_id);
            focus.focus(pane_id(self.state.active_editor.active_pane));
            return;
        }
        if id == ids::SEARCH_CASE_TOGGLE {
            self.state.search.case_sensitive = !self.state.search.case_sensitive;
            self.refresh_search();
            return;
        }
        if id == ids::SEARCH_CLOSE {
            self.state.close_search();
            focus.clear();
            return;
        }
        if id == ids::SETTINGS_TOOL {
            self.open_settings(focus);
            return;
        }
        if let Some(index) = ids::selection_toolbar_index(id) {
            self.handle_selection_toolbar_action(index, focus);
            return;
        }
        if let Some(index) = ids::context_menu_index(id) {
            self.handle_context_menu_action(index, focus);
            return;
        }
        if let Some(index) = ids::tree_menu_index(id) {
            self.handle_tree_menu_action(index);
            return;
        }
        if let Some(index) = ids::tab_context_menu_index(id) {
            self.handle_tab_context_menu_action(index);
            return;
        }
        if let Some(index) = ids::tab_menu_index(id) {
            self.activate_tab_clicked(index, focus);
            self.state.close_tab_menu();
            return;
        }
        if let Some(index) = ids::sidebar_doc_index(id) {
            let entries = mock::sidebar_entries();
            if let Some(entry) = entries.get(index) {
                match entry.target {
                    TabTarget::Journals => {
                        self.sync_journal_day();
                        let created = self.state.open_journals();
                        if created {
                            let root = self.state.vault_root.clone();
                            self.state.refresh_file_tree(pl_vault::scan_tree(&root));
                        }
                        if self.state.journals.is_some() {
                            self.project_journal_day();
                            focus.focus(ids::WYSIWYG_PANE);
                        }
                    }
                    TabTarget::Calendar => {
                        self.state.open_calendar();
                        focus.focus(ids::CALENDAR_PANE);
                    }
                    TabTarget::Doc(doc_id) => self.state.open_doc(doc_id),
                }
            }
            return;
        }
        if let Some(index) = ids::tab_index(id) {
            self.activate_tab_clicked(index, focus);
            return;
        }
        if let Some(index) = ids::tab_close_index(id) {
            self.state.close_tab(index);
            return;
        }
        if self.state.is_calendar_active()
            && (matches!(
                id,
                ids::CALENDAR_PANE
                    | ids::CALENDAR_PREV_MONTH
                    | ids::CALENDAR_NEXT_MONTH
                    | ids::CALENDAR_TODAY
            ) || ids::calendar_day_index(id).is_some())
        {
            self.handle_calendar_click(id, focus, measurer);
            return;
        }

        let point = pl_view::viewport_to_design(&self.state, self.state.pointer);
        if let Some(index) = hit.and_then(ids::chat_mode_menu_index) {
            let mode = match index {
                0 => ChatMode::Qa,
                1 => ChatMode::Agent,
                _ => return,
            };
            self.state.set_chat_mode(mode);
            return;
        }
        match id {
            ids::TAB_MORE => {
                if self.state.tab_menu().is_some() {
                    self.state.close_tab_menu();
                } else if !self.state.tabs.is_empty() {
                    self.state.open_tab_menu(point);
                }
            }
            ids::MODE_TOGGLE => self.state.toggle_mode(),
            ids::SOURCE_TOOL => self.state.set_mode(ViewMode::Source),
            ids::BLOCKS_TOOL => self.state.set_mode(ViewMode::Wysiwyg),
            ids::SPLIT_TOOL => self.state.set_mode(ViewMode::Split),
            ids::SIDEBAR_TOGGLE => self.state.toggle_sidebar(),
            ids::TREE_GROUP_TOGGLE => self.state.toggle_tree_root(),
            ids::OPEN_FOLDER => self.open_folder(),
            ids::CHAT_TOGGLE => self.state.toggle_chat(),
            ids::CHAT_TAB => self.state.set_side_panel_page(SidePanelPage::Chat),
            ids::RELATED_TAB => self.state.set_side_panel_page(SidePanelPage::Related),
            ids::RELATED_BACKLINKS_TOGGLE => {
                self.state.related_backlinks_expanded = !self.state.related_backlinks_expanded;
            }
            ids::RELATED_OUTLINKS_TOGGLE => {
                self.state.related_outlinks_expanded = !self.state.related_outlinks_expanded;
            }
            ids::RELATED_OUTLINE_TOGGLE => {
                self.state.related_outline_expanded = !self.state.related_outline_expanded;
            }
            ids::RELATED_TASKS_TOGGLE => {
                self.state.related_tasks_expanded = !self.state.related_tasks_expanded;
            }
            ids::CHAT_TOOLS_TOGGLE => {
                self.state.chat_tools_expanded = !self.state.chat_tools_expanded;
            }
            ids::CHAT_SEND => {
                self.submit_chat();
            }
            ids::CHAT_MODE_TOGGLE => {
                if self.state.chat_mode_menu().is_some() {
                    self.state.close_chat_mode_menu();
                } else {
                    self.state.open_chat_mode_menu(point);
                }
            }
            ids::CHAT_NEW => {
                self.state.close_chat_history();
                self.state.start_new_chat();
                self.persist_chat_history();
            }
            ids::CHAT_HISTORY => {
                if self.state.chat_history.open {
                    self.state.close_chat_history();
                    focus.clear();
                } else {
                    self.state.show_chat_history();
                    self.persist_chat_history();
                    focus.focus(ids::CHAT_HISTORY_SEARCH_INPUT);
                }
            }
            ids::SIDEBAR_SPLITTER => self.state.begin_splitter_drag(Splitter::Sidebar, point.0),
            ids::CHAT_SPLITTER => self.state.begin_splitter_drag(Splitter::Chat, point.0),
            ids::CHAT_INPUT_RESIZER => self.state.begin_chat_input_resize(point.1),
            ids::TREE_EDIT => {
                self.handle_shared_input_pointer_down(ids::TREE_EDIT, focus, point, measurer);
            }
            ids::SPLIT_DIVIDER
            | ids::CHAT_INPUT
            | ids::DOC_SCROLL
            | ids::WYSIWYG_SCROLL
            | ids::CHAT_SCROLL
            | ids::WINDOW_MINIMIZE
            | ids::WINDOW_MAXIMIZE
            | ids::WINDOW_CLOSE => {}
            id => {
                if let Some(index) = ids::vault_action_index(id) {
                    self.handle_vault_action(index);
                }
            }
        }

        if matches!(
            id,
            ids::MODE_TOGGLE | ids::SOURCE_TOOL | ids::BLOCKS_TOOL | ids::SPLIT_TOOL
        ) {
            focus.focus(pane_id(self.state.active_editor.active_pane));
        }
    }

    /// Apply clipboard shortcuts and standard editing keys to a shared `TextInput`.
    fn handle_shared_input_key(&mut self, id: WidgetId, key: &str, text: Option<&str>) -> bool {
        let modifiers = self.state.modifiers;
        let Some(input) = self.state.input_mut(id) else {
            return false;
        };
        if rr_widget::handle_text_clipboard_key(input, key, modifiers, &pl_clipboard::PlClipboard) {
            return true;
        }
        rr_widget::handle_text_key(input, key, text, modifiers, false)
    }

    /// Handle single, double, and triple clicks plus drag selection on a shared `TextInput`.
    fn handle_shared_input_pointer_down(
        &mut self,
        id: WidgetId,
        focus: &mut FocusState,
        point: (i32, i32),
        measurer: &mut dyn TextMeasurer,
    ) {
        let design = pl_view::viewport_to_design(&self.state, point);
        let offset = pl_ui::input_cursor_at(&self.state, id, design, measurer);
        let target = TextTarget::Input(id);
        let click_count = self.state.register_text_click(target, point);
        let extend = self.state.modifiers.shift;
        if let Some(input) = self.state.input_mut(id) {
            rr_widget::apply_text_click(input, click_count, offset, extend);
        }
        self.state.begin_text_drag(target);
        focus.focus(id);
    }

    fn selected_text(&self, focus: &FocusState) -> Option<String> {
        if let Some(index) = focus.focused().and_then(ids::chat_message_index) {
            if self
                .state
                .chat_message_selection
                .is_some_and(|selection| selection.message == index)
            {
                return self.state.selected_chat_message_text();
            }
            return None;
        }
        if focus.is_focused(ids::CHAT_INPUT) {
            let (start, end) = self.state.chat_selection_range()?;
            let end = end.min(self.state.chat_input.text.len());
            let start = start.min(end);
            Some(self.state.chat_input.text[start..end].to_owned())
        } else if focus.is_focused(ids::EDITOR) || focus.is_focused(ids::WYSIWYG_PANE) {
            let (start, end) = self.state.selection_range()?;
            let source = self.state.source_text();
            let end = end.min(source.len());
            let start = start.min(end);
            Some(source[start..end].to_owned())
        } else if let Some(input) = focus.focused().and_then(|id| self.state.input(id)) {
            let (start, end) = input.selection_range()?;
            let end = end.min(input.text.len());
            let start = start.min(end);
            Some(input.text[start..end].to_owned())
        } else {
            None
        }
    }

    /// Copy the current selection; leave the clipboard unchanged when there is no selection.
    fn copy_selection(&self, focus: &FocusState) -> bool {
        match self.selected_text(focus) {
            Some(text) if !text.is_empty() => pl_clipboard::write_text(&text),
            _ => false,
        }
    }

    /// Delete the current selection, used for Ctrl+X.
    fn cut_selection(&mut self, focus: &FocusState) {
        if focus.focused().and_then(ids::chat_message_index).is_some() {
            // Reply bodies are read-only; cutting only copies and does not modify the message.
            return;
        } else if focus.is_focused(ids::CHAT_INPUT) {
            if self.state.chat_selection_range().is_some() {
                self.state.chat_backspace();
            }
        } else if focus.is_focused(ids::EDITOR) || focus.is_focused(ids::WYSIWYG_PANE) {
            if self.state.selection_range().is_some() {
                self.state.backspace();
            }
        } else if let Some(input) = focus.focused().and_then(|id| self.state.input_mut(id)) {
            if input.selection_range().is_some() {
                input.backspace();
            }
        }
    }

    /// Insert an image or plain text from the system clipboard into the current input box; images take priority over text.
    fn paste_text(&mut self, focus: &FocusState) {
        if self.paste_image(focus) {
            return;
        }
        let Some(text) = pl_clipboard::read_text() else {
            return;
        };
        if text.is_empty() {
            return;
        }
        if focus.is_focused(ids::CHAT_INPUT) {
            self.state.chat_insert_text(&text);
        } else if focus.is_focused(ids::EDITOR) {
            self.state.insert_text(&text);
        } else if focus.is_focused(ids::WYSIWYG_PANE) {
            pl_edit::insert_at_cursor(self.state.editor_mut(), &text);
        } else if focus.is_focused(ids::JOURNALS_PANE) {
            if let Some(journals) = self.state.journals_mut() {
                journals.insert_text(&text);
            }
        } else if let Some(input) = focus.focused().and_then(|id| self.state.input_mut(id)) {
            input.insert_text(&text);
        }
    }

    /// Save a clipboard image as a PNG under `Assets/YYYY-MM-DD/` and insert Markdown image syntax.
    fn paste_image(&mut self, focus: &FocusState) -> bool {
        let Some(image) = pl_clipboard::read_image() else {
            return false;
        };
        let Some(relative) = pl_view::save_pasted_image(image.width, image.height, &image.bytes)
        else {
            return false;
        };
        let markdown = format!("![clipboard]({relative})");
        if focus.is_focused(ids::CHAT_INPUT) {
            self.state.chat_insert_text(&markdown);
        } else if focus.is_focused(ids::EDITOR) {
            self.state.insert_text(&markdown);
        } else if focus.is_focused(ids::WYSIWYG_PANE) {
            pl_edit::insert_at_cursor(self.state.editor_mut(), &markdown);
        } else if focus.is_focused(ids::JOURNALS_PANE) {
            if let Some(journals) = self.state.journals_mut() {
                journals.insert_text(&markdown);
            } else {
                return false;
            }
        } else {
            return false;
        }
        true
    }

    /// Wrap the selection with Markdown markers; pressing again removes them.
    ///
    /// A selection spanning multiple lines is formatted per line because CommonMark
    /// emphasis cannot cross block boundaries (paragraphs, lists, headings, quotes).
    fn toggle_markdown(
        &mut self,
        prefix: &str,
        suffix: &str,
        placeholder: &str,
        focus: &FocusState,
    ) {
        if !focus.is_focused(ids::EDITOR) && !focus.is_focused(ids::WYSIWYG_PANE) {
            return;
        }
        let source = self.state.source_text();
        let (start, end) = self.state.selection_range().unwrap_or((
            self.state.active_editor.wysiwyg_cursor,
            self.state.active_editor.wysiwyg_cursor,
        ));
        let end = end.min(source.len());
        let start = start.min(end);
        let selected = &source[start..end];

        if selected.contains('\n') {
            let edits = multiline_markdown_edits(&source, start, end, prefix, suffix);
            if edits.is_empty() {
                return;
            }
            let from = start.min(edits.iter().map(|edit| edit.0).min().unwrap_or(start));
            let to = end.max(edits.iter().map(|edit| edit.1).max().unwrap_or(end));
            let mut replacement = String::with_capacity(to - from);
            let mut pos = from;
            for (edit_from, edit_to, text) in edits {
                replacement.push_str(&source[pos..edit_from]);
                replacement.push_str(&text);
                pos = edit_to;
            }
            replacement.push_str(&source[pos..to]);
            self.state.replace_document_bytes(from, to, &replacement);
            self.state
                .select_document_range(from, from + replacement.len());
            return;
        }

        if selected.len() >= prefix.len() + suffix.len()
            && selected.starts_with(prefix)
            && selected.ends_with(suffix)
        {
            let inner = &selected[prefix.len()..selected.len() - suffix.len()];
            self.state.insert_text_at_byte(start, inner);
            self.state.select_document_range(start, start + inner.len());
            return;
        }
        let before = start
            .checked_sub(prefix.len())
            .and_then(|from| source.get(from..start));
        let after = end
            .checked_add(suffix.len())
            .and_then(|to| source.get(end..to));
        if before == Some(prefix) && after == Some(suffix) {
            let from = start - prefix.len();
            let to = end + suffix.len();
            self.state.replace_document_bytes(from, to, selected);
            self.state
                .select_document_range(from, from + selected.len());
            return;
        }

        let inner = if selected.is_empty() {
            placeholder
        } else {
            selected
        };
        let wrapped = format!("{prefix}{inner}{suffix}");
        self.state.insert_text_at_byte(start, &wrapped);
        self.state
            .select_document_range(start + prefix.len(), start + prefix.len() + inner.len());
    }

    /// Turn the lines covered by the selection into a list; remove the marker when they are already the same kind of list.
    fn toggle_list(&mut self, kind: ListKind, focus: &FocusState) {
        if !focus.is_focused(ids::EDITOR) && !focus.is_focused(ids::WYSIWYG_PANE) {
            return;
        }
        let source = self.state.source_text();
        let (start, end) = self.state.selection_range().unwrap_or((
            self.state.active_editor.wysiwyg_cursor,
            self.state.active_editor.wysiwyg_cursor,
        ));
        let start = start.min(source.len());
        let end = end.min(source.len()).max(start);
        let last = if end > start { end - 1 } else { start };
        let line_start = source[..start].rfind('\n').map_or(0, |index| index + 1);
        let line_end = source[last..]
            .find('\n')
            .map_or(source.len(), |index| last + index);
        let block = &source[line_start..line_end];
        let lines: Vec<&str> = block.split('\n').collect();
        let mut has_content = false;
        let mut all_marked = true;
        for line in lines.iter().filter(|line| !line.trim().is_empty()) {
            has_content = true;
            if list_marker_len(line.trim_start(), kind).is_none() {
                all_marked = false;
            }
        }
        all_marked &= has_content;
        let mut converted = String::with_capacity(block.len() + lines.len() * 6);
        let mut number = 1usize;
        for (index, line) in lines.iter().enumerate() {
            if index > 0 {
                converted.push('\n');
            }
            let trimmed = line.trim_start();
            let indent = &line[..line.len() - trimmed.len()];
            if trimmed.is_empty() {
                converted.push_str(line);
                continue;
            }
            if all_marked {
                if let Some(marker_len) = list_marker_len(trimmed, kind) {
                    converted.push_str(indent);
                    converted.push_str(&trimmed[marker_len..]);
                } else {
                    converted.push_str(line);
                }
            } else {
                let content = any_list_marker_len(trimmed).map_or(trimmed, |len| &trimmed[len..]);
                converted.push_str(indent);
                converted.push_str(&list_prefix(kind, number));
                converted.push_str(content);
                number += 1;
            }
        }
        if converted == block {
            return;
        }
        self.state
            .replace_document_bytes(line_start, line_end, &converted);
        if end > start {
            self.state
                .select_document_range(line_start, line_start + converted.len());
        } else {
            self.state
                .set_document_cursor(line_start + converted.len(), false);
        }
    }

    /// Indices of the first and last lines covered by a block's source range (including the last).
    fn block_line_range(&self, start: usize, end: usize) -> Option<(usize, usize)> {
        let source = self.state.source_text();
        if start > end || end > source.len() || !source.is_char_boundary(start) {
            return None;
        }
        // A block's end offset may fall inside a newline or a multi-byte character; back off to the nearest boundary before taking the line number.
        let mut last_byte = end.saturating_sub(1).max(start);
        while last_byte > start && !source.is_char_boundary(last_byte) {
            last_byte -= 1;
        }
        let (first, _) = self.state.line_col_from_byte(start);
        let (last, _) = self.state.line_col_from_byte(last_byte);
        Some((first.min(last), last))
    }

    /// Replace whole source lines and place the caret at the given line and column; keep the undo record.
    fn replace_lines(
        &mut self,
        lines: impl Into<Vec<String>>,
        cursor_line: usize,
        cursor_col: usize,
    ) {
        let lines = lines.into();
        let source = lines.join("\n");
        let old_len = self.state.source_text().len();
        self.state.replace_document_bytes(0, old_len, &source);
        let offset = self.state.byte_from_line_col(cursor_line, cursor_col);
        self.state.set_document_cursor(offset, false);
    }

    /// Delete all source lines covered by a block.
    fn delete_block(&mut self, start: usize, end: usize) {
        let Some((first, last)) = self.block_line_range(start, end) else {
            return;
        };
        let mut lines = self.state.active_editor.lines.clone();
        if first >= lines.len() {
            return;
        }
        let last = last.min(lines.len() - 1);
        lines.drain(first..=last);
        if lines.is_empty() {
            lines.push(String::new());
        }
        let cursor_line = first.min(lines.len() - 1);
        self.replace_lines(lines, cursor_line, 0);
    }

    /// Insert a copy of the same content below the block.
    fn duplicate_block(&mut self, start: usize, end: usize) {
        let Some((first, last)) = self.block_line_range(start, end) else {
            return;
        };
        let mut lines = self.state.active_editor.lines.clone();
        if first >= lines.len() {
            return;
        }
        let last = last.min(lines.len() - 1);
        let block: Vec<String> = lines[first..=last].to_vec();
        let at = (last + 1).min(lines.len());
        lines.splice(at..at, block);
        self.replace_lines(lines, at, 0);
    }

    /// Insert an empty paragraph below the block and place the caret in the new paragraph.
    fn add_block_below(&mut self, start: usize, end: usize, focus: &mut FocusState) {
        let Some((_, last)) = self.block_line_range(start, end) else {
            return;
        };
        let mut lines = self.state.active_editor.lines.clone();
        let at = (last.saturating_add(1)).min(lines.len());
        lines.insert(at, String::new());
        self.replace_lines(lines, at, 0);
        focus.focus(ids::WYSIWYG_PANE);
    }

    /// Move the block to the line of the drag-drop position, given as an original source line number.
    fn move_block(&mut self, start: usize, end: usize, target_line: usize, focus: &mut FocusState) {
        let Some((first, last)) = self.block_line_range(start, end) else {
            return;
        };
        let mut lines = self.state.active_editor.lines.clone();
        if first >= lines.len() {
            return;
        }
        let last = last.min(lines.len() - 1);
        let block: Vec<String> = lines.drain(first..=last).collect();
        let at = if target_line > last {
            target_line.saturating_sub(last - first + 1)
        } else {
            target_line
        }
        .min(lines.len());
        lines.splice(at..at, block);
        self.replace_lines(lines, at, 0);
        focus.focus(ids::WYSIWYG_PANE);
    }

    /// Replace a fenced code block's info string with the selected language.
    fn set_code_language(&mut self, start: usize, language: &str) {
        let source = self.state.source_text();
        let Some(range) = pl_view::wysiwyg::code_block_language_range(&source, start) else {
            self.state.close_code_language_menu();
            return;
        };
        self.state
            .replace_document_bytes(range.start, range.end, language);
        self.state.close_code_language_menu();
    }

    /// Copy the plain text of a fenced code block, excluding its fence and info line.
    fn copy_code_block(&mut self, start: usize) {
        let source = self.state.source_text();
        if let Some(text) = pl_view::wysiwyg::code_block_text(&source, start) {
            pl_clipboard::write_text(&text);
        }
    }

    fn default_canvas_json_path(&self) -> PathBuf {
        if self.state.vault_root.as_os_str().is_empty() {
            PathBuf::from("canvas.json")
        } else {
            self.state.vault_root.join("canvas.json")
        }
    }

    fn save_canvas_json(&mut self) {
        let mut path = pick_canvas_json(true).unwrap_or_else(|| {
            self.state
                .canvas
                .json_path
                .clone()
                .unwrap_or_else(|| self.default_canvas_json_path())
        });
        if path.extension().is_none() {
            path.set_extension("json");
        }
        if std::fs::write(&path, self.state.canvas.to_json()).is_ok() {
            self.state.canvas.json_path = Some(path);
        }
    }

    fn load_canvas_json(&mut self) {
        let path = pick_canvas_json(false).unwrap_or_else(|| {
            self.state
                .canvas
                .json_path
                .clone()
                .unwrap_or_else(|| self.default_canvas_json_path())
        });
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        if self.state.canvas.load_json(&text).is_ok() {
            self.state.canvas.json_path = Some(path);
            let viewport = pl_view::canvas::canvas_viewport(&self.state);
            self.state.canvas.fit_to_content(viewport);
        }
    }

    /// Insert the current canvas scene as a fenced `canvas` code block in the active Markdown document.
    fn embed_canvas_in_markdown(&mut self) {
        let block = self.state.canvas.to_fenced_block();
        let source = self.state.source_text();
        let cursor = self.state.active_editor.wysiwyg_cursor.min(source.len());
        let prefix = if cursor == 0 || source[..cursor].ends_with('\n') {
            String::new()
        } else {
            "\n\n".to_owned()
        };
        let insertion = format!("{prefix}{block}\n\n");
        self.state
            .replace_document_bytes(cursor, cursor, &insertion);
        self.state.save_current_doc();
        self.state.set_mode(ViewMode::Wysiwyg);
    }

    /// Load the `slot`-th embedded `canvas` code block from the current document into the canvas.
    fn open_embedded_canvas(&mut self, slot: usize) {
        let source = self.state.source_text();
        let doc = pl_markdown::parse(&source);
        let lines = doc
            .blocks
            .iter()
            .filter_map(|block| match &block.content {
                BlockContent::Code { lang, lines }
                    if lang.eq_ignore_ascii_case(pl_canvas::FENCE_LANG) =>
                {
                    Some(lines)
                }
                _ => None,
            })
            .nth(slot);
        let Some(lines) = lines else { return };
        if self.state.canvas.load_json(&lines.join("\n")).is_ok() {
            let viewport = pl_view::canvas::canvas_viewport(&self.state);
            self.state.canvas.fit_to_content(viewport);
            self.state.set_mode(ViewMode::Canvas);
        }
    }

    /// Dispatch a click on the self-drawn canvas toolbar; return true when the Id belongs to it.
    fn handle_canvas_toolbar_click(&mut self, id: WidgetId, focus: &mut FocusState) -> bool {
        let viewport = pl_view::canvas::canvas_viewport(&self.state);
        if let Some(index) = ids::canvas_tool_index(id) {
            if let Some(tool) = CanvasTool::ALL.get(index).copied() {
                self.state.canvas.set_tool(tool);
            }
            focus.focus(ids::CANVAS_PANE);
            return true;
        }
        if let Some(index) = ids::canvas_stroke_index(id) {
            self.state.canvas.set_stroke_index(index);
            return true;
        }
        if let Some(index) = ids::canvas_fill_index(id) {
            self.state.canvas.set_fill_index(index);
            return true;
        }
        if let Some(index) = ids::canvas_width_index(id) {
            self.state.canvas.set_width_index(index);
            return true;
        }
        match id {
            ids::CANVAS_UNDO => {
                self.state.canvas.undo();
            }
            ids::CANVAS_REDO => {
                self.state.canvas.redo();
            }
            ids::CANVAS_DELETE => {
                self.state.canvas.delete_selection();
            }
            ids::CANVAS_DUPLICATE => {
                self.state.canvas.duplicate_selection();
            }
            ids::CANVAS_ZOOM_OUT => self.state.canvas.zoom_by(viewport, 1.0 / 1.2),
            ids::CANVAS_ZOOM_IN => self.state.canvas.zoom_by(viewport, 1.2),
            ids::CANVAS_FIT => self.state.canvas.fit_to_content(viewport),
            ids::CANVAS_GRID => self.state.canvas.show_grid = !self.state.canvas.show_grid,
            ids::CANVAS_SAVE_JSON => self.save_canvas_json(),
            ids::CANVAS_LOAD_JSON => self.load_canvas_json(),
            ids::CANVAS_EMBED => self.embed_canvas_in_markdown(),
            _ => return false,
        }
        true
    }

    /// Execute a canvas blank-area context-menu item.
    fn handle_canvas_menu_action(&mut self, index: usize, focus: &mut FocusState) {
        let Some(menu) = self.state.canvas_context_menu() else {
            return;
        };
        let enabled = pl_ui::canvas_context_menu::is_enabled(&self.state, index);
        self.state.close_canvas_context_menu();
        if !enabled {
            return;
        }
        match index {
            0 => {
                if let Some(text) = pl_clipboard::read_text() {
                    self.state
                        .canvas
                        .paste_text(&text, [menu.anchor.0 as f64, menu.anchor.1 as f64]);
                }
            }
            1 => {
                self.copy_canvas_as_png();
            }
            2 => {
                self.copy_canvas_as_svg();
            }
            3 => {
                self.state.canvas.select_all();
            }
            4 => {
                self.state.canvas.toggle_grid();
            }
            5 => {
                self.state.canvas.toggle_snap();
            }
            _ => {}
        }
        focus.focus(ids::CANVAS_PANE);
    }

    /// Render the exported scene to PNG pixels and place the bitmap on the system clipboard.
    fn copy_canvas_as_png(&self) -> bool {
        let scene = self.state.canvas.export_scene();
        let dark = pl_theme::current_theme() == pl_theme::Theme::Dark;
        let svg = pl_canvas::to_svg(&scene, dark);
        if svg.is_empty() {
            return false;
        }
        let Ok(image) = pl_ui::icons::decode_svg_with_fonts(svg.as_bytes()) else {
            return false;
        };
        pl_clipboard::write_image(image.width, image.height, &image.to_rgba())
    }

    /// Copy the exported scene as standalone SVG markup text.
    fn copy_canvas_as_svg(&self) -> bool {
        let scene = self.state.canvas.export_scene();
        let dark = pl_theme::current_theme() == pl_theme::Theme::Dark;
        let svg = pl_canvas::to_svg(&scene, dark);
        !svg.is_empty() && pl_clipboard::write_text(&svg)
    }

    /// Map a pointer x coordinate inside the Related properties card to an opacity percentage.
    fn update_canvas_opacity(&mut self, x: i32) {
        let list = pl_ui::chat::chat_list_rect(
            pl_ui::chat_panel_rect(&self.state),
            self.state.chat_input_height,
        );
        let track =
            pl_ui::canvas_properties::opacity_slider_rect(list, self.state.related_scroll_y);
        let ratio = ((x - track.x) as f32 / track.width.max(1) as f32).clamp(0.0, 1.0);
        self.state.canvas.set_opacity((ratio * 100.0).round() as u8);
    }

    /// Dispatch a click on the Excalidraw-style properties card in the Related panel.
    fn handle_canvas_property_click(&mut self, id: WidgetId, focus: &mut FocusState) -> bool {
        if self.state.mode == ViewMode::Canvas && self.state.canvas.link_editor().is_some() {
            self.state.canvas.finish_link_edit(true);
        }
        if let Some(index) = ids::canvas_prop_stroke_index(id) {
            self.state.canvas.set_stroke_index(index);
        } else if let Some(index) = ids::canvas_prop_fill_index(id) {
            self.state.canvas.set_fill_index(index);
        } else if let Some(index) = ids::canvas_prop_fill_style_index(id) {
            if let Some(fill_style) = pl_canvas::FillStyle::ALL.get(index).copied() {
                self.state.canvas.set_fill_style(fill_style);
            }
        } else if let Some(index) = ids::canvas_prop_width_index(id) {
            self.state.canvas.set_width_index(index);
        } else if let Some(index) = ids::canvas_prop_dash_index(id) {
            if let Some(style) = pl_canvas::StrokeStyle::ALL.get(index).copied() {
                self.state.canvas.set_stroke_style(style);
            }
        } else if let Some(index) = ids::canvas_prop_corner_index(id) {
            self.state.canvas.set_roundness(index == 1);
        } else {
            match id {
                ids::CANVAS_PROP_OPACITY => self.update_canvas_opacity(self.state.pointer.0),
                ids::CANVAS_PROP_BACK => {
                    self.state.canvas.send_to_back();
                }
                ids::CANVAS_PROP_BACKWARD => {
                    self.state.canvas.send_backward();
                }
                ids::CANVAS_PROP_FORWARD => {
                    self.state.canvas.bring_forward();
                }
                ids::CANVAS_PROP_FRONT => {
                    self.state.canvas.bring_to_front();
                }
                ids::CANVAS_PROP_ACTION_DUPLICATE => {
                    self.state.canvas.duplicate_selection();
                }
                ids::CANVAS_PROP_ACTION_DELETE => {
                    self.state.canvas.delete_selection();
                }
                ids::CANVAS_PROP_ACTION_LINK => {
                    if self.state.canvas.begin_link_edit() {
                        focus.focus(ids::CANVAS_PANE);
                    }
                }
                _ => return false,
            }
        }
        true
    }

    /// Execute a block-menu item; "Convert to" only expands the submenu, while other actions take effect immediately.
    fn handle_block_menu_action(&mut self, index: usize, focus: &mut FocusState) {
        let Some(menu) = self.state.block_menu() else {
            return;
        };
        let (start, end) = (menu.block_start, menu.block_end);
        match index {
            0 => self.state.set_block_convert_open(!menu.convert_open),
            1 => {
                self.state.close_block_menu();
                self.delete_block(start, end);
            }
            2 => {
                self.state.close_block_menu();
                self.duplicate_block(start, end);
            }
            3 => {
                self.state.close_block_menu();
                self.add_block_below(start, end, focus);
            }
            _ => self.state.close_block_menu(),
        }
    }

    /// Execute the "Convert to" submenu: rewrite each line's marker in the block to the target type.
    fn handle_block_convert_action(&mut self, index: usize, focus: &mut FocusState) {
        let Some(kind) = block_convert_kind(index) else {
            return;
        };
        let Some(menu) = self.state.block_menu() else {
            return;
        };
        self.state.close_block_menu();
        let Some((first, last)) = self.block_line_range(menu.block_start, menu.block_end) else {
            return;
        };
        let mut lines = self.state.active_editor.lines.clone();
        if first >= lines.len() {
            return;
        }
        let last = last.min(lines.len() - 1);
        convert_block_lines(&mut lines, first, last, kind);
        self.replace_lines(lines, first, 0);
        focus.focus(ids::WYSIWYG_PANE);
    }

    /// Open the search dialog; works from any focus, including in-tree rename.
    fn open_search(&mut self, focus: &mut FocusState) {
        self.state.close_tree_edit();
        self.state.close_selection_toolbar();
        self.state.close_slash_menu();
        self.state.open_search();
        focus.focus(ids::SEARCH_INPUT);
        if !self.state.search.query().is_empty() {
            self.schedule_search();
        }
    }

    /// Schedule a debounced background search pass when the query or case option changes.
    fn schedule_search(&mut self) {
        self.search_generation += 1;
        self.search_cancel.set(self.search_generation);
        self.search_deadline = Some(Instant::now() + SEARCH_DEBOUNCE_DELAY);
    }

    /// Collect a lightweight snapshot for the worker: paths plus live text of the active document only.
    fn build_search_request(&self, generation: u64) -> pl_search::SearchRequest {
        let mut files = Vec::new();
        if !self.state.vault_root.as_os_str().is_empty() {
            pl_vault::collect_file_paths(&self.state.file_tree, &mut files);
        }
        let source = self.state.source_text();
        let active_doc = match self.state.searchable_active_doc() {
            Some(doc_id) => match self.state.active_doc_path() {
                Some(absolute) => match absolute.strip_prefix(&self.state.vault_root) {
                    Ok(relative) => pl_search::ActiveSearchDoc::Disk {
                        relative: relative.to_path_buf(),
                        doc_id: Some(doc_id),
                        content: source,
                    },
                    Err(_) => pl_search::ActiveSearchDoc::Memory {
                        doc_id,
                        content: source,
                    },
                },
                None => pl_search::ActiveSearchDoc::Memory {
                    doc_id,
                    content: source,
                },
            },
            None => pl_search::ActiveSearchDoc::None,
        };
        let in_memory_docs = self
            .state
            .docs
            .iter()
            .filter(|doc| doc.path.is_none())
            .map(|doc| pl_search::InMemoryDoc {
                doc_id: doc.id,
                title: doc.title.clone(),
                content: doc.content.clone(),
            })
            .collect();
        pl_search::SearchRequest {
            generation,
            query: self.state.search.query().to_owned(),
            case_sensitive: self.state.search.case_sensitive,
            limit: SEARCH_RESULT_LIMIT,
            vault_root: self.state.vault_root.clone(),
            files,
            active_doc,
            in_memory_docs,
        }
    }

    /// Clear previously displayed results before starting a new search generation.
    fn begin_search_results(&mut self, generation: u64) {
        self.state.search.hits.clear();
        self.state.search.selected = 0;
        self.state.search.scroll_y = 0;
        self.state.search.searching = true;
        self.state.search.truncated = false;
        self.search_result_generation = generation;
    }

    /// Launch the worker for a dispatchable request.
    fn launch_search_worker(&mut self, request: pl_search::SearchRequest) {
        self.search_worker_running = true;
        spawn_search_worker(request, self.search_cancel.handle(), self.search_tx.clone());
    }

    /// Dispatch the due debounced search; keep at most one worker alive, replacing its pending request.
    fn dispatch_search(&mut self) {
        self.search_deadline = None;
        let request = self.build_search_request(self.search_generation);
        self.begin_search_results(self.search_generation);
        if self.search_worker_running {
            self.search_pending = Some(request);
            return;
        }
        self.launch_search_worker(request);
    }

    /// Collect streamed result chunks and apply only the newest generation as they arrive.
    fn drain_search_results(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.search_rx.try_recv() {
                Ok(outcome) => {
                    if outcome.generation == self.search_generation {
                        if self.search_result_generation != outcome.generation {
                            self.begin_search_results(outcome.generation);
                        }
                        if !outcome.results.is_empty() {
                            self.state.search.hits.extend(outcome.results);
                            changed = true;
                        }
                        if let Some(tree) = outcome.file_tree {
                            self.state.refresh_file_tree(tree);
                            changed = true;
                        }
                        if outcome.done {
                            self.state.search.searching = false;
                            self.state.search.truncated =
                                self.state.search.hits.len() >= SEARCH_RESULT_LIMIT;
                            changed = true;
                        }
                    }
                    if outcome.done {
                        self.search_worker_running = false;
                    }
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
        if !self.search_worker_running {
            if let Some(pending) = self.search_pending.take() {
                if pending.generation == self.search_generation {
                    self.begin_search_results(pending.generation);
                    self.launch_search_worker(pending);
                    changed = true;
                }
            }
        }
        changed
    }

    /// Recompute results when the query or case option changes; `pl-core` cannot depend on `pl-search`, so this is driven here.
    fn refresh_search(&mut self) {
        self.schedule_search();
    }

    /// Jump to the given hit: open the document, select the hit range, scroll to its line, and return focus to the editor.
    fn jump_to_search_hit(&mut self, index: usize, focus: &mut FocusState) {
        let Some(result) = self.state.search.hits.get(index).cloned() else {
            return;
        };
        let hit = result.hit;
        if !result.path.as_os_str().is_empty() {
            // Preserve unsaved edits when the hit is in the active document; otherwise re-read from disk.
            let active_is_same = self.state.active_doc_path().is_some_and(|path| {
                path.strip_prefix(&self.state.vault_root).ok() == Some(result.path.as_path())
            });
            if !active_is_same {
                self.state.open_path(&result.path);
            }
        } else {
            if let Some(doc_id) = hit.doc_id {
                self.state.open_doc(doc_id);
            }
        }
        if hit.kind == pl_core::SearchHitKind::Filename {
            self.state.search.selected = index;
            self.state.close_search();
            focus.focus(pane_id(self.state.active_editor.active_pane));
            return;
        }
        self.state
            .select_document_range(hit.byte_start, hit.byte_end);
        let (target, line_height) = match self.state.active_editor.active_pane {
            EditorPane::Source => (ScrollTarget::Doc, pl_theme::SOURCE_LINE_HEIGHT),
            EditorPane::Wysiwyg => (ScrollTarget::Wysiwyg, pl_theme::WYSIWYG_LINE_HEIGHT),
        };
        self.state.scroll_line_into_view(
            target,
            hit.line,
            line_height,
            self.state.viewport_height as i32 / 2,
        );
        self.state.search.selected = index;
        self.state.close_search();
        focus.focus(pane_id(self.state.active_editor.active_pane));
    }

    /// Open a recent-file row from the search dialog and close the overlay.
    fn open_search_recent(&mut self, index: usize, focus: &mut FocusState) {
        self.state.open_recent_file(index);
        self.state.close_search();
        focus.focus(pane_id(self.state.active_editor.active_pane));
    }

    /// Jump between a footnote reference and its definition (or back to the first reference).
    fn jump_to_footnote(
        &mut self,
        target: usize,
        focus: &mut FocusState,
        measurer: &mut dyn TextMeasurer,
    ) {
        self.state.set_active_pane(EditorPane::Wysiwyg);
        self.state.set_document_cursor(target, false);
        pl_view::scroll_wysiwyg_to_offset(
            &mut self.state,
            &self.cache,
            &self.layout_cache,
            measurer,
            target,
        );
        self.sync_split_scroll(ScrollTarget::Wysiwyg, measurer);
        focus.focus(pane_id(self.state.active_editor.active_pane));
    }

    /// Click an OUTLINE/TASKS entry: jump to the source line in ordinary notes, or to the corresponding date segment for a Journals task.
    fn jump_to_related_detail(
        &mut self,
        index: usize,
        focus: &mut FocusState,
        measurer: &mut dyn TextMeasurer,
    ) {
        let Some((date, offset)) = self.state.related_detail_jump(index) else {
            return;
        };
        if let Some(date) = date {
            self.jump_to_journal_date(date, offset, focus, measurer);
            return;
        }
        self.state.set_document_cursor(offset, false);
        let line = self.state.line_col_from_byte(offset).0;
        let (target, line_height) = match self.state.active_editor.active_pane {
            EditorPane::Source => (ScrollTarget::Doc, pl_theme::SOURCE_LINE_HEIGHT),
            EditorPane::Wysiwyg => (ScrollTarget::Wysiwyg, pl_theme::WYSIWYG_LINE_HEIGHT),
        };
        self.state.scroll_line_into_view(
            target,
            line,
            line_height,
            self.state.viewport_height as i32 / 2,
        );
        self.sync_split_scroll(target, measurer);
        focus.focus(pane_id(self.state.active_editor.active_pane));
    }

    /// Switch to the corresponding date in Journals, scroll that date segment into view, and place the caret on the task line.
    fn jump_to_journal_date(
        &mut self,
        date: JournalDate,
        offset: usize,
        focus: &mut FocusState,
        measurer: &mut dyn TextMeasurer,
    ) {
        if !self.state.is_journals_active() {
            let created = self.state.open_journals();
            if created {
                let root = self.state.vault_root.clone();
                self.state.refresh_file_tree(pl_vault::scan_tree(&root));
            }
        }
        self.sync_journal_day();
        let Some(day_index) = self.state.load_journal_date(date) else {
            return;
        };
        // The new date may be inserted before the active day; correct the stale index cached during sync.
        self.journal_day = self.state.journals().map(|journals| journals.active);
        if self
            .state
            .journals()
            .is_some_and(|journals| journals.active != day_index)
        {
            if let Some(journals) = self.state.journals_mut() {
                journals.set_active(day_index);
            }
        }
        self.project_journal_day();
        let offset = offset.min(self.state.source_text().len());
        self.state.set_active_pane(EditorPane::Wysiwyg);
        self.state.set_wysiwyg_cursor(offset);

        let rect = pl_view::content_rect(&self.state);
        let layout =
            pl_view::journals::layout(&self.state, rect, &self.cache, &self.layout_cache, measurer);
        if let Some(section) = layout
            .sections
            .iter()
            .find(|section| section.day_index == day_index)
        {
            let scroll_y = section.top - rect.y - 8;
            let max = pl_view::journals::max_scroll(&layout, rect);
            self.state.scroll_to(ScrollTarget::Journals, scroll_y, max);
        }
        focus.focus(ids::WYSIWYG_PANE);
    }

    /// Key handling while the search dialog is open: all keys are consumed here and not passed to the document or chat box.
    fn handle_search_key(&mut self, key: &str, text: Option<&str>, focus: &mut FocusState) {
        if (self.state.modifiers.control || self.state.modifiers.meta)
            && key.eq_ignore_ascii_case("p")
        {
            self.open_search(focus);
            return;
        }
        match key {
            "Escape" => {
                self.state.close_search();
                focus.clear();
                return;
            }
            "ArrowDown" | "ArrowUp" => {
                let delta = if key == "ArrowDown" { 1 } else { -1 };
                if self.state.search.showing_recent() {
                    let count = self.state.recent_rows().len();
                    if count > 0 {
                        let next = (self.state.search.selected as isize + delta)
                            .clamp(0, count as isize - 1)
                            as usize;
                        self.state.search.select_recent(next, count);
                        pl_ui::reveal_search_hit(&mut self.state, next);
                    }
                } else {
                    let count = self.state.search.hits.len();
                    if count > 0 {
                        let next = (self.state.search.selected as isize + delta)
                            .clamp(0, count as isize - 1)
                            as usize;
                        self.state.search.select_hit(next);
                        pl_ui::reveal_search_hit(&mut self.state, next);
                    }
                }
                return;
            }
            "Enter" | "NumpadEnter" => {
                if self.state.search.showing_recent() {
                    if !self.state.recent_rows().is_empty() {
                        let index = self.state.search.selected;
                        self.open_search_recent(index, focus);
                    }
                } else if !self.state.search.hits.is_empty() {
                    let index = self.state.search.selected;
                    self.jump_to_search_hit(index, focus);
                }
                return;
            }
            "Tab" => return,
            _ => {}
        }
        let before_query = self.state.search.query().to_owned();
        let before_case_sensitive = self.state.search.case_sensitive;
        self.handle_shared_input_key(ids::SEARCH_INPUT, key, text);
        if self.state.search.query() != before_query
            || self.state.search.case_sensitive != before_case_sensitive
        {
            self.refresh_search();
        }
    }

    fn handle_key(&mut self, key: &str, text: Option<&str>, focus: &mut FocusState) {
        let command = self.state.modifiers.control || self.state.modifiers.meta;
        if command && self.state.modifiers.shift && key.eq_ignore_ascii_case("e") {
            self.open_emoji_picker(focus);
            return;
        }
        if command && (key == "," || key == "Comma" || key == "<") {
            self.open_settings(focus);
            return;
        }
        if command && key.eq_ignore_ascii_case("s") {
            self.save_document_now();
            return;
        }
        if self.state.emoji_picker.open {
            self.handle_emoji_key(key, text, focus);
            return;
        }
        if self.state.settings.open {
            self.handle_settings_key(key, text, focus);
            return;
        }
        if self.state.chat_history.open {
            match key {
                "Escape" => {
                    self.state.close_chat_history();
                    focus.clear();
                    return;
                }
                "Enter" | "NumpadEnter" => {
                    let Some(index) = self.state.chat_history.visible_indices().first().copied()
                    else {
                        return;
                    };
                    if self.state.switch_chat_history(index) {
                        self.persist_chat_history();
                        focus.clear();
                    }
                    return;
                }
                "Tab" => return,
                _ => {}
            }
            self.handle_shared_input_key(ids::CHAT_HISTORY_SEARCH_INPUT, key, text);
            return;
        }
        if self.state.link_edit().is_some() {
            self.handle_link_dialog_key(key, text, focus);
            return;
        }
        if command && key.eq_ignore_ascii_case("p") {
            self.open_search(focus);
            return;
        }
        if self.state.search.open {
            self.handle_search_key(key, text, focus);
            return;
        }
        if self.state.tree_edit.is_some() {
            match key {
                "Escape" => self.state.close_tree_edit(),
                "Enter" | "NumpadEnter" => self.commit_tree_edit(),
                _ => {
                    self.handle_shared_input_key(ids::TREE_EDIT, key, text);
                }
            }
            return;
        }
        if self.state.is_journals_active() && focus.is_focused(ids::JOURNALS_PANE) {
            self.handle_journals_key(key, text, focus);
            return;
        }
        if self.state.is_calendar_active() && focus.is_focused(ids::CALENDAR_PANE) {
            self.handle_calendar_key(key, focus);
            return;
        }
        if key == "Escape" {
            if self.state.slash_menu().is_some() {
                self.state.close_slash_menu();
                return;
            }
            if let Some(menu) = self.state.block_menu() {
                if menu.convert_open {
                    self.state.set_block_convert_open(false);
                } else {
                    self.state.close_block_menu();
                }
                return;
            }
            if self.state.context_menu().is_some() {
                self.state.close_context_menu();
                return;
            }
            if self.state.canvas_context_menu().is_some() {
                self.state.close_canvas_context_menu();
                return;
            }
            if self.state.code_language_menu().is_some() {
                self.state.close_code_language_menu();
                return;
            }
            if self.state.link_toolbar().is_some() {
                self.state.close_link_toolbar();
                return;
            }
            if self.state.tree_menu().is_some() {
                self.state.close_tree_menu();
                return;
            }
            if self.state.tab_menu().is_some() {
                self.state.close_tab_menu();
                return;
            }
            if self.state.chat_mode_menu().is_some() {
                self.state.close_chat_mode_menu();
                return;
            }
            if self.state.selection_toolbar().is_some() {
                self.state.close_selection_toolbar();
                return;
            }
        }
        let cmd = self.state.modifiers.control || self.state.modifiers.meta;
        let lower = key.to_ascii_lowercase();
        if cmd {
            match lower.as_str() {
                "a" => {
                    if let Some(index) = focus.focused().and_then(ids::chat_message_index) {
                        let len = self.state.chat_message_text_len(index);
                        self.state.select_chat_message_range(index, 0, len);
                    } else if focus.is_focused(ids::CHAT_INPUT) {
                        self.state.chat_select_all();
                    } else if focus.is_focused(ids::EDITOR) || focus.is_focused(ids::WYSIWYG_PANE) {
                        let len = self.state.source_text().len();
                        self.state.select_document_range(0, len);
                    }
                    return;
                }
                "c" => {
                    self.copy_selection(focus);
                    return;
                }
                "x" => {
                    if self.copy_selection(focus) {
                        self.cut_selection(focus);
                    }
                    return;
                }
                "v" => {
                    self.paste_text(focus);
                    return;
                }
                "z" => {
                    if self.state.modifiers.shift {
                        self.state.redo();
                    } else {
                        self.state.undo();
                    }
                    return;
                }
                "y" => {
                    self.state.redo();
                    return;
                }
                "b" => {
                    self.toggle_markdown("**", "**", "", focus);
                    return;
                }
                "i" => {
                    self.toggle_markdown("*", "*", "", focus);
                    return;
                }
                "k" => {
                    self.toggle_markdown("[", "](link url)", "link text", focus);
                    return;
                }
                _ => {}
            }
            match key {
                "Home" => {
                    if focus.is_focused(ids::CHAT_INPUT) {
                        self.state.chat_move_cursor_document(false);
                    } else {
                        self.state.move_cursor_document(false);
                    }
                    return;
                }
                "End" => {
                    if focus.is_focused(ids::CHAT_INPUT) {
                        self.state.chat_move_cursor_document(true);
                    } else {
                        self.state.move_cursor_document(true);
                    }
                    return;
                }
                "ArrowLeft" | "ArrowRight" => {
                    let delta = if key == "ArrowLeft" { -1 } else { 1 };
                    if focus.is_focused(ids::CHAT_INPUT) {
                        self.state.chat_move_cursor_word(delta);
                    } else {
                        self.state.move_cursor_word(delta);
                    }
                    return;
                }
                "Backspace" | "Delete" => {
                    let forward = key == "Delete";
                    if focus.is_focused(ids::CHAT_INPUT) {
                        self.state.chat_delete_word(forward);
                    } else {
                        self.state.delete_word(forward);
                    }
                    return;
                }
                _ => {}
            }
        }

        // Unhandled Ctrl/Meta character keys produce no text, avoiding accidental insertion of control characters.
        if cmd && lower.chars().count() == 1 {
            return;
        }

        if focus.is_focused(ids::EDITOR) {
            self.state.set_active_pane(EditorPane::Source);
            match key {
                "Backspace" => self.state.backspace(),
                "Delete" => self.state.delete_forward(),
                "Enter" | "NumpadEnter" => self.state.newline(),
                "ArrowLeft" => self.state.move_cursor_left(),
                "ArrowRight" => self.state.move_cursor_right(),
                "ArrowUp" => self.state.move_cursor_vertical(-1),
                "ArrowDown" => self.state.move_cursor_vertical(1),
                "Home" => self.state.move_cursor_home(),
                "End" => self.state.move_cursor_end(),
                "Escape" => {
                    self.state.active_editor.selection = None;
                    focus.clear();
                }
                _ => {
                    if let Some(text) = text {
                        self.state.insert_text(text);
                    }
                }
            }
        } else if focus.is_focused(ids::WYSIWYG_PANE) {
            self.handle_wysiwyg_key(key, text, focus);
        } else if focus.is_focused(ids::CHAT_INPUT) {
            match key {
                "Backspace" => self.state.chat_backspace(),
                "Delete" => self.state.chat_delete_forward(),
                "ArrowLeft" => self.state.chat_move_cursor(-1),
                "ArrowRight" => self.state.chat_move_cursor(1),
                "ArrowUp" => self.state.chat_move_cursor_vertical(-1),
                "ArrowDown" => self.state.chat_move_cursor_vertical(1),
                "Home" => self.state.chat_move_cursor_line_edge(false),
                "End" => self.state.chat_move_cursor_line_edge(true),
                "Enter" | "NumpadEnter" => {
                    self.submit_chat();
                }
                "Escape" => {
                    self.state.chat_input.clear_selection();
                    focus.clear();
                }
                _ => {
                    if let Some(text) = text {
                        self.state.chat_insert_text(text);
                    }
                }
            }
        }
    }

    /// Replace the `/query` range with the Markdown prefix of a slash-menu block.
    fn apply_slash_item(
        &mut self,
        kind: pl_core::SlashBlockKind,
        slash_offset: usize,
        focus: &mut FocusState,
    ) {
        let (prefix, caret_offset) = pl_core::slash_insert(kind);
        let source = self.state.source_text();
        let (line, _) = self.state.line_col_from_byte(slash_offset);
        let line_start = self.state.byte_from_line_col(line, 0);
        let line_end = self.state.byte_from_line_col(line, usize::MAX);
        let line_text = &source[line_start..line_end];
        let indent_len = line_text.len() - line_text.trim_start().len();
        // When "/" follows an existing block marker, replace that marker too so choosing a
        // block type converts the current line instead of stacking two markers.
        let (replace_start, indent) =
            if slash_offset == line_start + pl_core::block_marker_len(line_text) {
                (line_start, &line_text[..indent_len])
            } else {
                (slash_offset, "")
            };
        let end = self.state.active_editor.wysiwyg_cursor;
        let replacement = format!("{indent}{prefix}");
        self.state
            .replace_document_bytes(replace_start, end, &replacement);
        self.state
            .set_wysiwyg_cursor(replace_start + indent.len() + caret_offset);
        self.state.close_slash_menu();
        focus.focus(ids::WYSIWYG_PANE);
    }

    /// Insert the highlighted slash-menu block.
    fn apply_slash_selection(&mut self, focus: &mut FocusState) {
        let Some(menu) = self.state.slash_menu().cloned() else {
            return;
        };
        let results = pl_core::filter_slash_items(&menu.query);
        let Some(&item_index) = results.get(menu.selected) else {
            self.state.close_slash_menu();
            return;
        };
        let kind = pl_core::SLASH_ITEMS[item_index].kind;
        self.apply_slash_item(kind, menu.slash_offset, focus);
    }

    fn handle_wysiwyg_key(&mut self, key: &str, text: Option<&str>, focus: &mut FocusState) {
        self.state.set_active_pane(EditorPane::Wysiwyg);
        if self.state.slash_menu().is_some() {
            match key {
                "ArrowDown" => {
                    self.state.move_slash_selection(1);
                    pl_ui::ensure_selected_visible(&mut self.state);
                    return;
                }
                "ArrowUp" => {
                    self.state.move_slash_selection(-1);
                    pl_ui::ensure_selected_visible(&mut self.state);
                    return;
                }
                "Enter" | "NumpadEnter" | "Tab" => {
                    self.apply_slash_selection(focus);
                    return;
                }
                "Escape" => {
                    self.state.close_slash_menu();
                    return;
                }
                _ => {}
            }
        }
        let trigger_offset = if text == Some("/") {
            slash_line_start(&self.state)
        } else {
            None
        };
        match key {
            "Backspace" => pl_edit::backspace_at_cursor(self.state.editor_mut()),
            "Delete" => pl_edit::delete_forward_at_cursor(self.state.editor_mut()),
            "Enter" | "NumpadEnter" => {
                // Enter on an empty list item ends the current block; even if IME left a stale Shift state,
                // it must not be turned into a hard line break, otherwise the caret would stay after the previous list.
                let empty_block = pl_edit::is_empty_block_at_cursor(self.state.active_editor());
                if self.state.modifiers.shift && !empty_block {
                    pl_edit::hard_break_at_cursor(self.state.editor_mut());
                } else {
                    pl_edit::paragraph_break_at_cursor(self.state.editor_mut());
                }
            }
            "ArrowLeft" => self.state.move_wysiwyg_cursor_chars(-1),
            "ArrowRight" => self.state.move_wysiwyg_cursor_chars(1),
            "ArrowUp" => self.move_wysiwyg_line(-1),
            "ArrowDown" => self.move_wysiwyg_line(1),
            "Home" => {
                let line = self
                    .state
                    .line_col_from_byte(self.state.active_editor.wysiwyg_cursor)
                    .0;
                let offset = self.state.byte_from_line_col(line, 0);
                self.state
                    .set_document_cursor(offset, self.state.modifiers.shift);
            }
            "End" => {
                let line = self
                    .state
                    .line_col_from_byte(self.state.active_editor.wysiwyg_cursor)
                    .0;
                let offset = self.state.byte_from_line_col(line, usize::MAX);
                self.state
                    .set_document_cursor(offset, self.state.modifiers.shift);
            }
            "Escape" => {
                self.state.active_editor.selection = None;
                focus.clear();
            }
            "Tab" => pl_edit::insert_at_cursor(self.state.editor_mut(), "  "),
            _ => {
                if let Some(text) = text {
                    pl_edit::insert_at_cursor(self.state.editor_mut(), text);
                }
            }
        }
        if let Some(slash_offset) = trigger_offset {
            self.state.open_slash_menu(slash_offset);
        }
        self.state.refresh_slash_menu();
    }

    fn move_wysiwyg_line(&mut self, delta: i32) {
        let (line, col) = self
            .state
            .line_col_from_byte(self.state.active_editor.wysiwyg_cursor);
        let line_count = self.state.active_editor.lines.len();
        let target = (line as i32 + delta).clamp(0, line_count.saturating_sub(1) as i32) as usize;
        let offset = self.state.byte_from_line_col(target, col);
        self.state
            .set_document_cursor(offset, self.state.modifiers.shift);
    }
}

/// Persist panic details to `config/panic.log`; GUI-subsystem builds have no console, so an
/// otherwise invisible panic would only surface as exit code 101.
fn install_panic_log() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("unknown panic");
        let location = info
            .location()
            .map(|location| {
                format!(
                    "{}:{}:{}",
                    location.file(),
                    location.line(),
                    location.column()
                )
            })
            .unwrap_or_default();
        let entry = format!(
            "panicked at {location}: {message}\n{}\n",
            std::backtrace::Backtrace::force_capture()
        );
        let path = pl_config::config_dir().join("panic.log");
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            use std::io::Write;
            let _ = file.write_all(entry.as_bytes());
        }
        default_hook(info);
    }));
}

fn main() -> Result<()> {
    install_panic_log();
    // Migrate the six scattered config files from the old layout into the unified one before reading.
    let _ = pl_config::migrate_legacy();
    let saved_config = pl_config::load_config();
    let config = WindowConfig {
        title: "Plumark".to_owned(),
        width: saved_config.window.width.max(1),
        height: saved_config.window.height.max(1),
        decorations: false,
        position: saved_config.window.position,
        maximized: saved_config.window.maximized,
        icon: Some(include_bytes!("../../assets/icons/plumark_64.png").to_vec()),
    };
    // Initialize the viewport with the restored window size so session column widths are not clamped against the default size first.
    let mut state = AppState::new(config.width, config.height);
    // Restore the last opened folder; keep the empty state if none was chosen or the directory is no longer valid.
    if let Some(root) = &saved_config.last_vault {
        let tree = pl_vault::scan_tree(root);
        state.set_file_tree(root.clone(), tree);
    }
    state.settings.values = saved_config.values;
    state.settings.sync_llm_fields();
    pl_i18n::set_language(pl_i18n::Language::from_index(
        state.settings.values.language,
    ));
    pl_theme::set_theme(pl_theme::Theme::from_index(state.settings.values.theme));
    pl_theme::set_body_font_size(state.settings.values.font_size);
    state.search.case_sensitive = state.settings.values.search_case_sensitive;
    state.set_mode(state.settings.values.view_mode());
    if !state.settings.values.show_sidebar {
        state.toggle_sidebar();
    }
    if !state.settings.values.show_chat {
        state.toggle_chat();
    }
    let restored_session = pl_config::load_session(&state.vault_root);
    restore_session(&mut state, restored_session);
    restore_chat_history(&mut state);
    let saved_session_revision = session_revision(&session_state(&state));
    let saved_chat_history_revision = chat_history_revision(&state.chat_history);

    let (agent_tx, agent_rx) = mpsc::channel();
    let (search_tx, search_rx) = mpsc::channel();
    let mut app = PlumarkApp {
        state,
        cache: MarkdownCache::new(),
        layout_cache: LayoutCache::new(),
        source_cache: SourceLayoutCache::new(),
        saved_config_revision: 0, // Refreshed to the actual revision right after construction below
        saved_session_revision,
        saved_chat_history_revision,
        journal_day: None,
        window_action: None,
        title_click: None,
        auto_save_deadline: None,
        auto_save_revision: 0,
        persist_deadline: None,
        agent_tx,
        agent_rx,
        agent_pending: 0,
        agent_poll_deadline: None,
        window_geometry: saved_config.window,
        search_tx,
        search_rx,
        search_generation: 0,
        search_result_generation: 0,
        search_cancel: pl_search::SearchCancel::new(),
        search_deadline: None,
        search_worker_running: false,
        search_pending: None,
    };
    app.saved_config_revision = app.config_revision();
    app.prepare_journal_editing();
    run_with_setup(config, app, |redraw| {
        pl_view::set_redraw_callback(move || redraw.request_redraw());
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pl_core::DocId;

    fn table_lines() -> Vec<&'static str> {
        vec![
            "| Name | Value |",
            "| --- | --- |",
            "| a | 1 |",
            "| b | 2 |",
        ]
    }

    fn table_context(row: usize, col: usize) -> TableMenuContext {
        TableMenuContext {
            block_start: 0,
            block_end: 60,
            caret: 0,
            row,
            col,
        }
    }

    #[test]
    fn table_cell_splitting_round_trips_alignment_divider() {
        let cells = split_table_cells("| Name | Value |");
        assert_eq!(cells, vec!["Name", "Value"]);
        let cells = split_table_cells("| --- | :---: |");
        assert_eq!(join_table_cells(&cells), "| --- | :---: |");
        let cells = split_table_cells("| a\\|b | c |");
        assert_eq!(cells, vec!["a|b", "c"]);
    }

    #[test]
    fn table_row_operations_insert_and_delete_around_clicked_row() {
        // Insert below the header row lands as the first body row.
        let lines = edit_table_lines(&table_lines(), table_context(0, 1), 1).unwrap();
        assert_eq!(lines[2], "|  |  |");
        // Insert above a body row goes directly above that row.
        let lines = edit_table_lines(&table_lines(), table_context(2, 0), 0).unwrap();
        assert_eq!(lines[2], "| a | 1 |");
        assert_eq!(lines[3], "|  |  |");
        assert_eq!(lines[4], "| b | 2 |");
        // Deleting a body row keeps the rest.
        let lines = edit_table_lines(&table_lines(), table_context(1, 0), 4).unwrap();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[2], "| b | 2 |");
    }

    #[test]
    fn table_header_delete_promotes_first_body_row() {
        let lines = edit_table_lines(&table_lines(), table_context(0, 0), 4).unwrap();
        assert_eq!(lines[0], "| a | 1 |");
        assert_eq!(lines[1], "| --- | --- |");
        assert_eq!(lines[2], "| b | 2 |");
    }

    #[test]
    fn table_column_operations_insert_and_delete() {
        // Insert a column left of the clicked one: divider gains a `---` cell.
        let lines = edit_table_lines(&table_lines(), table_context(1, 1), 2).unwrap();
        assert_eq!(lines[0], "| Name |  | Value |");
        assert_eq!(lines[1], "| --- | --- | --- |");
        assert_eq!(lines[2], "| a |  | 1 |");
        // Insert right of the clicked column.
        let lines = edit_table_lines(&table_lines(), table_context(1, 1), 3).unwrap();
        assert_eq!(lines[2], "| a | 1 |  |");
        // Delete the clicked column.
        let lines = edit_table_lines(&table_lines(), table_context(1, 0), 5).unwrap();
        assert_eq!(lines[0], "| Value |");
        assert_eq!(lines[2], "| 1 |");
        // Deleting the last column removes the whole table.
        let one_column: Vec<&str> = lines.iter().map(|line| line.as_str()).collect();
        let lines = edit_table_lines(&one_column, table_context(0, 0), 5).unwrap();
        assert!(lines.is_empty());
    }

    #[test]
    fn table_operations_reject_malformed_tables() {
        // Malformed tables are left untouched.
        assert!(edit_table_lines(&["just text"], table_context(0, 0), 0).is_none());
        assert!(edit_table_lines(&["| a |", "no divider"], table_context(0, 0), 0).is_none());
    }

    /// Clicked cell: header `Name`, body rows `a`/`b`, second column `1`/`2`.
    /// Source starts at 0, so block-relative offsets equal document offsets.
    fn clicked_cell_context(caret: usize) -> TableMenuContext {
        TableMenuContext {
            block_start: 0,
            block_end: 60,
            caret,
            row: 2,
            col: 1,
        }
    }

    #[test]
    fn table_cell_range_finds_cell_text_and_skips_escapes() {
        let lines = table_lines();
        assert_eq!(table_cell_range(lines[0], 0), Some((2, 6)));
        assert_eq!(table_cell_range(lines[0], 1), Some((9, 14)));
        assert_eq!(table_cell_range("| a\\|b | c |", 0), Some((2, 6)));
        assert_eq!(table_cell_range(lines[0], 5), None);
    }

    #[test]
    fn table_caret_follows_cell_after_row_insert_and_delete() {
        let lines = table_lines();
        // Click on "2" in row 2, column 1 (line 3 starts at 41, the cell at 47..48).
        let context = clicked_cell_context(47);
        // Insert a row above: the clicked row shifts down one line.
        let new_lines = edit_table_lines(&lines, context, 0).unwrap();
        assert_eq!(new_lines[3], "|  |  |");
        let offset = table_caret_offset(&lines, &new_lines, context, 0, 2).unwrap();
        assert_eq!(offset, 55);
        assert_eq!(&new_lines.join("\n")[55..56], "2");
        // Insert a row below: the clicked cell does not move.
        let new_lines = edit_table_lines(&lines, context, 1).unwrap();
        let offset = table_caret_offset(&lines, &new_lines, context, 1, 2).unwrap();
        assert_eq!(offset, 47);
        // Delete the clicked row: the caret falls back to the same row index in the
        // remaining table, now holding "1".
        let new_lines = edit_table_lines(&lines, context, 4).unwrap();
        let offset = table_caret_offset(&lines, &new_lines, context, 4, 2).unwrap();
        assert_eq!(offset, 37);
        assert_eq!(&new_lines.join("\n")[37..38], "1");
    }

    #[test]
    fn table_caret_follows_cell_after_column_insert() {
        let lines = table_lines();
        // Click on "a" in row 1, column 0 (line 2 starts at 31, the cell at 33..34).
        let context = TableMenuContext {
            block_start: 0,
            block_end: 60,
            caret: 33,
            row: 1,
            col: 0,
        };
        // Insert a column left: the clicked cell shifts one column right.
        let new_lines = edit_table_lines(&lines, context, 2).unwrap();
        let offset = table_caret_offset(&lines, &new_lines, context, 2, 2).unwrap();
        assert_eq!(offset, 45);
        assert_eq!(&new_lines.join("\n")[45..46], "a");
        // Insert a column right: the clicked cell keeps its column, but the wider
        // header and divider shift it further down the block.
        let new_lines = edit_table_lines(&lines, context, 3).unwrap();
        let offset = table_caret_offset(&lines, &new_lines, context, 3, 2).unwrap();
        assert_eq!(offset, 42);
        assert_eq!(&new_lines.join("\n")[42..43], "a");
        // Delete a column: the caret lands on the nearest surviving cell in its row.
        let new_lines = edit_table_lines(&lines, context, 5).unwrap();
        let offset = table_caret_offset(&lines, &new_lines, context, 5, 2).unwrap();
        assert_eq!(offset, 20);
        assert_eq!(&new_lines.join("\n")[20..21], "1");
    }

    #[test]
    fn table_caret_falls_back_to_block_start_when_table_is_removed() {
        let lines = table_lines();
        // Deleting the last column removes the whole table.
        let one_column: Vec<&str> = vec!["| a |", "| --- |"];
        let new_lines = edit_table_lines(&one_column, table_context(0, 0), 5).unwrap();
        assert!(new_lines.is_empty());
        assert_eq!(
            table_caret_offset(&lines, &new_lines, table_context(0, 0), 5, 1),
            None
        );
    }

    #[test]
    fn splitter_hits_request_resize_cursor() {
        assert!(is_splitter_hit(Some(ids::SIDEBAR_SPLITTER)));
        assert!(is_splitter_hit(Some(ids::CHAT_SPLITTER)));
        assert!(is_splitter_hit(Some(ids::SPLIT_DIVIDER)));
        assert!(!is_splitter_hit(Some(ids::EDITOR)));
        assert!(!is_splitter_hit(None));
    }

    #[test]
    fn title_bar_pointers_request_expected_window_actions() {
        let mut app = test_app();
        assert!(app.handle_title_bar_pointer_down(Some(ids::TITLE_BAR), (300, 10)));
        assert_eq!(app.take_window_action(), Some(WindowAction::Drag));
        assert!(app.handle_title_bar_pointer_down(Some(ids::WINDOW_MINIMIZE), (900, 10)));
        assert_eq!(app.take_window_action(), Some(WindowAction::Minimize));
        assert!(app.handle_title_bar_pointer_down(Some(ids::WINDOW_CLOSE), (1080, 10)));
        assert_eq!(app.take_window_action(), Some(WindowAction::Close));
        assert!(app.handle_title_bar_pointer_down(Some(ids::RESIZE_BOTTOM_RIGHT), (1110, 645)));
        assert_eq!(
            app.take_window_action(),
            Some(WindowAction::Resize(ResizeEdge::BottomRight))
        );
        assert!(!app.handle_title_bar_pointer_down(Some(ids::EDITOR), (400, 200)));
        assert_eq!(app.take_window_action(), None);
    }

    #[test]
    fn double_click_title_bar_toggles_maximize() {
        let mut app = test_app();
        app.handle_title_bar_pointer_down(Some(ids::TITLE_BAR), (300, 10));
        assert_eq!(app.take_window_action(), Some(WindowAction::Drag));
        app.handle_title_bar_pointer_down(Some(ids::TITLE_BAR), (302, 11));
        assert_eq!(app.take_window_action(), Some(WindowAction::ToggleMaximize));
        app.handle_title_bar_pointer_down(Some(ids::TITLE_BAR), (300, 10));
        assert_eq!(app.take_window_action(), Some(WindowAction::Drag));
    }

    #[test]
    fn resize_handles_request_matching_cursors() {
        let mut app = test_app();
        for (id, expected) in [
            (ids::RESIZE_TOP, CursorKind::NsResize),
            (ids::RESIZE_LEFT, CursorKind::EwResize),
            (ids::RESIZE_TOP_LEFT, CursorKind::NwseResize),
            (ids::RESIZE_TOP_RIGHT, CursorKind::NeswResize),
        ] {
            app.state.set_hovered(Some(id));
            assert_eq!(app.cursor(), expected);
        }
        app.set_window_maximized(true);
        assert!(app.state.window_maximized);
    }

    #[test]
    fn editor_mode_buttons_map_to_three_modes() {
        let (agent_tx, agent_rx) = mpsc::channel();
        let (search_tx, search_rx) = mpsc::channel();
        let mut app = PlumarkApp {
            state: AppState::default(),
            cache: MarkdownCache::new(),
            layout_cache: LayoutCache::new(),
            source_cache: SourceLayoutCache::new(),
            saved_config_revision: 0,
            saved_session_revision: 0,
            saved_chat_history_revision: 0,
            journal_day: None,
            window_action: None,
            title_click: None,
            auto_save_deadline: None,
            auto_save_revision: 0,
            persist_deadline: None,
            agent_tx,
            agent_rx,
            agent_pending: 0,
            agent_poll_deadline: None,
            window_geometry: pl_config::WindowGeometryState::default(),
            search_tx,
            search_rx,
            search_generation: 0,
            search_result_generation: 0,
            search_cancel: pl_search::SearchCancel::new(),
            search_deadline: None,
            search_worker_running: false,
            search_pending: None,
        };
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.handle_click(Some(ids::SOURCE_TOOL), &mut focus, &mut measurer);
        assert_eq!(app.state.mode, ViewMode::Source);
        app.handle_click(Some(ids::SPLIT_TOOL), &mut focus, &mut measurer);
        assert_eq!(app.state.mode, ViewMode::Split);
        app.handle_click(Some(ids::BLOCKS_TOOL), &mut focus, &mut measurer);
        assert_eq!(app.state.mode, ViewMode::Wysiwyg);
    }

    #[test]
    fn chat_mode_button_opens_menu_and_selection_updates_mode() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        assert_eq!(app.state.chat_mode, ChatMode::Qa);

        app.handle_click(Some(ids::CHAT_MODE_TOGGLE), &mut focus, &mut measurer);
        assert!(app.state.chat_mode_menu().is_some());
        assert_eq!(app.state.chat_mode, ChatMode::Qa);

        app.handle_click(Some(ids::chat_mode_menu(1)), &mut focus, &mut measurer);
        assert_eq!(app.state.chat_mode, ChatMode::Agent);
        assert!(app.state.chat_mode_menu().is_none());

        app.handle_click(Some(ids::CHAT_MODE_TOGGLE), &mut focus, &mut measurer);
        app.handle_click(Some(ids::chat_mode_menu(0)), &mut focus, &mut measurer);
        assert_eq!(app.state.chat_mode, ChatMode::Qa);
        assert!(app.state.chat_mode_menu().is_none());
    }

    #[test]
    fn chat_mode_menu_closes_on_toggle_escape_and_outside_click() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::CHAT_MODE_TOGGLE), &mut focus, &mut measurer);
        assert!(app.state.chat_mode_menu().is_some());
        app.handle_click(Some(ids::CHAT_MODE_TOGGLE), &mut focus, &mut measurer);
        assert!(app.state.chat_mode_menu().is_none());

        app.handle_click(Some(ids::CHAT_MODE_TOGGLE), &mut focus, &mut measurer);
        app.handle_key("Escape", None, &mut focus);
        assert!(app.state.chat_mode_menu().is_none());

        app.handle_click(Some(ids::CHAT_MODE_TOGGLE), &mut focus, &mut measurer);
        app.event(
            Event::PointerDown {
                x: 5,
                y: 5,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert!(app.state.chat_mode_menu().is_none());
    }

    #[test]
    fn chat_tools_toggle_collapses_and_expands() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        assert!(!app.state.chat_tools_expanded);
        app.handle_click(Some(ids::CHAT_TOOLS_TOGGLE), &mut focus, &mut measurer);
        assert!(app.state.chat_tools_expanded);
        app.handle_click(Some(ids::CHAT_TOOLS_TOGGLE), &mut focus, &mut measurer);
        assert!(!app.state.chat_tools_expanded);
    }

    #[test]
    fn agent_results_are_drained_into_pending_message() {
        let mut app = test_app();
        app.state.chat_messages.push(mock::ChatMessage {
            role: mock::ChatRole::Assistant,
            text: String::new(),
            state: ChatMessageState::Pending,
            tool_log: Vec::new(),
        });
        app.agent_pending = 1;
        app.agent_tx
            .send(AgentEvent::Done(AgentResponse {
                text: "Answered the question".to_owned(),
                tool_log: vec!["read_note → ok".to_owned()],
                wrote_files: false,
                written_paths: Vec::new(),
            }))
            .unwrap();
        assert!(app.drain_agent_results());
        assert_eq!(app.state.chat_messages[0].text, "Answered the question");
        assert_eq!(app.state.chat_messages[0].state, ChatMessageState::Done);
        assert_eq!(app.state.chat_messages[0].tool_log.len(), 1);
        assert_eq!(app.agent_pending, 0);
    }

    #[test]
    fn agent_stream_events_append_to_pending_message() {
        let mut app = test_app();
        app.state.chat_messages.push(mock::ChatMessage {
            role: mock::ChatRole::Assistant,
            text: String::new(),
            state: ChatMessageState::Pending,
            tool_log: Vec::new(),
        });
        app.agent_pending = 1;
        app.agent_tx
            .send(AgentEvent::Delta("First part".to_owned()))
            .unwrap();
        app.agent_tx
            .send(AgentEvent::Delta("Second part".to_owned()))
            .unwrap();
        app.agent_tx
            .send(AgentEvent::Tool("read_note → ok".to_owned()))
            .unwrap();
        assert!(app.drain_agent_results());
        assert_eq!(app.state.chat_messages[0].text, "First partSecond part");
        assert_eq!(
            app.state.chat_messages[0].tool_log,
            vec!["read_note → ok".to_owned()]
        );
        assert_eq!(app.state.chat_messages[0].state, ChatMessageState::Pending);

        app.agent_tx
            .send(AgentEvent::Done(AgentResponse {
                text: "First partSecond part".to_owned(),
                tool_log: vec!["read_note → ok".to_owned()],
                wrote_files: false,
                written_paths: Vec::new(),
            }))
            .unwrap();
        assert!(app.drain_agent_results());
        assert_eq!(app.state.chat_messages[0].state, ChatMessageState::Done);
        assert_eq!(app.agent_pending, 0);
    }

    fn test_app() -> PlumarkApp {
        let (agent_tx, agent_rx) = mpsc::channel();
        let (search_tx, search_rx) = mpsc::channel();
        let mut app = PlumarkApp {
            state: AppState::default(),
            cache: MarkdownCache::new(),
            layout_cache: LayoutCache::new(),
            source_cache: SourceLayoutCache::new(),
            saved_config_revision: 0,
            saved_session_revision: 0,
            saved_chat_history_revision: 0,
            journal_day: None,
            window_action: None,
            title_click: None,
            auto_save_deadline: None,
            auto_save_revision: 0,
            persist_deadline: None,
            agent_tx,
            agent_rx,
            agent_pending: 0,
            agent_poll_deadline: None,
            window_geometry: pl_config::WindowGeometryState::default(),
            search_tx,
            search_rx,
            search_generation: 0,
            search_result_generation: 0,
            search_cancel: pl_search::SearchCancel::new(),
            search_deadline: None,
            search_worker_running: false,
            search_pending: None,
        };
        app.state.docs = pl_core::mock::docs();
        app.state.tabs = pl_core::mock::initial_tabs();
        app.state.active_editor.lines = vec!["hello world".to_owned()].into();
        app.state.active_editor_target = Some(pl_core::TabTarget::Doc(DocId(0)));
        app.state.chat_input.set_text("hello world");
        app
    }

    fn chat_message(role: mock::ChatRole, text: &str) -> ChatMessage {
        ChatMessage {
            role,
            text: text.to_owned(),
            state: ChatMessageState::Done,
            tool_log: Vec::new(),
        }
    }

    #[test]
    fn chat_history_button_archives_and_restores_conversation() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state
            .chat_messages
            .push(chat_message(mock::ChatRole::User, "Test title"));

        app.handle_click(Some(ids::CHAT_HISTORY), &mut focus, &mut measurer);
        assert!(app.state.chat_history.open);
        assert_eq!(app.state.chat_history.entries.len(), 1);
        assert_eq!(app.state.chat_history.entries[0].title, "Test title");

        app.state.clear_chat();
        app.handle_chat_history_click(
            Some(ids::chat_history_entry(0)),
            &mut focus,
            (0, 0),
            &mut rr_shell::ApproxMeasurer,
        );
        assert!(!app.state.chat_history.open);
        assert_eq!(app.state.chat_messages.len(), 1);
        assert_eq!(app.state.chat_messages[0].text, "Test title");
    }

    #[test]
    fn chat_new_archives_then_history_delete_removes_entry() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state
            .chat_messages
            .push(chat_message(mock::ChatRole::User, "first"));

        app.handle_click(Some(ids::CHAT_NEW), &mut focus, &mut measurer);
        assert!(app.state.chat_messages.is_empty());
        assert_eq!(app.state.chat_history.entries.len(), 1);

        app.handle_click(Some(ids::CHAT_HISTORY), &mut focus, &mut measurer);
        app.state.delete_chat_history(0);
        assert!(app.state.chat_history.entries.is_empty());
        assert!(app.state.chat_history.active_id.is_none());
    }

    #[test]
    fn chat_history_persists_only_after_content_changes() {
        let mut app = test_app();
        let before = chat_history_revision(&app.state.chat_history);
        app.state
            .chat_messages
            .push(chat_message(mock::ChatRole::User, "persist me"));
        app.persist_chat_history();
        let after = chat_history_revision(&app.state.chat_history);
        assert_ne!(before, after);
        app.persist_chat_history();
        assert_eq!(after, chat_history_revision(&app.state.chat_history));

        let parsed =
            pl_config::parse_chat_history(&pl_config::render_chat_history(&app.state.chat_history))
                .unwrap();
        assert_eq!(parsed.entries, app.state.chat_history.entries);
    }

    #[test]
    fn consecutive_chats_keep_separate_history_entries() {
        let mut app = test_app();
        app.state
            .chat_messages
            .push(chat_message(mock::ChatRole::User, "first topic"));
        app.state.start_new_chat();
        assert_eq!(app.state.chat_history.entries.len(), 1);

        app.state
            .chat_messages
            .push(chat_message(mock::ChatRole::User, "second topic"));
        app.state.sync_chat_history();
        assert_eq!(app.state.chat_history.entries.len(), 2);
        assert_eq!(app.state.chat_history.entries[0].title, "second topic");
        assert_eq!(app.state.chat_history.entries[1].title, "first topic");

        // After resuming an old session the list is reordered by update time; switching by index must still hit the original entry.
        app.state.switch_chat_history(1);
        assert_eq!(app.state.chat_messages[0].text, "first topic");

        app.state
            .chat_messages
            .push(chat_message(mock::ChatRole::Assistant, "follow-up"));
        app.state.sync_chat_history();
        assert_eq!(app.state.chat_history.entries[0].title, "first topic");
        assert!(app.state.switch_chat_history(1));
        assert_eq!(app.state.chat_messages[0].text, "second topic");
    }

    #[test]
    fn sidebar_virtual_pages_open_without_vault() {
        let mut app = test_app();
        app.state.vault_root = PathBuf::new();
        app.state.tabs.clear();
        app.state.active_tab = 0;
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::sidebar_doc(0)), &mut focus, &mut measurer);
        assert_eq!(app.state.active_tab_target(), Some(TabTarget::Journals));
        assert!(app.state.journals.is_none());

        app.handle_click(Some(ids::sidebar_doc(1)), &mut focus, &mut measurer);
        assert_eq!(app.state.active_tab_target(), Some(TabTarget::Calendar));
    }

    #[test]
    fn session_without_tabs_defaults_to_journals() {
        let (mut app, root) = temp_vault_app();
        app.state.tabs.clear();
        restore_session(&mut app.state, pl_config::SessionState::default());
        assert_eq!(app.state.active_tab_target(), Some(TabTarget::Journals));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn session_restore_brings_back_files_and_panel_state() {
        let (mut app, root) = temp_vault_app();
        app.state.docs.clear();
        app.state.tabs.clear();
        app.state.active_doc_key = 0;
        app.state.active_tab = 0;
        app.state.active_editor.lines = Vec::new().into();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("first.md"), "# first").unwrap();
        std::fs::write(root.join("second.md"), "# second\n\nbody").unwrap();

        let session = pl_config::SessionState {
            tabs: vec![
                pl_config::SessionTab::Doc(PathBuf::from("first.md")),
                pl_config::SessionTab::Doc(PathBuf::from("second.md")),
                pl_config::SessionTab::Journals,
            ],
            active_tab: 1,
            sidebar_collapsed: true,
            chat_collapsed: true,
            sidebar_width: 300,
            chat_width: 320,
            side_panel_page: SidePanelPage::Related,
            view_mode: ViewMode::Source,
            source_cursor: 3,
            wysiwyg_cursor: 9,
            doc_scroll_y: 12,
            wysiwyg_scroll_y: 8,
            tree_root_expanded: false,
            expanded_dirs: Vec::new(),
            ..pl_config::SessionState::default()
        };
        restore_session(&mut app.state, session);

        assert_eq!(app.state.tabs.len(), 3);
        assert_eq!(app.state.active_tab, 1);
        assert_eq!(app.state.source_text(), "# second\n\nbody");
        assert!(app.state.sidebar_collapsed);
        assert!(app.state.chat_collapsed);
        assert_eq!(app.state.preferred_sidebar_width(), 300);
        assert_eq!(app.state.preferred_chat_width(), 320);
        assert_eq!(app.state.sidebar_width, 300);
        assert_eq!(app.state.chat_width, 320);
        assert_eq!(app.state.side_panel_page, SidePanelPage::Related);
        assert_eq!(app.state.mode, ViewMode::Source);
        assert_eq!(app.state.document_offset(), 3);
        assert_eq!(app.state.active_editor.doc_scroll_y, 12);
        assert_eq!(app.state.active_editor.wysiwyg_scroll_y, 8);
        assert!(!app.state.is_tree_root_expanded());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn session_restores_panel_widths_even_without_tabs() {
        let mut app = test_app();
        app.state.vault_root = PathBuf::new();
        app.state.set_panel_widths(360, 300);
        let mut session = session_state(&app.state);
        session.tabs.clear();
        assert_eq!(session.sidebar_width, 360);
        assert_eq!(session.chat_width, 300);

        let mut restored = test_app();
        restored.state.vault_root = PathBuf::new();
        restore_session(&mut restored.state, session);
        assert_eq!(restored.state.preferred_sidebar_width(), 360);
        assert_eq!(restored.state.preferred_chat_width(), 300);
        assert_eq!(restored.state.sidebar_width, 360);
        assert_eq!(restored.state.chat_width, 300);
    }

    #[test]
    fn set_window_geometry_updates_persisted_state() {
        let mut app = test_app();
        app.set_window_geometry(WindowGeometry {
            width: 1440,
            height: 900,
            position: Some((40, 60)),
            maximized: true,
        });
        assert_eq!(
            app.window_geometry,
            pl_config::WindowGeometryState {
                width: 1440,
                height: 900,
                position: Some((40, 60)),
                maximized: true,
            }
        );
        assert!(app.state.window_maximized);
    }

    #[test]
    fn clicking_sticky_tree_row_collapses_its_folder() {
        let node =
            |name: &str, path: &str, is_dir: bool, children: Vec<pl_core::vault::FileNode>| {
                pl_core::vault::FileNode {
                    name: name.to_owned(),
                    path: PathBuf::from(path),
                    is_dir,
                    children,
                }
            };
        let mut app = test_app();
        app.state.set_file_tree(
            PathBuf::from("vault"),
            vec![node(
                "a",
                "a",
                true,
                vec![node(
                    "b",
                    "a/b",
                    true,
                    vec![node("note.md", "a/b/note.md", false, Vec::new())]
                        .into_iter()
                        .chain((0..30).map(|index| {
                            node(
                                &format!("file-{index}.md"),
                                &format!("a/b/file-{index}.md"),
                                false,
                                Vec::new(),
                            )
                        }))
                        .collect(),
                )],
            )],
        );
        app.state.expand_tree_dir(PathBuf::from("a"));
        app.state.expand_tree_dir(PathBuf::from("a/b"));
        app.state.resize(1112, 647);
        // Scroll so the file inside b is the first visible row: a and b stay pinned.
        app.state.tree_scroll_y = 2 * pl_core::TREE_ROW_HEIGHT;
        let viewport_height = pl_view::sidebar_tree_rect(&app.state).height;
        assert_eq!(app.state.sticky_tree_rows(viewport_height).len(), 2);

        app.handle_tree_sticky_click(1);
        assert!(!app.state.is_dir_expanded(Path::new("a/b")));
        assert!(app.state.is_dir_expanded(Path::new("a")));
    }

    #[test]
    fn session_state_round_trip_restores_tree_fold_state() {
        let dirs = vec![
            pl_core::vault::FileNode {
                name: "Journals".to_owned(),
                path: PathBuf::from("Journals"),
                is_dir: true,
                children: Vec::new(),
            },
            pl_core::vault::FileNode {
                name: "daily".to_owned(),
                path: PathBuf::from("daily"),
                is_dir: true,
                children: Vec::new(),
            },
        ];
        let mut app = test_app();
        app.state
            .set_file_tree(PathBuf::from("vault"), dirs.clone());
        app.state.toggle_tree_row(1);
        app.state.toggle_tree_root();

        let mut session = session_state(&app.state);
        // Restore with in-memory-only tabs so tests do not create journal files in the repository directory.
        session.tabs = vec![pl_config::SessionTab::Calendar];
        session.active_tab = 0;
        assert!(!session.tree_root_expanded);
        assert_eq!(session.expanded_dirs, vec![PathBuf::from("daily")]);

        let mut restored = test_app();
        restored.state.set_file_tree(PathBuf::from("vault"), dirs);
        restore_session(&mut restored.state, session);
        assert!(!restored.state.is_tree_root_expanded());
        assert!(restored.state.is_dir_expanded(Path::new("daily")));
        assert!(!restored.state.is_dir_expanded(Path::new("Journals")));
    }

    #[test]
    fn session_round_trip_preserves_each_tabs_editor_state() {
        let (mut app, root) = temp_vault_app();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("first.md"), "# first\n\nbody").unwrap();
        app.state.docs[0].path = Some(root.join("first.md"));
        app.state.active_editor.wysiwyg_cursor = 4;
        app.state.active_editor.doc_scroll_y = 18;
        app.state.active_editor.wysiwyg_scroll_y = 24;
        app.state.activate_tab(1);
        app.state.active_editor.wysiwyg_cursor = 0;
        app.state.active_editor.doc_scroll_y = 55;
        app.state.activate_tab(2);
        app.state.active_editor.doc_scroll_y = 9;

        let session = session_state(&app.state);
        assert_eq!(session.tab_editors.len(), session.tabs.len());
        let text = pl_config::render_session(&session);
        let parsed = pl_config::parse_session(&text).expect("session JSON parses");
        assert_eq!(parsed.tab_editors, session.tab_editors);

        let (mut restored, restored_root) = temp_vault_app();
        std::fs::create_dir_all(&restored_root).unwrap();
        std::fs::write(restored_root.join("first.md"), "# first\n\nbody").unwrap();
        restored.state.docs = app.state.docs.clone();
        restored.state.active_editor_target = None;
        restored.state.editors.clear();
        restore_session(&mut restored.state, parsed);
        assert_eq!(restored.state.active_editor.doc_scroll_y, 9);
        restored.state.activate_tab(0);
        assert_eq!(restored.state.active_editor.doc_scroll_y, 18);
        assert_eq!(restored.state.active_editor.wysiwyg_scroll_y, 24);
        restored.state.activate_tab(1);
        assert_eq!(restored.state.active_editor.doc_scroll_y, 55);
    }

    #[test]
    fn tab_switch_event_preserves_scroll_instead_of_scrolling_to_caret() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state.tabs = vec![TabTarget::Doc(DocId(0)), TabTarget::Doc(DocId(1))];
        app.state.active_tab = 0;
        app.state.active_editor_target = Some(TabTarget::Doc(DocId(0)));
        app.state.editors.clear();
        app.state.active_editor.doc_scroll_y = 180;
        app.state.active_editor.wysiwyg_scroll_y = 240;

        app.event(
            Event::PointerDown {
                x: 200,
                y: 40,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::tab(1)),
            &mut measurer,
        );
        app.event(
            Event::PointerUp {
                x: 200,
                y: 40,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::tab(1)),
            &mut measurer,
        );
        assert_eq!(app.state.active_tab, 1);
        assert_eq!(app.state.active_editor.doc_scroll_y, 0);
        assert_eq!(app.state.active_editor.wysiwyg_scroll_y, 0);

        app.event(
            Event::PointerDown {
                x: 100,
                y: 40,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::tab(0)),
            &mut measurer,
        );
        app.event(
            Event::PointerUp {
                x: 100,
                y: 40,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::tab(0)),
            &mut measurer,
        );
        assert_eq!(app.state.active_tab, 0);
        assert_eq!(app.state.active_editor.doc_scroll_y, 180);
        assert_eq!(app.state.active_editor.wysiwyg_scroll_y, 240);
    }

    #[test]
    fn passive_pointer_move_does_not_dirty_the_frame() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        assert!(!app.event(
            Event::PointerMove { x: 12, y: 34 },
            &mut focus,
            None,
            &mut measurer,
        ));
        assert!(app.event(
            Event::Wheel {
                x: 12,
                y: 34,
                delta: 1.0,
            },
            &mut focus,
            None,
            &mut measurer,
        ));
    }

    #[test]
    fn hover_change_dirties_the_frame() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state.set_hovered(Some(ids::EDITOR));
        assert!(app.event(
            Event::PointerMove { x: 12, y: 34 },
            &mut focus,
            None,
            &mut measurer,
        ));
        assert_eq!(app.state.hovered(), None);
        assert!(!app.event(
            Event::PointerMove { x: 13, y: 35 },
            &mut focus,
            None,
            &mut measurer,
        ));
        assert!(app.event(
            Event::PointerMove { x: 14, y: 36 },
            &mut focus,
            Some(ids::EDITOR),
            &mut measurer,
        ));
        assert_eq!(app.state.hovered(), Some(ids::EDITOR));
    }

    #[test]
    fn chat_input_resize_moves_always_dirty_the_frame() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        let original = app.state.chat_input_height;
        app.state.begin_chat_input_resize(500);
        // Repaint is required even when the hit item is unchanged, otherwise the drag would appear frozen until release.
        for y in [490, 480, 470] {
            assert!(app.event(
                Event::PointerMove { x: 100, y },
                &mut focus,
                Some(ids::CHAT_INPUT_RESIZER),
                &mut measurer,
            ));
        }
        assert_eq!(app.state.chat_input_height, original + 30);
    }

    #[test]
    fn splitter_drag_defers_session_writes_until_pointer_up() {
        let mut app = test_app();
        let config_revision = app.config_revision();
        app.saved_config_revision = config_revision;
        app.saved_session_revision = session_revision(&session_state(&app.state));
        app.saved_chat_history_revision = chat_history_revision(&app.state.chat_history);
        let session_before = app.saved_session_revision;
        let sidebar_before = app.state.preferred_sidebar_width();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.state.begin_splitter_drag(Splitter::Sidebar, 200);
        for x in [210, 220, 230] {
            app.event(
                Event::PointerMove { x, y: 100 },
                &mut focus,
                Some(ids::SIDEBAR_SPLITTER),
                &mut measurer,
            );
            assert_eq!(app.saved_session_revision, session_before);
            assert_eq!(app.saved_config_revision, config_revision);
            assert!(app.persist_deadline.is_some());
            assert!(app.next_deadline().is_some());
        }
        assert_eq!(app.state.preferred_sidebar_width(), sidebar_before + 30);

        app.event(
            Event::PointerUp {
                x: 230,
                y: 100,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::SIDEBAR_SPLITTER),
            &mut measurer,
        );
        assert_eq!(app.state.dragging_splitter(), None);
        assert_ne!(app.saved_session_revision, session_before);
        assert_eq!(app.saved_config_revision, config_revision);
        assert_eq!(app.persist_deadline, None);
    }

    #[test]
    fn splitter_drag_flushes_after_debounce_delay_without_pointer_up() {
        let mut app = test_app();
        app.saved_config_revision = app.config_revision();
        app.saved_session_revision = session_revision(&session_state(&app.state));
        app.saved_chat_history_revision = chat_history_revision(&app.state.chat_history);
        let session_before = app.saved_session_revision;
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.state.begin_splitter_drag(Splitter::Sidebar, 200);
        app.event(
            Event::PointerMove { x: 240, y: 100 },
            &mut focus,
            Some(ids::SIDEBAR_SPLITTER),
            &mut measurer,
        );
        assert_eq!(app.saved_session_revision, session_before);
        let deadline = app
            .next_deadline()
            .expect("drag schedules a persist deadline");
        assert!(deadline.saturating_duration_since(Instant::now()) <= PERSIST_DEBOUNCE_DELAY);
        assert!(!app.tick(deadline - Duration::from_millis(1)));
        assert_eq!(app.saved_session_revision, session_before);
        assert!(app.persist_deadline.is_some());

        app.tick(deadline);
        assert_ne!(app.saved_session_revision, session_before);
        assert_eq!(app.persist_deadline, None);
    }

    #[test]
    fn side_panel_tabs_switch_and_related_item_opens_doc() {
        let mut app = test_app();
        app.state.active_editor.lines = app.state.docs[0]
            .content
            .split('\n')
            .map(str::to_owned)
            .collect::<Vec<_>>()
            .into();
        let expected = app.state.related_items()[0].doc_id;
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::RELATED_TAB), &mut focus, &mut measurer);
        assert_eq!(app.state.side_panel_page, SidePanelPage::Related);
        app.handle_click(Some(ids::related_doc(0)), &mut focus, &mut measurer);
        assert_eq!(app.state.active_doc_id(), Some(expected));
        assert_eq!(
            app.state.active_tab_target(),
            Some(TabTarget::Doc(expected))
        );
        app.handle_click(Some(ids::CHAT_TAB), &mut focus, &mut measurer);
        assert_eq!(app.state.side_panel_page, SidePanelPage::Chat);
    }

    #[test]
    fn related_section_toggles_update_expanded_state() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        assert!(!app.state.related_backlinks_expanded);
        assert!(!app.state.related_outlinks_expanded);
        assert!(app.state.related_outline_expanded);
        assert!(app.state.related_tasks_expanded);
        app.handle_click(
            Some(ids::RELATED_BACKLINKS_TOGGLE),
            &mut focus,
            &mut measurer,
        );
        app.handle_click(
            Some(ids::RELATED_OUTLINKS_TOGGLE),
            &mut focus,
            &mut measurer,
        );
        app.handle_click(Some(ids::RELATED_OUTLINE_TOGGLE), &mut focus, &mut measurer);
        app.handle_click(Some(ids::RELATED_TASKS_TOGGLE), &mut focus, &mut measurer);
        assert!(app.state.related_backlinks_expanded);
        assert!(app.state.related_outlinks_expanded);
        assert!(!app.state.related_outline_expanded);
        assert!(!app.state.related_tasks_expanded);
    }

    #[test]
    fn clicking_outline_row_moves_editor_cursor_to_that_heading() {
        let mut app = test_app();
        app.state.active_editor.lines = vec![
            "# Recent".to_owned(),
            "## headline2".to_owned(),
            "- [ ] todo".to_owned(),
        ]
        .into();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.handle_click(Some(ids::related_detail_row(1)), &mut focus, &mut measurer);
        let source = app.state.source_text();
        assert_eq!(
            app.state.active_editor.wysiwyg_cursor,
            source.find("## headline2").unwrap()
        );
        assert_eq!(app.state.active_editor.cursor_line, 1);
    }

    #[test]
    fn clicking_footnote_jump_moves_editor_cursor_to_target() {
        let mut app = test_app();
        let source = "A footnote[^1].\n\n[^1]: Footnote body.\n";
        app.state.active_editor.lines =
            source.lines().map(str::to_owned).collect::<Vec<_>>().into();
        app.state.active_editor.doc_revision += 1;
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        let definition = source.find("[^1]:").unwrap();
        let reference = source.find("[^1]").unwrap();
        app.handle_click(
            Some(ids::footnote_jump(definition)),
            &mut focus,
            &mut measurer,
        );
        assert_eq!(app.state.active_editor.wysiwyg_cursor, definition);
        assert_eq!(app.state.active_editor.cursor_line, 2);
        assert!(focus.is_focused(ids::WYSIWYG_PANE));

        app.handle_click(
            Some(ids::footnote_jump(reference)),
            &mut focus,
            &mut measurer,
        );
        assert_eq!(app.state.active_editor.wysiwyg_cursor, reference);
        assert_eq!(app.state.active_editor.cursor_line, 0);
    }

    #[test]
    fn clicking_footnote_jump_keeps_target_in_view_without_blank_page() {
        let mut app = test_app();
        let mut body = String::new();
        for i in 0..20 {
            body.push_str(&format!("Line {i} with some text.\n\n"));
        }
        body.push_str("A footnote[^1].\n\n[^1]: Footnote body.\n");
        app.state.active_editor.lines = body.lines().map(str::to_owned).collect::<Vec<_>>().into();
        app.state.active_editor.doc_revision += 1;
        let source = app.state.source_text();
        let definition = source.find("[^1]:").unwrap();
        let reference = source.find("[^1]").unwrap();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        let (_, pane) = pl_view::panes(&app.state);
        let text_rect = pl_view::editor_text_rect(pane);

        app.handle_click(
            Some(ids::footnote_jump(definition)),
            &mut focus,
            &mut measurer,
        );
        let max_scroll =
            pl_view::wysiwyg_max_scroll(&app.state, &app.cache, &app.layout_cache, &mut measurer);
        assert!(max_scroll > 0);
        assert!(app.state.active_editor.wysiwyg_scroll_y <= max_scroll);
        let layout = app.layout_cache.get_or_layout_with_images_and_details(
            app.state.active_doc_key,
            app.state.active_editor.doc_revision,
            &source,
            text_rect,
            &app.cache,
            &mut measurer,
            &[],
            app.state.settings.values.show_remote_images,
            &app.state.active_editor.collapsed_details,
            app.state.active_editor.details_revision,
            app.state.active_editor.pending_hard_break,
        );
        let caret = pl_view::wysiwyg::offset_to_point(&layout, definition).expect("caret");
        let y = caret.baseline - app.state.active_editor.wysiwyg_scroll_y;
        assert!(
            y >= pane.y && y <= pane.bottom(),
            "definition caret {y} outside pane {}..{}",
            pane.y,
            pane.bottom()
        );

        app.handle_click(
            Some(ids::footnote_jump(reference)),
            &mut focus,
            &mut measurer,
        );
        assert!(app.state.active_editor.wysiwyg_scroll_y <= max_scroll);
        let caret = pl_view::wysiwyg::offset_to_point(&layout, reference).expect("caret");
        let y = caret.baseline - app.state.active_editor.wysiwyg_scroll_y;
        assert!(
            y >= pane.y && y <= pane.bottom(),
            "reference caret {y} outside pane {}..{}",
            pane.y,
            pane.bottom()
        );
    }

    #[test]
    fn clicking_task_row_moves_editor_cursor_to_that_task() {
        let mut app = test_app();
        app.state.active_editor.lines = vec![
            "# Recent".to_owned(),
            "## headline2".to_owned(),
            "- [ ] todo".to_owned(),
        ]
        .into();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.handle_click(Some(ids::related_detail_row(2)), &mut focus, &mut measurer);
        let source = app.state.source_text();
        assert_eq!(
            app.state.active_editor.wysiwyg_cursor,
            source.find("- [ ] todo").unwrap()
        );
        assert_eq!(app.state.active_editor.cursor_line, 2);
    }

    #[test]
    fn clicking_sixth_task_row_still_moves_editor_cursor() {
        let mut app = test_app();
        app.state.active_editor.lines = vec![
            "# Recent".to_owned(),
            "## headline2".to_owned(),
            "- [ ] task 1".to_owned(),
            "- [ ] task 2".to_owned(),
            "- [ ] task 3".to_owned(),
            "- [ ] task 4".to_owned(),
            "- [ ] task 5".to_owned(),
            "- [ ] task 6".to_owned(),
        ]
        .into();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.handle_click(Some(ids::related_detail_row(7)), &mut focus, &mut measurer);
        let source = app.state.source_text();
        assert_eq!(
            app.state.active_editor.wysiwyg_cursor,
            source.find("- [ ] task 6").unwrap()
        );
        assert_eq!(app.state.active_editor.cursor_line, 7);
    }

    #[test]
    fn sidebar_calendar_entry_opens_virtual_tab() {
        let mut app = test_app();
        let source = app.state.source_text();
        let mut focus = FocusState::default();

        app.handle_click(
            Some(ids::sidebar_doc(1)),
            &mut focus,
            &mut rr_shell::ApproxMeasurer,
        );

        assert_eq!(app.state.active_tab_target(), Some(TabTarget::Calendar));
        assert!(app.state.is_calendar_active());
        assert!(focus.is_focused(ids::CALENDAR_PANE));
        assert_eq!(app.state.source_text(), "");
        app.state.activate_tab(0);
        assert_eq!(app.state.source_text(), source);
    }

    #[test]
    fn calendar_controls_navigate_month_and_selection() {
        let mut app = test_app();
        app.state.calendar = pl_core::CalendarState::at(pl_core::CalendarDate {
            year: 2026,
            month: 12,
            day: 6,
        });
        app.state.open_calendar();
        let mut focus = FocusState::default();

        app.handle_click(
            Some(ids::CALENDAR_NEXT_MONTH),
            &mut focus,
            &mut rr_shell::ApproxMeasurer,
        );
        assert_eq!(
            (
                app.state.calendar().visible_year,
                app.state.calendar().visible_month
            ),
            (2027, 1)
        );

        app.handle_click(
            Some(ids::CALENDAR_TODAY),
            &mut focus,
            &mut rr_shell::ApproxMeasurer,
        );
        assert_eq!(app.state.calendar().selected.day, 6);
        assert_eq!(app.state.calendar().visible_days().len(), 35);

        let mut measurer = rr_shell::ApproxMeasurer;
        let layout =
            pl_view::calendar::layout(&app.state, pl_view::content_rect(&app.state), &mut measurer);
        let day_id = ids::calendar_day(layout.cells.len() - 1);
        let last_date = pl_view::calendar::cell_date(&layout, layout.cells.len() - 1).unwrap();
        app.handle_click(Some(day_id), &mut focus, &mut rr_shell::ApproxMeasurer);
        assert_eq!(app.state.calendar().selected, last_date);
    }

    #[test]
    fn calendar_keyboard_navigation_stays_on_virtual_page() {
        let mut app = test_app();
        app.state.calendar = pl_core::CalendarState::at(pl_core::CalendarDate {
            year: 2026,
            month: 12,
            day: 6,
        });
        app.state.open_calendar();
        let mut focus = FocusState::default();
        focus.focus(ids::CALENDAR_PANE);
        let source = app.state.source_text();

        app.handle_key("ArrowRight", None, &mut focus);
        assert_eq!(app.state.calendar().selected.day, 7);
        app.handle_key("ArrowUp", None, &mut focus);
        assert_eq!(
            app.state.calendar().selected,
            pl_core::CalendarDate {
                year: 2026,
                month: 11,
                day: 30
            }
        );
        assert_eq!(app.state.source_text(), source);
    }

    #[test]
    fn dragging_calendar_task_moves_it_between_date_files() {
        let (mut app, root) = temp_vault_app();
        let source = pl_core::journals::JournalDate {
            year: 2026,
            month: 12,
            day: 6,
        };
        let target = source.add_days(1);
        let source_path = root.join(source.relative_path());
        std::fs::create_dir_all(source_path.parent().unwrap()).unwrap();
        std::fs::write(
            &source_path,
            format!("# {}\n- [ ] keep\n- [x] move me\n", source.short_label()),
        )
        .unwrap();

        app.state.calendar = pl_core::CalendarState::at(pl_core::CalendarDate {
            year: 2026,
            month: 12,
            day: 6,
        });
        app.state.open_calendar();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        let layout =
            pl_view::calendar::layout(&app.state, pl_view::content_rect(&app.state), &mut measurer);
        let source_cell = layout
            .cells
            .iter()
            .position(|cell| cell.date.day == 6)
            .unwrap();
        let target_cell = layout
            .cells
            .iter()
            .position(|cell| cell.date.day == 7)
            .unwrap();
        let row_rect = pl_view::calendar::task_row_rect(&layout.cells[source_cell], 1);
        let start = (
            row_rect.x + row_rect.width / 2,
            row_rect.y + row_rect.height / 2,
        );
        let target_rect = layout.cells[target_cell].rect;
        let end = (
            target_rect.x + target_rect.width / 2,
            target_rect.y + target_rect.height / 2,
        );
        let task_id = ids::calendar_task(source_cell, 1);

        app.event(
            Event::PointerDown {
                x: start.0,
                y: start.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(task_id),
            &mut measurer,
        );
        assert!(app.state.calendar().task_drag().is_some());
        app.event(
            Event::PointerMove { x: end.0, y: end.1 },
            &mut focus,
            Some(ids::calendar_day(target_cell)),
            &mut measurer,
        );
        assert_eq!(
            app.state.calendar().task_drag().unwrap().target,
            Some(target_cell)
        );
        app.event(
            Event::PointerUp {
                x: end.0,
                y: end.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::calendar_day(target_cell)),
            &mut measurer,
        );

        assert_eq!(
            std::fs::read_to_string(&source_path).unwrap(),
            format!("# {}\n- [ ] keep\n", source.short_label())
        );
        let target_path = root.join(target.relative_path());
        assert_eq!(
            std::fs::read_to_string(&target_path).unwrap(),
            format!("# {}\n- [x] move me\n", target.short_label())
        );
        assert_eq!(
            app.state.calendar().selected,
            pl_core::CalendarDate {
                year: 2026,
                month: 12,
                day: 7
            }
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_active_tree_drag_requests_grabbing_cursor() {
        let mut app = test_app();
        app.state.set_file_tree(
            PathBuf::from("notes"),
            vec![pl_core::vault::FileNode {
                name: "daily".to_owned(),
                path: PathBuf::from("daily"),
                is_dir: true,
                children: Vec::new(),
            }],
        );
        app.state.set_hovered(Some(ids::tree_node(0)));
        assert_eq!(app.cursor(), CursorKind::Default);

        app.state.begin_tree_drag(0, (0, 0));
        app.state.update_tree_drag((20, 0), Some(PathBuf::new()));
        assert_eq!(app.cursor(), CursorKind::Grabbing);
        app.state.cancel_tree_drag();
        assert_eq!(app.cursor(), CursorKind::Default);
    }

    #[test]
    fn wheel_delta_is_inverted_before_scrolling() {
        let mut app = test_app();
        app.state.resize(1112, 647);
        app.state.active_editor.lines = (0..200)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .into();
        app.state.set_mode(ViewMode::Source);
        app.state.active_editor.doc_scroll_y = 100;
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.event(
            Event::Wheel {
                x: 0,
                y: 0,
                delta: 1.0,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert_eq!(app.state.active_editor.doc_scroll_y, 79);

        app.state.chat_messages = (0..40)
            .map(|index| mock::ChatMessage {
                role: mock::ChatRole::User,
                text: format!("message {index}"),
                state: ChatMessageState::Done,
                tool_log: Vec::new(),
            })
            .collect();
        app.state.chat_scroll_y = 100;
        app.state.pointer = (900, 300);
        app.event(
            Event::Wheel {
                x: 0,
                y: 0,
                delta: 1.0,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert_eq!(app.state.chat_scroll_y, 84);
    }

    #[test]
    fn repeated_enter_keeps_source_caret_visible() {
        let mut app = test_app();
        app.state.resize(1112, 647);
        app.state.active_editor.lines = vec!["start".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_mode(ViewMode::Source);
        app.state.active_editor.cursor_line = 0;
        app.state.active_editor.cursor_col = 5;
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);
        let mut measurer = rr_shell::ApproxMeasurer;
        let (source, _) = pl_view::panes(&app.state);

        for _ in 0..60 {
            app.event(
                Event::KeyDown {
                    key: "Enter".to_owned(),
                    text: None,
                },
                &mut focus,
                None,
                &mut measurer,
            );
            let layout = app.source_cache.get_or_layout(
                app.state.active_doc_key,
                app.state.active_editor.doc_revision,
                &app.state.active_editor.lines,
                pl_view::editor_text_rect(source),
                app.state.settings.values.word_wrap,
                &mut measurer,
            );
            let byte = app.state.byte_from_line_col(
                app.state.active_editor.cursor_line,
                app.state.active_editor.cursor_col,
            ) - app
                .state
                .byte_from_line_col(app.state.active_editor.cursor_line, 0);
            let visual = pl_view::source_editor::cursor_visual_index(
                &layout.visuals,
                app.state.active_editor.cursor_line,
                byte,
            );
            let y = source.y
                + pl_theme::SOURCE_TOP_PADDING
                + visual as i32 * pl_theme::SOURCE_LINE_HEIGHT
                - app.state.active_editor.doc_scroll_y;
            assert!(
                (source.y..source.bottom()).contains(&y),
                "source caret left the pane at y={y}, scroll={}",
                app.state.active_editor.doc_scroll_y
            );
        }
        assert!(app.state.active_editor.doc_scroll_y > 0);
    }

    #[test]
    fn repeated_enter_keeps_wysiwyg_caret_visible() {
        let mut app = test_app();
        app.state.resize(1112, 647);
        app.state.active_editor.lines = vec!["start".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_mode(ViewMode::Wysiwyg);
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        let mut measurer = rr_shell::ApproxMeasurer;
        let (_, pane) = pl_view::panes(&app.state);

        for _ in 0..60 {
            app.event(
                Event::KeyDown {
                    key: "Enter".to_owned(),
                    text: None,
                },
                &mut focus,
                None,
                &mut measurer,
            );
            let source = app.state.source_text();
            let layout = app.layout_cache.get_or_layout_with_images_and_details(
                app.state.active_doc_key,
                app.state.active_editor.doc_revision,
                &source,
                pl_view::editor_text_rect(pane),
                &app.cache,
                &mut measurer,
                &[],
                app.state.settings.values.show_remote_images,
                &app.state.active_editor.collapsed_details,
                app.state.active_editor.details_revision,
                app.state.active_editor.pending_hard_break,
            );
            let point =
                pl_view::wysiwyg::offset_to_point(&layout, app.state.active_editor.wysiwyg_cursor)
                    .expect("caret point");
            let y = point.baseline - app.state.active_editor.wysiwyg_scroll_y;
            assert!(
                (pane.y..pane.bottom()).contains(&y),
                "wysiwyg caret left the pane at y={y}, scroll={}",
                app.state.active_editor.wysiwyg_scroll_y
            );
        }
        assert!(app.state.active_editor.wysiwyg_scroll_y > 0);
    }

    #[test]
    fn split_wheel_scrolls_both_panes() {
        let mut app = test_app();
        app.state.resize(1112, 647);
        app.state.active_editor.lines = (0..200)
            .map(|index| format!("## Heading {index}"))
            .collect::<Vec<_>>()
            .into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_mode(ViewMode::Split);
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        let (source, _) = pl_view::panes(&app.state);
        app.state.pointer = (source.x + 20, source.y + 100);

        app.event(
            Event::Wheel {
                x: 0,
                y: 0,
                delta: -3.0,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert!(app.state.active_editor.doc_scroll_y > 0);
        assert!(app.state.active_editor.wysiwyg_scroll_y > 0);

        let previous_doc = app.state.active_editor.doc_scroll_y;
        let (_, preview) = pl_view::panes(&app.state);
        app.state.pointer = (preview.x + 20, preview.y + 100);
        app.event(
            Event::Wheel {
                x: 0,
                y: 0,
                delta: 2.0,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert!(app.state.active_editor.doc_scroll_y < previous_doc);
    }

    #[test]
    fn source_drag_selects_text_and_releases_on_pointer_up() {
        let mut app = test_app();
        app.state.set_mode(ViewMode::Source);
        let (source, _) = pl_view::panes(&app.state);
        let text_x = pl_view::editor_text_rect(source).x + pl_theme::SOURCE_GUTTER_WIDTH;
        let baseline = source.y + pl_theme::SOURCE_TOP_PADDING;
        let start = (text_x + 2, baseline - 4);
        let end = (
            text_x + pl_ui::primitives::approx_text_width("hello", pl_theme::FONT_BODY) as i32 + 2,
            baseline - 4,
        );
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.event(
            Event::PointerDown {
                x: start.0,
                y: start.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::EDITOR),
            &mut measurer,
        );
        assert_eq!(app.state.dragging_text(), Some(TextTarget::Source));
        app.event(
            Event::PointerMove { x: end.0, y: end.1 },
            &mut focus,
            Some(ids::EDITOR),
            &mut measurer,
        );
        assert_eq!(app.state.selection_range(), Some((0, 5)));
        app.event(
            Event::PointerUp {
                x: end.0,
                y: end.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::EDITOR),
            &mut measurer,
        );
        assert_eq!(app.state.dragging_text(), None);
        assert_eq!(app.state.selection_range(), Some((0, 5)));
        let toolbar = app.state.selection_toolbar().unwrap();
        assert_eq!(toolbar.target, TextTarget::Source);
        assert_eq!(toolbar.anchor, end);
    }

    #[test]
    fn double_click_selects_word_in_source() {
        let mut app = test_app();
        app.state.set_mode(ViewMode::Source);
        let (source, _) = pl_view::panes(&app.state);
        let text_x = pl_view::editor_text_rect(source).x + pl_theme::SOURCE_GUTTER_WIDTH;
        let baseline = source.y + pl_theme::SOURCE_TOP_PADDING;
        let point = (
            text_x
                + pl_ui::primitives::approx_text_width("hello world ", pl_theme::FONT_BODY) as i32,
            baseline - 4,
        );
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        for _ in 0..2 {
            app.event(
                Event::PointerDown {
                    x: point.0,
                    y: point.1,
                    button: rr_input::PointerButton::Left,
                },
                &mut focus,
                Some(ids::EDITOR),
                &mut measurer,
            );
        }
        assert_eq!(app.state.selection_range(), Some((6, 11)));
    }

    #[test]
    fn chat_drag_selects_text() {
        let mut app = test_app();
        let input = pl_ui::chat_input_rect(
            pl_view::chat_panel_rect(&app.state),
            app.state.chat_input_height,
        );
        let text_x = input.x;
        let text_y = input.y + input.height / 2;
        let start = (text_x + 2, text_y);
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        let end = (
            text_x + measurer.measure("hello", pl_theme::FONT_HINT, None) as i32 + 1,
            text_y,
        );

        app.event(
            Event::PointerDown {
                x: start.0,
                y: start.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::CHAT_INPUT),
            &mut measurer,
        );
        app.event(
            Event::PointerMove { x: end.0, y: end.1 },
            &mut focus,
            Some(ids::CHAT_INPUT),
            &mut measurer,
        );
        assert_eq!(app.state.chat_selection_range(), Some((0, 5)));
    }

    #[test]
    fn chat_input_top_edge_drag_resizes_input() {
        let mut app = test_app();
        let grip = pl_ui::chat_input_resize_rect(
            pl_view::chat_panel_rect(&app.state),
            app.state.chat_input_height,
        );
        let start = (grip.x + 20, grip.y + grip.height / 2);
        let original = app.state.chat_input_height;
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.event(
            Event::PointerDown {
                x: start.0,
                y: start.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::CHAT_INPUT_RESIZER),
            &mut measurer,
        );
        assert!(app.state.dragging_chat_input_resize());
        app.event(
            Event::PointerMove {
                x: start.0,
                y: start.1 - 30,
            },
            &mut focus,
            Some(ids::CHAT_INPUT_RESIZER),
            &mut measurer,
        );
        assert_eq!(app.state.chat_input_height, original + 30);
        assert_eq!(app.cursor(), CursorKind::NsResize);
        app.event(
            Event::PointerUp {
                x: start.0,
                y: start.1 - 30,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::CHAT_INPUT_RESIZER),
            &mut measurer,
        );
        assert!(!app.state.dragging_chat_input_resize());
        assert_eq!(app.state.chat_input_height, original + 30);
    }

    fn press_ctrl(app: &mut PlumarkApp, key: &str, focus: &mut FocusState) {
        app.state.modifiers.control = true;
        app.handle_key(key, None, focus);
        app.state.modifiers.control = false;
    }

    /// Dispatch the due debounced search and wait for its result deterministically in tests.
    fn pump_search(app: &mut PlumarkApp) {
        if app.search_deadline.is_some() {
            app.dispatch_search();
        }
        let timeout = Instant::now() + Duration::from_secs(5);
        loop {
            app.drain_search_results();
            if !app.search_worker_running && app.search_pending.is_none() {
                break;
            }
            assert!(Instant::now() < timeout, "background search timed out");
            std::thread::yield_now();
        }
    }

    fn type_search(app: &mut PlumarkApp, value: &str, focus: &mut FocusState) {
        for character in value.chars() {
            let key = character.to_string();
            app.handle_key(&key, Some(&key), focus);
        }
        pump_search(app);
    }

    #[test]
    fn ctrl_p_opens_search_and_typing_filters_across_docs() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::CHAT_INPUT);

        press_ctrl(&mut app, "p", &mut focus);
        assert!(app.state.search.open);
        assert!(focus.is_focused(ids::SEARCH_INPUT));

        type_search(&mut app, "review", &mut focus);
        assert_eq!(app.state.search.query(), "review");
        assert!(!app.state.search.hits.is_empty());
        assert!(app
            .state
            .search
            .hits
            .iter()
            .any(|result| result.hit.doc_id != app.state.active_doc_id()));
    }

    #[test]
    fn rapid_search_typing_debounces_and_discards_stale_results() {
        let (mut app, root) = temp_vault_app();
        std::fs::write(root.join("alpha.md"), "alpha needle").unwrap();
        let mut focus = FocusState::default();
        press_ctrl(&mut app, "p", &mut focus);

        for character in "needle".chars() {
            let key = character.to_string();
            app.handle_key(&key, Some(&key), &mut focus);
        }
        assert!(
            !app.search_worker_running,
            "typing must not start a worker before debounce"
        );
        assert!(app.search_deadline.is_some());
        assert_eq!(app.search_generation, 6);

        pump_search(&mut app);
        assert!(app
            .state
            .search
            .hits
            .iter()
            .any(|result| result.path == PathBuf::from("alpha.md")));

        let previous = app.state.search.hits.clone();
        app.search_generation += 1;
        app.search_cancel.set(app.search_generation);
        app.search_tx
            .send(SearchOutcome {
                generation: 6,
                results: Vec::new(),
                file_tree: None,
                done: true,
            })
            .unwrap();
        assert!(!app.drain_search_results());
        assert_eq!(app.state.search.hits, previous);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn streamed_search_chunks_accumulate_incrementally() {
        let mut app = test_app();
        app.search_generation = 1;
        app.begin_search_results(1);
        app.search_worker_running = true;

        let make_result = |name: &str| pl_core::SearchResult {
            hit: pl_core::SearchHit {
                doc_id: None,
                kind: pl_core::SearchHitKind::Filename,
                byte_start: 0,
                byte_end: 4,
                line: 0,
                col: 0,
            },
            title: name.to_owned(),
            path: PathBuf::from(name),
            snippet: pl_core::SearchSnippet::default(),
        };

        app.search_tx
            .send(SearchOutcome {
                generation: 1,
                results: vec![make_result("a.md"), make_result("b.md")],
                file_tree: None,
                done: false,
            })
            .unwrap();
        assert!(app.drain_search_results());
        assert_eq!(app.state.search.hits.len(), 2);
        assert!(app.state.search.searching);
        app.state.search.select_hit(1);

        // A stale chunk must not alter the current result list.
        app.search_tx
            .send(SearchOutcome {
                generation: 0,
                results: vec![make_result("stale.md")],
                file_tree: None,
                done: false,
            })
            .unwrap();
        app.search_tx
            .send(SearchOutcome {
                generation: 1,
                results: vec![make_result("c.md")],
                file_tree: None,
                done: true,
            })
            .unwrap();
        assert!(app.drain_search_results());
        assert_eq!(app.state.search.hits.len(), 3);
        assert_eq!(app.state.search.selected, 1);
        assert!(!app.state.search.searching);
        assert!(!app.search_worker_running);
    }

    #[test]
    fn redraw_wakeup_drains_streamed_search_results() {
        let mut app = test_app();
        app.search_generation = 1;
        app.begin_search_results(1);
        app.search_worker_running = true;
        app.search_tx
            .send(SearchOutcome {
                generation: 1,
                results: vec![pl_core::SearchResult {
                    hit: pl_core::SearchHit {
                        doc_id: None,
                        kind: pl_core::SearchHitKind::Filename,
                        byte_start: 0,
                        byte_end: 4,
                        line: 0,
                        col: 0,
                    },
                    title: "wakeup.md".to_owned(),
                    path: PathBuf::from("wakeup.md"),
                    snippet: pl_core::SearchSnippet::default(),
                }],
                file_tree: None,
                done: true,
            })
            .unwrap();

        // rr-shell's UserEvent::Redraw handler calls tick() before requesting a draw.
        assert!(app.tick(Instant::now()));
        assert_eq!(app.state.search.hits.len(), 1);
        assert_eq!(app.state.search.hits[0].title, "wakeup.md");
        assert!(!app.state.search.searching);
    }

    #[test]
    fn background_search_discovers_new_files_without_loading_vault() {
        let (mut app, root) = temp_vault_app();
        let docs_before = app.state.docs.len();
        let mut focus = FocusState::default();
        press_ctrl(&mut app, "p", &mut focus);
        std::fs::write(root.join("external.md"), "unique_needle_here").unwrap();

        type_search(&mut app, "unique_needle_here", &mut focus);
        assert!(app
            .state
            .search
            .hits
            .iter()
            .any(|result| result.path == PathBuf::from("external.md")));
        assert_eq!(app.state.docs.len(), docs_before);
        assert!(app
            .state
            .file_tree
            .iter()
            .any(|node| node.name == "external.md"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn large_vault_search_dispatch_stays_constant_time_on_ui_thread() {
        let (mut app, root) = temp_vault_app();
        let docs_before = app.state.docs.len();
        let body = "Some note content without the keyword.\n".repeat(50);
        for index in 0..300 {
            let mut content = body.clone();
            if index == 299 {
                content.push_str("rare_needle_at_end\n");
            }
            std::fs::write(root.join(format!("note-{index:03}.md")), content).unwrap();
        }
        let mut focus = FocusState::default();
        press_ctrl(&mut app, "p", &mut focus);
        app.state.search.set_query("rare_needle_at_end");
        app.refresh_search();

        let started = Instant::now();
        app.dispatch_search();
        assert!(
            started.elapsed() < Duration::from_millis(50),
            "UI thread dispatch should not scale with vault size"
        );
        pump_search(&mut app);
        assert!(app
            .state
            .search
            .hits
            .iter()
            .any(|result| result.path == PathBuf::from("note-299.md")));
        assert_eq!(app.state.docs.len(), docs_before);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ctrl_comma_opens_settings_and_escape_closes_it() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);

        press_ctrl(&mut app, ",", &mut focus);
        assert!(app.state.settings.open);
        assert!(focus.is_focused(ids::SETTINGS_SEARCH_INPUT));

        press_ctrl(&mut app, "p", &mut focus);
        assert!(!app.state.search.open);

        app.handle_key("Escape", None, &mut focus);
        assert!(!app.state.settings.open);
        assert!(!focus.is_focused(ids::SETTINGS_SEARCH_INPUT));
    }

    #[test]
    fn settings_search_filters_rows_and_clicks_apply_values() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        press_ctrl(&mut app, ",", &mut focus);
        type_search(&mut app, "font", &mut focus);

        let rows = settings::visible_rows(&app.state);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, SettingId::FontSize);
        assert_eq!(app.state.settings.query(), "font");

        app.handle_settings_click(
            Some(ids::settings_row(0)),
            &mut focus,
            (0, 0),
            &mut rr_shell::ApproxMeasurer,
        );
        assert_eq!(app.state.settings.values.font_size, 17);
        assert_eq!(pl_theme::body_font_size(), 17.0);
        app.handle_settings_click(
            Some(ids::settings_step_minus(0)),
            &mut focus,
            (0, 0),
            &mut rr_shell::ApproxMeasurer,
        );
        assert_eq!(app.state.settings.values.font_size, 16);
        assert!(app.state.settings.revision > 0);

        pl_theme::set_body_font_size(16);
    }

    #[test]
    fn settings_theme_choice_switches_theme_immediately() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        press_ctrl(&mut app, ",", &mut focus);
        app.state
            .settings
            .select_category(SettingsCategory::Appearance);
        let rows = settings::visible_rows(&app.state);
        let theme_index = rows
            .iter()
            .position(|row| row.id == SettingId::Theme)
            .unwrap();

        app.handle_settings_click(
            Some(ids::settings_row(theme_index)),
            &mut focus,
            (0, 0),
            &mut rr_shell::ApproxMeasurer,
        );
        assert_eq!(app.state.settings.values.theme, 1);
        assert_eq!(pl_theme::current_theme(), pl_theme::Theme::Light);
        assert_eq!(
            pl_theme::resolve_color(pl_theme::WINDOW),
            pl_theme::light::WINDOW
        );

        app.handle_settings_click(
            Some(ids::settings_row(theme_index)),
            &mut focus,
            (0, 0),
            &mut rr_shell::ApproxMeasurer,
        );
        assert_eq!(pl_theme::current_theme(), pl_theme::Theme::Dark);
        assert_eq!(pl_theme::resolve_color(pl_theme::WINDOW), pl_theme::WINDOW);

        pl_theme::set_theme(pl_theme::Theme::Dark);
    }

    #[test]
    fn settings_toggle_updates_related_panel_state() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        press_ctrl(&mut app, ",", &mut focus);
        let rows = settings::visible_rows(&app.state);
        let sidebar_index = rows
            .iter()
            .position(|row| row.id == SettingId::ShowSidebar)
            .unwrap();
        assert!(!app.state.sidebar_collapsed);
        app.handle_settings_click(
            Some(ids::settings_row(sidebar_index)),
            &mut focus,
            (0, 0),
            &mut rr_shell::ApproxMeasurer,
        );
        assert!(!app.state.settings.values.show_sidebar);
        assert!(app.state.sidebar_collapsed);
    }

    #[test]
    fn settings_llm_input_click_positions_caret_and_drag_selects() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        press_ctrl(&mut app, ",", &mut focus);
        app.state.settings.select_category(SettingsCategory::Ai);
        app.state.settings.values.llm.model = "deepseek-chat".to_owned();
        app.state.settings.sync_llm_fields();

        let input = pl_ui::settings_dialog::llm_input_rect(&app.state, SettingId::LlmModel)
            .expect("model input rect");
        let click = (input.x + 8 + 40, input.y + 14);
        app.handle_settings_click(
            Some(ids::settings_llm_input(SettingId::LlmModel)),
            &mut focus,
            click,
            &mut measurer,
        );
        assert_eq!(app.state.settings.focused_input, Some(SettingId::LlmModel));
        assert_eq!(app.state.settings.dragging_input, Some(SettingId::LlmModel));
        let clicked = app
            .state
            .settings
            .text_field(SettingId::LlmModel)
            .unwrap()
            .cursor;
        assert!(
            clicked > 0 && clicked < "deepseek-chat".len(),
            "click landed at byte {clicked}"
        );

        let later = (input.x + 8 + 90, input.y + 14);
        app.dispatch_event(
            Event::PointerMove {
                x: later.0,
                y: later.1,
            },
            &mut focus,
            Some(ids::settings_llm_input(SettingId::LlmModel)),
            &mut measurer,
        );
        let (start, end) = app
            .state
            .settings
            .text_field(SettingId::LlmModel)
            .unwrap()
            .selection_range()
            .expect("drag selection");
        assert_eq!(start, clicked);
        assert!(end > clicked);

        app.dispatch_event(
            Event::PointerUp {
                x: later.0,
                y: later.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert_eq!(app.state.settings.dragging_input, None);
        assert_eq!(app.state.settings.values.llm.model, "deepseek-chat");
    }

    #[test]
    fn search_enter_jumps_and_selects_hit() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);
        press_ctrl(&mut app, "p", &mut focus);
        type_search(&mut app, "review", &mut focus);
        let hit = app.state.search.hits[0].hit;

        app.handle_key("Enter", None, &mut focus);
        assert!(!app.state.search.open);
        assert_eq!(app.state.active_doc_id(), hit.doc_id);
        assert_eq!(
            app.state.selection_range(),
            Some((hit.byte_start, hit.byte_end))
        );
        assert!(!app.state.search_matches_in_active_doc().is_empty());
        assert!(focus.is_focused(pane_id(app.state.active_editor.active_pane)));
    }

    #[test]
    fn escape_closes_search_but_keeps_query_and_hits() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        press_ctrl(&mut app, "p", &mut focus);
        type_search(&mut app, "review", &mut focus);
        let count = app.state.search.hits.len();

        app.handle_key("Escape", None, &mut focus);
        assert!(!app.state.search.open);
        assert_eq!(app.state.search.query(), "review");
        assert_eq!(app.state.search.hits.len(), count);
    }

    #[test]
    fn clicking_inside_search_dialog_keeps_it_open_and_outside_closes_it() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        press_ctrl(&mut app, "p", &mut focus);
        type_search(&mut app, "review", &mut focus);
        let dialog = pl_ui::dialog_rect(&app.state);

        app.event(
            Event::PointerDown {
                x: dialog.x + dialog.width / 2,
                y: dialog.y + dialog.height / 2,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::SEARCH_DIALOG),
            &mut measurer,
        );
        assert!(app.state.search.open);
        assert!(focus.is_focused(ids::SEARCH_INPUT));

        app.event(
            Event::PointerDown {
                x: 2,
                y: 2,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert!(!app.state.search.open);
    }

    #[test]
    fn clicking_search_input_places_caret_with_shared_hit_testing() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        press_ctrl(&mut app, "p", &mut focus);
        type_search(&mut app, "review", &mut focus);
        let input = pl_ui::search_dialog::search_input_rect(pl_ui::dialog_rect(&app.state));
        app.event(
            Event::PointerDown {
                x: input.x + 10,
                y: input.y + input.height / 2,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::SEARCH_INPUT),
            &mut measurer,
        );
        assert_eq!(app.state.search.input.cursor, 0);
        app.event(
            Event::PointerDown {
                x: input.right() - 4,
                y: input.y + input.height / 2,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::SEARCH_INPUT),
            &mut measurer,
        );
        assert_eq!(app.state.search.input.cursor, "review".len());
    }

    #[test]
    fn empty_focused_input_draws_caret() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.open_settings(&mut focus);
        let input = pl_ui::settings_dialog::search_input_rect(pl_ui::settings_dialog::dialog_rect(
            &app.state,
        ));
        app.event(
            Event::PointerDown {
                x: input.x + 10,
                y: input.y + input.height / 2,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::SETTINGS_SEARCH_INPUT),
            &mut measurer,
        );
        assert!(app.state.settings.query().is_empty());
        let mut frame = Frame::new();
        let mut scratch = Frame::new();
        frame.begin();
        app.draw(&mut frame, &mut scratch, &focus, &mut measurer, 1.0);
        assert!(
            frame.ime_cursor.is_some(),
            "empty focused input should anchor the IME caret"
        );
        assert!(frame.commands.iter().any(|command| matches!(
            command,
            rr_frame::DrawCommand::FillRect { color, .. } if *color == pl_theme::CURSOR
        )));
    }

    #[test]
    fn double_click_selects_word_and_triple_click_selects_all_in_shared_input() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        press_ctrl(&mut app, "p", &mut focus);
        type_search(&mut app, "hello world", &mut focus);
        let input = pl_ui::search_dialog::search_input_rect(pl_ui::dialog_rect(&app.state));
        let point = (input.x + 10, input.y + input.height / 2);
        for _ in 0..2 {
            app.event(
                Event::PointerDown {
                    x: point.0,
                    y: point.1,
                    button: rr_input::PointerButton::Left,
                },
                &mut focus,
                Some(ids::SEARCH_INPUT),
                &mut measurer,
            );
        }
        assert_eq!(app.state.search.input.selection_range(), Some((0, 5)));
        app.event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::SEARCH_INPUT),
            &mut measurer,
        );
        assert_eq!(
            app.state.search.input.selection_range(),
            Some((0, "hello world".len()))
        );
    }

    #[test]
    fn shared_input_supports_copy_cut_and_paste() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        press_ctrl(&mut app, "p", &mut focus);
        type_search(&mut app, "hello world", &mut focus);
        let input = pl_ui::search_dialog::search_input_rect(pl_ui::dialog_rect(&app.state));
        let point = (input.x + 10, input.y + input.height / 2);
        for _ in 0..2 {
            app.event(
                Event::PointerDown {
                    x: point.0,
                    y: point.1,
                    button: rr_input::PointerButton::Left,
                },
                &mut focus,
                Some(ids::SEARCH_INPUT),
                &mut measurer,
            );
        }
        if !pl_clipboard::write_text("seed") {
            return;
        }
        press_ctrl(&mut app, "c", &mut focus);
        assert_eq!(pl_clipboard::read_text().as_deref(), Some("hello"));
        press_ctrl(&mut app, "x", &mut focus);
        assert_eq!(app.state.search.query(), " world");
        press_ctrl(&mut app, "v", &mut focus);
        assert_eq!(app.state.search.query(), "hello world");
    }

    #[test]
    fn case_toggle_changes_hit_count() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["Review review".to_owned()].into();
        let mut focus = FocusState::default();
        press_ctrl(&mut app, "p", &mut focus);
        type_search(&mut app, "review", &mut focus);
        let active_hits: Vec<_> = app
            .state
            .search
            .hits
            .iter()
            .filter(|result| result.hit.doc_id == app.state.active_doc_id())
            .collect();
        assert_eq!(active_hits.len(), 2);

        app.state.search.case_sensitive = true;
        app.refresh_search();
        pump_search(&mut app);
        let active_hits: Vec<_> = app
            .state
            .search
            .hits
            .iter()
            .filter(|result| result.hit.doc_id == app.state.active_doc_id())
            .map(|result| result.hit)
            .collect();
        assert_eq!(active_hits.len(), 1);
        assert_eq!(active_hits[0].byte_start, 7);
    }

    #[test]
    fn search_dialog_lists_recent_files_until_query_is_typed() {
        let (mut app, root) = temp_vault_app();
        std::fs::write(root.join("recent.md"), "# recent").unwrap();
        app.state.set_recent_paths(vec![PathBuf::from("recent.md")]);
        let mut focus = FocusState::default();

        press_ctrl(&mut app, "p", &mut focus);
        assert!(app.state.search.showing_recent());
        assert_eq!(pl_ui::visible_row_count(&app.state), 1);

        type_search(&mut app, "review", &mut focus);
        assert!(!app.state.search.showing_recent());
        assert!(!app.state.search.hits.is_empty());

        for _ in 0.."review".len() {
            app.state.search.backspace();
            app.refresh_search();
        }
        pump_search(&mut app);
        assert!(app.state.search.showing_recent());
        assert_eq!(pl_ui::visible_row_count(&app.state), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_recent_enter_and_click_open_the_file() {
        let (mut app, root) = temp_vault_app();
        std::fs::write(root.join("recent.md"), "# recent").unwrap();
        app.state.set_recent_paths(vec![PathBuf::from("recent.md")]);
        let mut focus = FocusState::default();

        press_ctrl(&mut app, "p", &mut focus);
        app.handle_key("Enter", None, &mut focus);
        assert!(!app.state.search.open);
        assert_eq!(
            app.state.active_doc_path(),
            Some(root.join("recent.md").as_path())
        );

        app.state.set_recent_paths(vec![PathBuf::from("recent.md")]);
        press_ctrl(&mut app, "p", &mut focus);
        app.handle_click(
            Some(ids::search_result(0)),
            &mut focus,
            &mut rr_shell::ApproxMeasurer,
        );
        assert!(!app.state.search.open);
        assert_eq!(
            app.state.active_doc_path(),
            Some(root.join("recent.md").as_path())
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn filename_hit_opens_document_without_content_selection() {
        let mut app = test_app();
        let id = DocId::next();
        app.state.docs.push(mock::Doc {
            id,
            title: "Special Report".to_owned(),
            content: String::new(),
            path: None,
        });
        let mut focus = FocusState::default();
        press_ctrl(&mut app, "p", &mut focus);
        type_search(&mut app, "Special", &mut focus);

        let filename_index = app
            .state
            .search
            .hits
            .iter()
            .position(|result| {
                result.hit.doc_id == Some(id) && result.hit.kind == pl_core::SearchHitKind::Filename
            })
            .expect("filename should match");
        app.state.search.selected = filename_index;
        app.handle_key("Enter", None, &mut focus);

        assert_eq!(app.state.active_doc_id(), Some(id));
        assert_eq!(app.state.selection_range(), None);
        assert!(app.state.search_matches_in_active_doc().is_empty());
    }

    #[test]
    fn search_finds_unopened_vault_files_by_content_and_filename() {
        let root = std::env::temp_dir().join(format!("pl-app-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).unwrap();
        std::fs::write(root.join("notes/opened.md"), "alpha in opened").unwrap();
        std::fs::write(root.join("notes/Unopened Treasure.md"), "alpha in unopened").unwrap();

        let mut app = test_app();
        app.state.docs.clear();
        app.state.tabs.clear();
        app.state.active_tab = 0;
        app.state.active_doc_key = 0;
        app.state
            .set_file_tree(root.clone(), pl_vault::scan_tree(&root));
        app.state.open_path(Path::new("notes/opened.md"));
        assert_eq!(app.state.docs.len(), 1);
        let unopened_path = PathBuf::from("notes/Unopened Treasure.md");
        let mut focus = FocusState::default();

        press_ctrl(&mut app, "p", &mut focus);
        type_search(&mut app, "alpha", &mut focus);
        // Searching streams from disk; it must not load unopened files into AppState::docs.
        assert_eq!(app.state.docs.len(), 1);
        assert!(app.state.search.hits.iter().any(|result| {
            result.path == unopened_path && result.hit.kind == pl_core::SearchHitKind::Content
        }));

        app.state.search.set_query("Treasure");
        app.refresh_search();
        pump_search(&mut app);
        let filename_index = app
            .state
            .search
            .hits
            .iter()
            .position(|result| {
                result.path == unopened_path && result.hit.kind == pl_core::SearchHitKind::Filename
            })
            .expect("unopened file name should match");
        app.state.search.selected = filename_index;
        app.handle_key("Enter", None, &mut focus);

        assert_eq!(
            app.state.active_doc_path(),
            Some(root.join("notes/Unopened Treasure.md").as_path())
        );
        assert!(app.state.source_text().contains("alpha in unopened"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_without_open_doc_matches_every_vault_file() {
        let root =
            std::env::temp_dir().join(format!("pl-app-search-noopen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("first.md"), "needle in first").unwrap();
        std::fs::write(root.join("second.md"), "needle in second").unwrap();

        let mut app = test_app();
        app.state.docs.clear();
        app.state.tabs.clear();
        app.state.active_tab = 0;
        app.state.active_doc_key = 0;
        app.state.active_editor.lines = Vec::new().into();
        app.state
            .set_file_tree(root.clone(), pl_vault::scan_tree(&root));
        let mut focus = FocusState::default();

        press_ctrl(&mut app, "p", &mut focus);
        type_search(&mut app, "needle", &mut focus);

        let matching_paths: Vec<PathBuf> = app
            .state
            .search
            .hits
            .iter()
            .filter(|result| result.hit.kind == pl_core::SearchHitKind::Content)
            .map(|result| result.path.clone())
            .collect();
        assert!(matching_paths.contains(&PathBuf::from("first.md")));
        assert!(matching_paths.contains(&PathBuf::from("second.md")));
        assert!(app.state.docs.is_empty());
        assert!(app.state.search_matches_in_active_doc().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wheel_scrolls_search_results_by_full_rows() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        press_ctrl(&mut app, "p", &mut focus);
        type_search(&mut app, "e", &mut focus);
        let max = pl_ui::max_result_scroll(&app.state, pl_ui::dialog_rect(&app.state));
        assert!(max >= 144, "Need enough hits to verify the scroll step");

        app.event(
            Event::Wheel {
                x: 0,
                y: 0,
                delta: -1.0,
            },
            &mut focus,
            None,
            &mut rr_shell::ApproxMeasurer,
        );
        assert_eq!(app.state.search.scroll_y, 48);
        app.event(
            Event::Wheel {
                x: 0,
                y: 0,
                delta: -2.0,
            },
            &mut focus,
            None,
            &mut rr_shell::ApproxMeasurer,
        );
        assert_eq!(app.state.search.scroll_y, 48 + 96);
        app.event(
            Event::Wheel {
                x: 0,
                y: 0,
                delta: 1.0,
            },
            &mut focus,
            None,
            &mut rr_shell::ApproxMeasurer,
        );
        assert_eq!(app.state.search.scroll_y, 96);
    }

    #[test]
    fn ctrl_z_and_ctrl_y_undo_redo_app_edits() {
        let mut app = test_app();
        app.state
            .set_document_cursor(app.state.source_text().len(), false);
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);

        app.handle_key("!", Some("!"), &mut focus);
        app.handle_key("!", Some("!"), &mut focus);
        assert_eq!(app.state.active_editor.lines[0], "hello world!!");

        press_ctrl(&mut app, "z", &mut focus);
        assert_eq!(app.state.active_editor.lines[0], "hello world");
        press_ctrl(&mut app, "y", &mut focus);
        assert_eq!(app.state.active_editor.lines[0], "hello world!!");
    }

    #[test]
    fn ctrl_b_wraps_and_unwraps_markdown_selection() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["hello".to_owned()].into();
        app.state.select_document_range(0, 5);
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);

        press_ctrl(&mut app, "b", &mut focus);
        assert_eq!(app.state.active_editor.lines[0], "**hello**");
        press_ctrl(&mut app, "b", &mut focus);
        assert_eq!(app.state.active_editor.lines[0], "hello");
        press_ctrl(&mut app, "z", &mut focus);
        assert_eq!(app.state.active_editor.lines[0], "**hello**");
    }

    #[test]
    fn ctrl_b_near_multibyte_character_does_not_panic() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["€€€€".to_owned()].into();
        app.state.set_document_cursor(3, false);
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);

        press_ctrl(&mut app, "b", &mut focus);
        assert_eq!(app.state.active_editor.lines[0], "€****€€€");
        assert_eq!(app.state.selection_range(), Some((5, 5)));

        let mut app = test_app();
        app.state.active_editor.lines = vec!["**€€€€".to_owned()].into();
        app.state.set_document_cursor(2, false);
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);

        press_ctrl(&mut app, "b", &mut focus);
        assert_eq!(app.state.active_editor.lines[0], "******€€€€");
    }

    #[test]
    fn clipboard_shortcuts_copy_cut_and_paste() {
        let mut app = test_app();
        app.state.set_document_cursor(0, false);
        app.state.select_document_range(0, 5);
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);
        if !pl_clipboard::write_text("seed") {
            return;
        }

        press_ctrl(&mut app, "c", &mut focus);
        assert_eq!(pl_clipboard::read_text().as_deref(), Some("hello"));
        press_ctrl(&mut app, "x", &mut focus);
        assert_eq!(app.state.active_editor.lines[0], " world");
        app.state.set_document_cursor(0, false);
        press_ctrl(&mut app, "v", &mut focus);
        assert_eq!(app.state.active_editor.lines[0], "hello world");
    }

    #[test]
    fn settings_inputs_paste_from_clipboard() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        if !pl_clipboard::write_text("https://example.com/v1") {
            return;
        }

        app.open_settings(&mut focus);
        app.state.settings.focused_input = Some(SettingId::LlmBaseUrl);
        press_ctrl(&mut app, "v", &mut focus);
        assert_eq!(
            app.state
                .settings
                .text_field(SettingId::LlmBaseUrl)
                .unwrap()
                .text,
            "https://example.com/v1"
        );
        assert_eq!(
            app.state.settings.values.llm.base_url,
            "https://example.com/v1"
        );

        pl_clipboard::write_text("model");
        app.state.settings.focused_input = None;
        press_ctrl(&mut app, "v", &mut focus);
        assert_eq!(app.state.settings.query(), "model");
    }

    #[test]
    fn ctrl_home_end_and_word_navigation() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);
        press_ctrl(&mut app, "Home", &mut focus);
        assert_eq!(app.state.document_offset(), 0);
        press_ctrl(&mut app, "ArrowRight", &mut focus);
        assert_eq!(app.state.document_offset(), 6);
        press_ctrl(&mut app, "End", &mut focus);
        assert_eq!(app.state.document_offset(), 11);
        press_ctrl(&mut app, "ArrowLeft", &mut focus);
        assert_eq!(app.state.document_offset(), 6);
        press_ctrl(&mut app, "Backspace", &mut focus);
        assert_eq!(app.state.active_editor.lines[0], "world");
    }

    #[test]
    fn right_click_opens_menu_and_keeps_inner_selection() {
        let mut app = test_app();
        app.state.set_mode(ViewMode::Source);
        let (source, _) = pl_view::panes(&app.state);
        let text_x = pl_view::editor_text_rect(source).x + pl_theme::SOURCE_GUTTER_WIDTH;
        let baseline = source.y + pl_theme::SOURCE_TOP_PADDING;
        let point = (
            text_x + pl_ui::primitives::approx_text_width("hell", pl_theme::FONT_BODY) as i32 + 1,
            baseline - 4,
        );
        let design = pl_view::viewport_to_design(&app.state, point);
        app.state.select_document_range(0, 5);
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Right,
            },
            &mut focus,
            Some(ids::EDITOR),
            &mut measurer,
        );
        let menu = app.state.context_menu().unwrap();
        assert_eq!(menu.target, TextTarget::Source);
        assert_eq!(menu.anchor, design);
        assert_eq!(app.state.selection_range(), Some((0, 5)));
        assert!(focus.is_focused(ids::EDITOR));
    }

    #[test]
    fn right_click_outside_selection_moves_caret() {
        let mut app = test_app();
        app.state.set_mode(ViewMode::Source);
        let (source, _) = pl_view::panes(&app.state);
        let text_x = pl_view::editor_text_rect(source).x + pl_theme::SOURCE_GUTTER_WIDTH;
        let baseline = source.y + pl_theme::SOURCE_TOP_PADDING;
        let point = (
            text_x
                + pl_ui::primitives::approx_text_width("hello world", pl_theme::FONT_BODY) as i32,
            baseline - 4,
        );
        app.state.select_document_range(0, 5);
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Right,
            },
            &mut focus,
            Some(ids::EDITOR),
            &mut measurer,
        );
        assert_eq!(app.state.selection_range(), None);
        assert!(app.state.document_offset() >= 6);
    }

    #[test]
    fn context_menu_actions_apply_to_menu_target() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.state
            .open_context_menu(TextTarget::Chat, (10, 10), None);
        app.handle_click(
            Some(ids::CONTEXT_MENU_SELECT_ALL),
            &mut focus,
            &mut measurer,
        );
        assert_eq!(
            app.state.chat_selection_range(),
            Some((0, app.state.chat_input.text.len()))
        );
        assert!(app.state.context_menu().is_none());
        assert!(focus.is_focused(ids::CHAT_INPUT));

        app.state
            .open_context_menu(TextTarget::Source, (10, 10), None);
        app.event(
            Event::KeyDown {
                key: "Escape".to_owned(),
                text: None,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert!(app.state.context_menu().is_none());
    }

    #[test]
    fn context_menu_list_actions_convert_selected_lines() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        let cases = [
            (
                ids::CONTEXT_MENU_ORDERED_LIST,
                vec!["hello", "world"],
                vec!["1. hello", "2. world"],
            ),
            (
                ids::CONTEXT_MENU_UNORDERED_LIST,
                vec!["1. hello", "2. world"],
                vec!["- hello", "- world"],
            ),
            (
                ids::CONTEXT_MENU_TASK_LIST,
                vec!["- hello", "- world"],
                vec!["- [ ] hello", "- [ ] world"],
            ),
            (
                ids::CONTEXT_MENU_TASK_LIST,
                vec!["- [ ] hello", "- [ ] world"],
                vec!["hello", "world"],
            ),
            (
                ids::CONTEXT_MENU_ORDERED_LIST,
                vec!["alpha", "", "beta"],
                vec!["1. alpha", "", "2. beta"],
            ),
        ];
        for (id, initial, expected) in cases {
            app.state.active_editor.lines = initial
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
                .into();
            app.state.active_editor.doc_revision += 1;
            let len = app.state.source_text().len();
            app.state.select_document_range(0, len);
            app.state
                .open_context_menu(TextTarget::Source, (10, 10), None);

            app.handle_click(Some(id), &mut focus, &mut measurer);
            assert_eq!(app.state.active_editor.lines, expected);
            assert!(app.state.context_menu().is_none());
            assert!(focus.is_focused(ids::EDITOR));
        }
    }

    #[test]
    fn selection_toolbar_formats_current_selection() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["hello".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.select_document_range(0, 5);
        app.state
            .open_selection_toolbar(TextTarget::Source, (300, 200));
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::SELECTION_TOOL_BOLD), &mut focus, &mut measurer);
        assert_eq!(app.state.active_editor.lines[0], "**hello**");
        assert!(app.state.selection_toolbar().is_some());
        assert!(focus.is_focused(ids::EDITOR));
    }

    #[test]
    fn selection_toolbar_applies_common_inline_formats() {
        let cases = [
            (ids::SELECTION_TOOL_ITALIC, "*hello*"),
            (ids::SELECTION_TOOL_STRIKE, "~~hello~~"),
            (ids::SELECTION_TOOL_CODE, "`hello`"),
            (ids::SELECTION_TOOL_LINK, "[hello](Link Address)"),
        ];
        for (id, expected) in cases {
            let mut app = test_app();
            app.state.active_editor.lines = vec!["hello".to_owned()].into();
            app.state.active_editor.doc_revision += 1;
            app.state.select_document_range(0, 5);
            app.state
                .open_selection_toolbar(TextTarget::Source, (300, 200));
            let mut focus = FocusState::default();
            let mut measurer = rr_shell::ApproxMeasurer;

            app.handle_click(Some(id), &mut focus, &mut measurer);
            assert_eq!(app.state.active_editor.lines[0], expected);
        }
    }

    /// Inline span texts matching a style predicate, used to verify parsed Markdown formatting.
    fn styled_texts(
        doc: &pl_markdown::RenderDoc,
        predicate: impl Fn(&pl_markdown::SpanStyle) -> bool,
    ) -> Vec<String> {
        doc.blocks
            .iter()
            .filter_map(|block| match &block.content {
                pl_markdown::BlockContent::Inlines(spans) => Some(spans),
                _ => None,
            })
            .flatten()
            .filter(|span| predicate(&span.style))
            .map(|span| span.text.clone())
            .collect()
    }

    #[test]
    fn selection_toolbar_bolds_multiple_paragraphs_and_toggles_off() {
        let mut app = test_app();
        let source = "First paragraph.\n\nSecond paragraph.";
        app.state.active_editor.lines = vec![
            "First paragraph.".into(),
            String::new(),
            "Second paragraph.".into(),
        ]
        .into();
        app.state.active_editor.doc_revision += 1;
        app.state.select_document_range(0, source.len());
        app.state
            .open_selection_toolbar(TextTarget::Source, (300, 200));
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::SELECTION_TOOL_BOLD), &mut focus, &mut measurer);
        assert_eq!(
            app.state.source_text(),
            "**First paragraph.**\n\n**Second paragraph.**"
        );
        assert_eq!(
            styled_texts(&pl_markdown::parse(&app.state.source_text()), |style| {
                style.bold
            }),
            ["First paragraph.", "Second paragraph."]
        );

        app.handle_click(Some(ids::SELECTION_TOOL_BOLD), &mut focus, &mut measurer);
        assert_eq!(app.state.source_text(), source);
        assert!(
            styled_texts(&pl_markdown::parse(&app.state.source_text()), |style| {
                style.bold
            })
            .is_empty()
        );
    }

    #[test]
    fn bold_and_italic_shortcuts_format_multiple_list_items() {
        for (key, marker, bold, italic) in [("b", "**", true, false), ("i", "*", false, true)] {
            let mut app = test_app();
            let source = "- first\n- second\n- third";
            app.state.active_editor.lines =
                vec!["- first".into(), "- second".into(), "- third".into()].into();
            app.state.active_editor.doc_revision += 1;
            app.state.select_document_range(0, source.len());
            let mut focus = FocusState::default();
            focus.focus(ids::EDITOR);

            press_ctrl(&mut app, key, &mut focus);
            let expected = format!(
                "- {marker}first{marker}\n- {marker}second{marker}\n- {marker}third{marker}"
            );
            assert_eq!(app.state.source_text(), expected);
            let doc = pl_markdown::parse(&app.state.source_text());
            assert_eq!(
                styled_texts(&doc, |style| style.bold == bold && style.italic == italic),
                ["first", "second", "third"]
            );

            press_ctrl(&mut app, key, &mut focus);
            assert_eq!(app.state.source_text(), source);
        }
    }

    #[test]
    fn multiline_formatting_preserves_block_markers_and_unifies_mixed_lines() {
        let mut app = test_app();
        app.state.active_editor.lines =
            vec!["> quoted".into(), "1. ordered".into(), "- [ ] task".into()].into();
        app.state.active_editor.doc_revision += 1;
        app.state
            .select_document_range(0, app.state.source_text().len());
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);

        press_ctrl(&mut app, "b", &mut focus);
        assert_eq!(
            app.state.source_text(),
            "> **quoted**\n1. **ordered**\n- [ ] **task**"
        );
        assert_eq!(
            styled_texts(&pl_markdown::parse(&app.state.source_text()), |style| {
                style.bold
            }),
            ["quoted", "ordered", "task"]
        );

        let mut app = test_app();
        app.state.active_editor.lines = vec!["**already**".into(), "plain".into()].into();
        app.state.active_editor.doc_revision += 1;
        app.state
            .select_document_range(0, app.state.source_text().len());
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);

        press_ctrl(&mut app, "b", &mut focus);
        assert_eq!(app.state.source_text(), "**already**\n**plain**");
        press_ctrl(&mut app, "b", &mut focus);
        assert_eq!(app.state.source_text(), "already\nplain");
    }

    #[test]
    fn multiline_formatting_handles_partial_utf8_and_crlf_selections() {
        let mut app = test_app();
        let source = "abc def\n€€€ ghi";
        app.state.active_editor.lines = vec!["abc def".into(), "€€€ ghi".into()].into();
        app.state.active_editor.doc_revision += 1;
        app.state
            .select_document_range(4, source.find(" ghi").unwrap());
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);

        press_ctrl(&mut app, "b", &mut focus);
        assert_eq!(app.state.source_text(), "abc **def**\n**€€€** ghi");
        assert_eq!(
            styled_texts(&pl_markdown::parse(&app.state.source_text()), |style| {
                style.bold
            }),
            ["def", "€€€"]
        );

        let mut app = test_app();
        app.state.active_editor.lines = vec!["first\r".into(), "second".into()].into();
        app.state.active_editor.doc_revision += 1;
        let len = app.state.source_text().len();
        app.state.select_document_range(0, len);
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);

        press_ctrl(&mut app, "i", &mut focus);
        assert_eq!(app.state.source_text(), "*first*\r\n*second*");
        press_ctrl(&mut app, "i", &mut focus);
        assert_eq!(app.state.source_text(), "first\r\nsecond");
    }

    #[test]
    fn multiline_formatting_skips_fenced_code_blocks() {
        let mut app = test_app();
        let source = "Paragraph.\n\n```rust\nlet x = 1;\n```\n\nAfter.";
        app.state.active_editor.lines = vec![
            "Paragraph.".into(),
            String::new(),
            "```rust".into(),
            "let x = 1;".into(),
            "```".into(),
            String::new(),
            "After.".into(),
        ]
        .into();
        app.state.active_editor.doc_revision += 1;
        app.state.select_document_range(0, source.len());
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);

        press_ctrl(&mut app, "b", &mut focus);
        assert_eq!(
            app.state.source_text(),
            "**Paragraph.**\n\n```rust\nlet x = 1;\n```\n\n**After.**"
        );
        press_ctrl(&mut app, "b", &mut focus);
        assert_eq!(app.state.source_text(), source);
    }

    #[test]
    fn selection_toolbar_ignores_chat_and_dismisses_on_outside_click() {
        let mut app = test_app();
        app.state.chat_input.set_text("hi");
        app.state.select_chat_range(0, 2);
        app.state
            .refresh_selection_toolbar(TextTarget::Chat, (10, 10));
        assert!(app.state.selection_toolbar().is_none());

        app.state
            .open_selection_toolbar(TextTarget::Source, (10, 10));
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.event(
            Event::PointerDown {
                x: 3,
                y: 3,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert!(app.state.selection_toolbar().is_none());
    }

    #[test]
    fn left_click_outside_dismisses_context_menu() {
        let mut app = test_app();
        app.state
            .open_context_menu(TextTarget::Wysiwyg, (10, 10), None);
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.event(
            Event::PointerDown {
                x: 3,
                y: 3,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert!(app.state.context_menu().is_none());
    }

    #[test]
    fn tab_more_menu_switches_to_any_tab() {
        let mut app = test_app();
        app.state.pointer = (500, 20);
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::TAB_MORE), &mut focus, &mut measurer);
        assert!(app.state.tab_menu().is_some());

        app.handle_click(Some(ids::tab_menu(2)), &mut focus, &mut measurer);
        assert_eq!(app.state.active_tab, 2);
        assert!(app.state.tab_menu().is_none());
    }

    #[test]
    fn right_click_tab_opens_target_context_menu() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.state.pointer = (100, 20);
        app.handle_right_pointer_down(Some(ids::tab(1)), &mut focus, &mut measurer);
        assert_eq!(
            app.state.tab_context_menu().map(|menu| menu.tab_index),
            Some(1)
        );

        app.state.pointer = (140, 20);
        app.handle_right_pointer_down(Some(ids::tab_close(2)), &mut focus, &mut measurer);
        assert_eq!(
            app.state.tab_context_menu().map(|menu| menu.tab_index),
            Some(2)
        );
    }

    #[test]
    fn tab_context_menu_close_left_keeps_active_tab() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state.tabs = (0..4).map(|index| TabTarget::Doc(DocId(index))).collect();
        app.state.active_tab = 3;
        assert!(app.state.open_tab_context_menu((10, 20), 1));

        app.handle_click(
            Some(ids::TAB_CONTEXT_MENU_CLOSE_LEFT),
            &mut focus,
            &mut measurer,
        );

        assert_eq!(
            app.state.tabs,
            vec![
                TabTarget::Doc(DocId(1)),
                TabTarget::Doc(DocId(2)),
                TabTarget::Doc(DocId(3))
            ]
        );
        assert_eq!(app.state.active_tab, 2);
        assert!(app.state.tab_context_menu().is_none());
    }

    #[test]
    fn tab_context_menu_copies_relative_and_full_paths() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        if !pl_clipboard::write_text("seed") {
            return;
        }
        app.state.vault_root = PathBuf::from("vault");
        app.state.docs[0].path = Some(PathBuf::from("vault/notes/a.md"));
        app.state.tabs = vec![TabTarget::Doc(DocId(0)), TabTarget::Doc(DocId(1))];

        assert!(app.state.open_tab_context_menu((10, 20), 0));
        app.handle_click(
            Some(ids::TAB_CONTEXT_MENU_COPY_RELATIVE),
            &mut focus,
            &mut measurer,
        );
        assert_eq!(
            pl_clipboard::read_text().as_deref(),
            Some(Path::new("notes/a.md").to_str().unwrap())
        );

        assert!(app.state.open_tab_context_menu((10, 20), 0));
        app.handle_click(
            Some(ids::TAB_CONTEXT_MENU_COPY_PATH),
            &mut focus,
            &mut measurer,
        );
        assert_eq!(
            pl_clipboard::read_text().as_deref(),
            Some(Path::new("vault/notes/a.md").to_str().unwrap())
        );
    }

    #[test]
    fn tree_menu_rename_starts_inline_edit() {
        let mut app = test_app();
        app.state.set_file_tree(
            PathBuf::from("notes"),
            vec![pl_core::vault::FileNode {
                name: "daily".to_owned(),
                path: PathBuf::from("daily"),
                is_dir: true,
                children: Vec::new(),
            }],
        );
        assert!(app.state.open_tree_menu((10, 10), 0));
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::TREE_MENU_RENAME), &mut focus, &mut measurer);

        assert_eq!(
            app.state.tree_edit.as_ref().map(|edit| edit.target.clone()),
            Some(PathBuf::from("daily"))
        );
        assert!(app.state.tree_menu().is_none());
    }

    #[test]
    fn clicking_tree_edit_places_cursor() {
        let mut app = test_app();
        app.state.set_file_tree(
            PathBuf::from("notes"),
            vec![pl_core::vault::FileNode {
                name: "note.md".to_owned(),
                path: PathBuf::from("note.md"),
                is_dir: false,
                children: Vec::new(),
            }],
        );
        app.state.resize(1112, 647);
        app.state
            .begin_tree_edit(PathBuf::from("note.md"), "note.md".to_owned());
        let viewport = pl_view::sidebar_tree_rect(&app.state);
        let mut measurer = rr_shell::ApproxMeasurer;
        let x = (0..400)
            .find(|&x| {
                pl_ui::sidebar::tree_edit_cursor_at(&app.state, viewport, &mut measurer, x)
                    == Some(3)
            })
            .expect("Should find the x coordinate for the 3rd byte");
        app.state.pointer = (x, viewport.y + 14);
        let mut focus = FocusState::default();

        app.handle_click(Some(ids::TREE_EDIT), &mut focus, &mut measurer);

        let edit = app.state.tree_edit.as_ref().unwrap();
        assert!(edit.input.selection.is_none());
        assert_eq!(edit.input.cursor, 3);
    }

    #[test]
    fn vault_actions_create_refresh_collapse_and_close() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("pl-vault-actions-{unique}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let mut app = test_app();
        app.state.set_file_tree(root.clone(), Vec::new());
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        // New file: create the entry and enter rename mode.
        app.handle_click(Some(ids::VAULT_NEW_FILE), &mut focus, &mut measurer);
        assert_eq!(app.state.file_tree.len(), 1);
        assert!(!app.state.file_tree[0].is_dir);
        assert!(app.state.tree_edit.is_some());
        app.state.tree_edit = None;

        // New folder: the directory appears at the root and is expanded.
        app.handle_click(Some(ids::VAULT_NEW_FOLDER), &mut focus, &mut measurer);
        assert!(app.state.file_tree.iter().any(|node| node.is_dir));
        assert!(app.state.is_dir_expanded(&PathBuf::from("New Folder")));
        app.state.tree_edit = None;

        // Collapse: the root stays expanded and all subdirectories are folded.
        app.handle_click(Some(ids::VAULT_COLLAPSE), &mut focus, &mut measurer);
        assert!(app.state.is_tree_root_expanded());
        assert!(app.state.expanded_tree_dirs().is_empty());

        // Close folder: return to the empty state with no leaked document or editor state.
        app.handle_click(Some(ids::VAULT_CLOSE_FOLDER), &mut focus, &mut measurer);
        assert!(app.state.vault_root.as_os_str().is_empty());
        assert!(app.state.file_tree.is_empty());
        assert!(app.state.docs.is_empty());
        assert!(app.state.tabs.is_empty());
        assert!(app.state.editors.is_empty());
        assert!(app.state.recent_entries().is_empty());
        assert!(app.state.search.hits.is_empty());
        assert!(app.state.journals().is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tree_rename_updates_open_tab_title() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "pl-app-tree-rename-test-{}-{unique}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("old.md"), "# old").unwrap();
        let mut app = test_app();
        app.state.set_file_tree(
            root.clone(),
            vec![pl_core::vault::FileNode {
                name: "old.md".to_owned(),
                path: PathBuf::from("old.md"),
                is_dir: false,
                children: Vec::new(),
            }],
        );
        app.state.docs.clear();
        app.state.tabs.clear();
        app.state.active_doc_key = 0;
        app.state.active_tab = 0;
        app.state.open_path(Path::new("old.md"));
        app.state
            .begin_tree_edit(PathBuf::from("old.md"), "old.md".to_owned());
        if let Some(edit) = app.state.tree_edit.as_mut() {
            edit.input.set_text("new.md");
        }

        app.commit_tree_edit();

        assert_eq!(app.state.tabs, vec![TabTarget::Doc(app.state.docs[0].id)]);
        assert_eq!(app.state.docs[0].title, "new.md");
        assert_eq!(
            app.state.docs[0].path.as_deref(),
            Some(root.join("new.md").as_path())
        );
        assert!(root.join("new.md").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tree_menu_delete_trashes_selected_entry() {
        let root = std::env::temp_dir().join(format!(
            "pl-app-tree-menu-delete-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("note.md"), "# note").unwrap();
        let mut app = test_app();
        app.state.set_file_tree(
            root.clone(),
            vec![pl_core::vault::FileNode {
                name: "note.md".to_owned(),
                path: PathBuf::from("note.md"),
                is_dir: false,
                children: Vec::new(),
            }],
        );
        assert!(app.state.open_tree_menu((10, 10), 0));
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::TREE_MENU_DELETE), &mut focus, &mut measurer);

        assert!(!root.join("note.md").exists());
        assert!(root.join(".trash").join("note.md").exists());
        assert!(app.state.tree_menu().is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wysiwyg_enter_creates_a_new_paragraph() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["body".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_wysiwyg_cursor(app.state.source_text().len());
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        let mut measurer = rr_shell::ApproxMeasurer;
        let rect = pl_view::editor_text_rect(pl_view::panes(&app.state).1);

        let caret_baseline = |app: &PlumarkApp, measurer: &mut rr_shell::ApproxMeasurer| {
            let layout = app.layout_cache.get_or_layout(
                app.state.active_doc_key,
                app.state.active_editor.doc_revision,
                &app.state.source_text(),
                rect,
                &app.cache,
                measurer,
            );
            pl_view::wysiwyg::offset_to_point(&layout, app.state.active_editor.wysiwyg_cursor)
                .unwrap()
                .baseline
        };
        let before = caret_baseline(&app, &mut measurer);

        app.event(
            Event::KeyDown {
                key: "Enter".to_owned(),
                text: None,
            },
            &mut focus,
            None,
            &mut measurer,
        );

        assert_eq!(
            app.state.active_editor.lines,
            vec!["body".to_owned(), String::new(), String::new()]
        );
        assert!(caret_baseline(&app, &mut measurer) > before);
    }

    #[test]
    fn wysiwyg_hash_space_places_caret_at_heading_text_start() {
        let mut app = test_app();
        app.state.mode = pl_core::ViewMode::Wysiwyg;
        app.state.active_editor.lines = vec![String::new(), "Body".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_wysiwyg_cursor(0);
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        let mut measurer = rr_shell::ApproxMeasurer;
        for text in ["#", " "] {
            app.event(
                Event::KeyDown {
                    key: text.to_owned(),
                    text: Some(text.to_owned()),
                },
                &mut focus,
                None,
                &mut measurer,
            );
        }

        let rect = pl_view::editor_text_rect(pl_view::panes(&app.state).1);
        let layout = app.layout_cache.get_or_layout(
            app.state.active_doc_key,
            app.state.active_editor.doc_revision,
            &app.state.source_text(),
            rect,
            &app.cache,
            &mut measurer,
        );
        let caret =
            pl_view::wysiwyg::offset_to_point(&layout, app.state.active_editor.wysiwyg_cursor)
                .expect("caret after `# `");
        assert_eq!(caret.font_size, 30.0, "caret should use the heading height");
        assert_eq!(
            caret.x, rect.x,
            "caret should sit at the heading text start"
        );

        app.event(
            Event::KeyDown {
                key: "T".to_owned(),
                text: Some("T".to_owned()),
            },
            &mut focus,
            None,
            &mut measurer,
        );
        let layout = app.layout_cache.get_or_layout(
            app.state.active_doc_key,
            app.state.active_editor.doc_revision,
            &app.state.source_text(),
            rect,
            &app.cache,
            &mut measurer,
        );
        let text_start = pl_view::wysiwyg::offset_to_point(&layout, 2).expect("heading text start");
        assert_eq!(caret.x, text_start.x);
        assert_eq!(caret.baseline, text_start.baseline);
        assert_eq!(caret.font_size, text_start.font_size);
    }

    #[test]
    fn wysiwyg_shift_enter_mid_line_keeps_source_until_typing() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["bodyend".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_wysiwyg_cursor("body".len());
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.modifiers.shift = true;

        app.handle_key("Enter", None, &mut focus);

        assert_eq!(app.state.source_text(), "bodyend");
        assert_eq!(
            app.state.active_editor.pending_hard_break,
            Some("body".len())
        );
        assert_eq!(app.state.active_editor.wysiwyg_cursor, "body".len());

        app.state.modifiers.shift = false;
        app.handle_key("X", Some("X"), &mut focus);
        assert_eq!(
            app.state.active_editor.lines,
            vec!["body  ".to_owned(), "Xend".to_owned()]
        );
        assert_eq!(app.state.active_editor.pending_hard_break, None);
        assert_eq!(app.state.active_editor.wysiwyg_cursor, "body  \nX".len());
    }

    #[test]
    fn wysiwyg_shift_enter_at_line_end_keeps_source_until_typing() {
        let mut app = test_app();
        app.state.active_editor.lines =
            vec!["行1".to_owned(), String::new(), "行2".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_wysiwyg_cursor("行1".len());
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.modifiers.shift = true;
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_key("Enter", None, &mut focus);

        assert_eq!(app.state.source_text(), "行1\n\n行2");
        assert_eq!(
            app.state.active_editor.pending_hard_break,
            Some("行1".len())
        );
        let (_, pane) = pl_view::panes(&app.state);
        let text_rect = pl_view::editor_text_rect(pane);
        let source = app.state.source_text();
        let plain = app.layout_cache.get_or_layout(
            app.state.active_doc_key,
            app.state.active_editor.doc_revision,
            &source,
            text_rect,
            &app.cache,
            &mut measurer,
        );
        let pending = app.layout_cache.get_or_layout_with_images(
            app.state.active_doc_key,
            app.state.active_editor.doc_revision,
            &source,
            text_rect,
            &app.cache,
            &mut measurer,
            &[],
            app.state.settings.values.show_remote_images,
            app.state.active_editor.pending_hard_break,
        );
        let plain_caret =
            pl_view::wysiwyg::offset_to_point(&plain, "行1".len()).expect("plain caret");
        let pending_caret =
            pl_view::wysiwyg::offset_to_point(&pending, "行1".len()).expect("pending caret");
        let line_start = pl_view::wysiwyg::offset_to_point(&plain, 0).expect("line start");
        assert_eq!(pending_caret.x, line_start.x);
        assert_eq!(
            pending_caret.baseline - plain_caret.baseline,
            pl_theme::wysiwyg_paragraph_line_height()
        );

        app.state.modifiers.shift = false;
        app.handle_key("在", Some("在"), &mut focus);
        assert_eq!(app.state.source_text(), "行1  \n在\n\n行2");
        assert_eq!(app.state.active_editor.pending_hard_break, None);
        assert_eq!(
            app.state.active_editor.wysiwyg_cursor,
            app.state.byte_from_line_col(1, usize::MAX)
        );
    }

    #[test]
    fn wysiwyg_consecutive_shift_enter_keeps_adding_hard_break_lines() {
        let mut app = test_app();
        app.state.active_editor.lines =
            vec!["行1".to_owned(), String::new(), "行2".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_wysiwyg_cursor("行1".len());
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.modifiers.shift = true;
        let mut measurer = rr_shell::ApproxMeasurer;

        let mut caret_baseline = |app: &PlumarkApp| {
            let source = app.state.source_text();
            let (_, pane) = pl_view::panes(&app.state);
            let rect = pl_view::editor_text_rect(pane);
            let layout = app.layout_cache.get_or_layout_with_images(
                app.state.active_doc_key,
                app.state.active_editor.doc_revision,
                &source,
                rect,
                &app.cache,
                &mut measurer,
                &[],
                app.state.settings.values.show_remote_images,
                app.state.active_editor.pending_hard_break,
            );
            let offset = app.state.active_editor.wysiwyg_cursor;
            pl_view::wysiwyg::offset_to_point(&layout, offset)
                .expect("pending caret")
                .baseline
        };

        app.handle_key("Enter", None, &mut focus);
        let first = caret_baseline(&app);
        assert_eq!(app.state.source_text(), "行1\n\n行2");

        app.handle_key("Enter", None, &mut focus);
        let second = caret_baseline(&app);
        assert_eq!(app.state.source_text(), "行1  \n\n\n行2");
        assert_eq!(
            second - first,
            pl_theme::wysiwyg_paragraph_line_height(),
            "second Shift+Enter must move down one in-paragraph line"
        );

        app.handle_key("Enter", None, &mut focus);
        let third = caret_baseline(&app);
        assert_eq!(app.state.source_text(), "行1  \n  \n\n\n行2");
        assert_eq!(third - second, pl_theme::wysiwyg_paragraph_line_height());

        app.state.modifiers.shift = false;
        app.handle_key("X", Some("X"), &mut focus);
        assert_eq!(app.state.source_text(), "行1  \n  \n  \nX\n\n行2");
        assert_eq!(app.state.active_editor.pending_hard_break, None);
    }

    #[test]
    fn wysiwyg_enter_continues_ordered_list() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["1. first".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_wysiwyg_cursor(app.state.source_text().len());
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        let mut measurer = rr_shell::ApproxMeasurer;

        app.event(
            Event::KeyDown {
                key: "Enter".to_owned(),
                text: None,
            },
            &mut focus,
            None,
            &mut measurer,
        );

        assert_eq!(
            app.state.active_editor.lines,
            vec!["1. first".to_owned(), "2. ".to_owned()]
        );
    }

    #[test]
    fn full_list_exit_flow_via_events() {
        let mut app = test_app();
        app.state.active_editor.lines = vec![String::new()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_wysiwyg_cursor(0);
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        let mut measurer = rr_shell::ApproxMeasurer;

        // Typing `* list item`: go directly through the IME-commit source insertion path.
        for text in ["*", " ", "b", "a", "r"] {
            app.event(
                Event::KeyDown {
                    key: text.to_owned(),
                    text: Some(text.to_owned()),
                },
                &mut focus,
                None,
                &mut measurer,
            );
        }
        assert_eq!(app.state.source_text(), "* bar");

        // First Enter: the next line automatically becomes a list item.
        app.event(
            Event::KeyDown {
                key: "Enter".to_owned(),
                text: None,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert_eq!(
            app.state.active_editor.lines,
            vec!["* bar".to_owned(), "- ".to_owned()]
        );

        // Second Enter (empty list item): end the list and return to a normal paragraph.
        app.event(
            Event::KeyDown {
                key: "Enter".to_owned(),
                text: None,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert_eq!(
            app.state.active_editor.lines,
            vec!["* bar".to_owned(), String::new(), String::new()]
        );
        assert_eq!(
            app.state.active_editor.wysiwyg_cursor,
            app.state.source_text().len()
        );

        let rect = pl_view::editor_text_rect(pl_view::panes(&app.state).1);
        let layout = app.layout_cache.get_or_layout(
            app.state.active_doc_key,
            app.state.active_editor.doc_revision,
            &app.state.source_text(),
            rect,
            &app.cache,
            &mut measurer,
        );
        let caret =
            pl_view::wysiwyg::offset_to_point(&layout, app.state.active_editor.wysiwyg_cursor)
                .expect("caret anchor");
        let item_baseline = layout
            .spans
            .iter()
            .find(|span| span.text == "bar")
            .expect("list item text")
            .baseline;
        assert_eq!(
            caret.x, rect.x,
            "caret should sit at the new paragraph's left edge"
        );
        assert!(
            caret.baseline > item_baseline,
            "caret should sit on the new paragraph, not on the list item"
        );

        // Type text in the new paragraph.
        app.event(
            Event::KeyDown {
                key: "x".to_owned(),
                text: Some("x".to_owned()),
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert_eq!(
            app.state.active_editor.lines,
            vec!["* bar".to_owned(), String::new(), "x".to_owned()]
        );
    }

    #[test]
    fn enter_between_two_quote_paragraphs_keeps_caret_on_new_quote_line() {
        let mut app = test_app();
        app.state.active_editor.lines = vec![
            "> quote 1".to_owned(),
            String::new(),
            "> quote 2".to_owned(),
        ]
        .into();
        app.state.active_editor.doc_revision += 1;
        app.state
            .set_wysiwyg_cursor(app.state.active_editor.lines[0].len());
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        let mut measurer = rr_shell::ApproxMeasurer;
        app.event(
            Event::KeyDown {
                key: "Enter".to_owned(),
                text: None,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert_eq!(
            app.state.active_editor.lines,
            vec!["> quote 1", "> ", "", "> quote 2"]
        );

        let rect = pl_view::editor_text_rect(pl_view::panes(&app.state).1);
        let layout = app.layout_cache.get_or_layout(
            app.state.active_doc_key,
            app.state.active_editor.doc_revision,
            &app.state.source_text(),
            rect,
            &app.cache,
            &mut measurer,
        );
        let caret =
            pl_view::wysiwyg::offset_to_point(&layout, app.state.active_editor.wysiwyg_cursor)
                .unwrap();
        let following = pl_view::wysiwyg::offset_to_point(
            &layout,
            app.state.source_text().find("quote 2").unwrap(),
        )
        .unwrap();
        assert!(caret.baseline < following.baseline);
    }

    #[test]
    fn quote_enter_then_click_and_type_keeps_marker_after_insertion() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["> abc1".to_owned(), "> abc2".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_wysiwyg_cursor(6);
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        let mut measurer = rr_shell::ApproxMeasurer;
        app.event(
            Event::KeyDown {
                key: "Enter".to_owned(),
                text: None,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert_eq!(
            app.state.active_editor.lines,
            vec!["> abc1", "> ", "> abc2"]
        );

        let rect = pl_view::editor_text_rect(pl_view::panes(&app.state).1);
        let layout = app.layout_cache.get_or_layout(
            app.state.active_doc_key,
            app.state.active_editor.doc_revision,
            &app.state.source_text(),
            rect,
            &app.cache,
            &mut measurer,
        );
        let caret =
            pl_view::wysiwyg::offset_to_point(&layout, app.state.active_editor.wysiwyg_cursor)
                .unwrap();
        let hit = pl_view::wysiwyg::hit_to_offset(
            &layout,
            &app.state.source_text(),
            (caret.x, caret.baseline - 5),
        );
        assert_eq!(hit, Some(app.state.active_editor.wysiwyg_cursor));

        app.state.set_wysiwyg_cursor(hit.unwrap());
        app.event(
            Event::KeyDown {
                key: "x".to_owned(),
                text: Some("x".to_owned()),
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert_eq!(
            app.state.active_editor.lines,
            vec!["> abc1", "> x", "> abc2"]
        );
    }

    #[test]
    fn empty_list_item_enter_ends_list_even_with_stale_shift() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["* bar".to_owned(), "- ".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_wysiwyg_cursor(app.state.source_text().len());
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        let mut measurer = rr_shell::ApproxMeasurer;
        // A Shift state left over from IME or window events must not turn Enter on an empty list item into a hard line break.
        app.state.modifiers.shift = true;

        app.event(
            Event::KeyDown {
                key: "Enter".to_owned(),
                text: None,
            },
            &mut focus,
            None,
            &mut measurer,
        );

        assert_eq!(
            app.state.active_editor.lines,
            vec!["* bar".to_owned(), String::new(), String::new()]
        );
        let rect = pl_view::editor_text_rect(pl_view::panes(&app.state).1);
        let layout = app.layout_cache.get_or_layout(
            app.state.active_doc_key,
            app.state.active_editor.doc_revision,
            &app.state.source_text(),
            rect,
            &app.cache,
            &mut measurer,
        );
        let caret =
            pl_view::wysiwyg::offset_to_point(&layout, app.state.active_editor.wysiwyg_cursor)
                .expect("caret anchor");
        assert_eq!(caret.x, rect.x, "caret should be at the new paragraph");
    }

    #[test]
    fn empty_list_exit_with_following_line_places_caret_on_following_paragraph() {
        for (lines, expected_lines, expected_line) in [
            (vec!["* bar", "- ", "next"], vec!["* bar", "", "next"], 2),
            (
                vec!["* bar", "- ", "", "next"],
                vec!["* bar", "", "", "next"],
                2,
            ),
        ] {
            let mut app = test_app();
            app.state.active_editor.lines = lines
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
                .into();
            app.state.active_editor.doc_revision += 1;
            let marker_end = app.state.byte_from_line_col(1, usize::MAX);
            app.state.set_wysiwyg_cursor(marker_end);
            let mut focus = FocusState::default();
            focus.focus(ids::WYSIWYG_PANE);
            let mut measurer = rr_shell::ApproxMeasurer;

            app.event(
                Event::KeyDown {
                    key: "Enter".to_owned(),
                    text: None,
                },
                &mut focus,
                None,
                &mut measurer,
            );

            assert_eq!(
                app.state.active_editor.lines,
                expected_lines
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                app.state.active_editor.wysiwyg_cursor,
                app.state.byte_from_line_col(expected_line, 0)
            );

            let rect = pl_view::editor_text_rect(pl_view::panes(&app.state).1);
            let layout = app.layout_cache.get_or_layout(
                app.state.active_doc_key,
                app.state.active_editor.doc_revision,
                &app.state.source_text(),
                rect,
                &app.cache,
                &mut measurer,
            );
            let caret =
                pl_view::wysiwyg::offset_to_point(&layout, app.state.active_editor.wysiwyg_cursor)
                    .expect("caret anchor");
            assert_eq!(
                caret.x, rect.x,
                "caret should sit on the following paragraph, not the previous list item"
            );
        }
    }

    #[test]
    fn wysiwyg_typing_trailing_space_advances_caret() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["body".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_wysiwyg_cursor(app.state.source_text().len());
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        let mut measurer = rr_shell::ApproxMeasurer;
        let rect = pl_view::editor_text_rect(pl_view::panes(&app.state).1);

        let mut caret_x = |app: &PlumarkApp| {
            let layout = app.layout_cache.get_or_layout(
                app.state.active_doc_key,
                app.state.active_editor.doc_revision,
                &app.state.source_text(),
                rect,
                &app.cache,
                &mut measurer,
            );
            pl_view::wysiwyg::offset_to_point(&layout, app.state.active_editor.wysiwyg_cursor)
                .expect("caret anchor")
                .x
        };
        let before = caret_x(&app);
        app.handle_key(" ", Some(" "), &mut focus);
        let after = caret_x(&app);

        assert_eq!(app.state.source_text(), "body ");
        assert_eq!(app.state.active_editor.wysiwyg_cursor, "body ".len());
        assert!(after > before, "caret should advance past the typed space");
    }

    #[test]
    fn wysiwyg_enter_on_empty_list_item_ends_list_and_starts_paragraph() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["First item".to_owned(), "- ".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        app.state.set_wysiwyg_cursor(app.state.source_text().len());
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        let mut measurer = rr_shell::ApproxMeasurer;

        app.event(
            Event::KeyDown {
                key: "Enter".to_owned(),
                text: None,
            },
            &mut focus,
            None,
            &mut measurer,
        );

        assert_eq!(
            app.state.active_editor.lines,
            vec!["First item".to_owned(), String::new(), String::new()]
        );
        assert_eq!(
            app.state.active_editor.wysiwyg_cursor,
            app.state.source_text().len()
        );
        assert_eq!(app.state.active_editor.active_pane, EditorPane::Wysiwyg);

        let rect = pl_view::editor_text_rect(pl_view::panes(&app.state).1);
        let layout = app.layout_cache.get_or_layout(
            app.state.active_doc_key,
            app.state.active_editor.doc_revision,
            &app.state.source_text(),
            rect,
            &app.cache,
            &mut measurer,
        );
        let caret =
            pl_view::wysiwyg::offset_to_point(&layout, app.state.active_editor.wysiwyg_cursor)
                .expect("caret anchor");
        assert_eq!(
            caret.x, rect.x,
            "caret should sit at the new paragraph's left edge, not aligned with list text"
        );
    }

    #[test]
    fn clicking_details_toggle_collapses_and_expands() {
        let mut app = test_app();
        app.state.active_editor.lines = vec![
            "<details>".to_owned(),
            "  <summary>title</summary>".to_owned(),
            "  content".to_owned(),
            "</details>".to_owned(),
        ]
        .into();
        app.state.active_editor.doc_revision += 1;
        let start = app.state.source_text().find("<details>").unwrap();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        let before = app.state.active_editor.details_revision;

        app.handle_click(Some(ids::details_toggle(start)), &mut focus, &mut measurer);
        assert!(app.state.is_details_collapsed(start));
        assert_eq!(app.state.active_editor.details_revision, before + 1);

        app.handle_click(Some(ids::details_toggle(start)), &mut focus, &mut measurer);
        assert!(!app.state.is_details_collapsed(start));
        assert_eq!(app.state.active_editor.details_revision, before + 2);
    }

    #[test]
    fn code_language_selector_switches_fence_language() {
        let mut app = test_app();
        app.state.active_editor.lines = vec![
            "```rust".to_owned(),
            "fn main() {}".to_owned(),
            "```".to_owned(),
        ]
        .into();
        app.state.active_editor.doc_revision += 1;
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(
            Some(ids::code_language_toggle(0)),
            &mut focus,
            &mut measurer,
        );
        assert_eq!(
            app.state.code_language_menu().map(|menu| menu.block_start),
            Some(0)
        );

        app.set_code_language(0, "python");
        assert_eq!(app.state.active_editor.lines[0], "```python");
        assert!(app.state.code_language_menu().is_none());
        assert_eq!(app.state.active_editor.lines[1], "fn main() {}");
    }

    #[test]
    fn clicking_task_checkbox_toggles_marker() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["- [ ] task".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::task_checkbox(0)), &mut focus, &mut measurer);
        assert_eq!(app.state.active_editor.lines[0], "- [x] task");
        assert!(focus.is_focused(ids::WYSIWYG_PANE));

        app.handle_click(Some(ids::task_checkbox(0)), &mut focus, &mut measurer);
        assert_eq!(app.state.active_editor.lines[0], "- [ ] task");
    }

    #[test]
    fn clicking_star_task_checkbox_toggles_marker() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["* [ ] task".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::task_checkbox(0)), &mut focus, &mut measurer);
        assert_eq!(app.state.active_editor.lines[0], "* [x] task");

        app.handle_click(Some(ids::task_checkbox(0)), &mut focus, &mut measurer);
        assert_eq!(app.state.active_editor.lines[0], "* [ ] task");
    }

    fn temp_vault_app() -> (PlumarkApp, PathBuf) {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "plumark_app_journals_{}_{}",
            std::process::id(),
            unique
        ));
        let _ = std::fs::remove_dir_all(&root);
        let mut app = test_app();
        app.state
            .set_file_tree(root.clone(), pl_vault::scan_tree(&root));
        (app, root)
    }

    #[test]
    fn auto_save_debounces_document_edits() {
        let (mut app, root) = temp_vault_app();
        let path = root.join("note.md");
        std::fs::write(&path, "old").unwrap();
        let id = DocId::next();
        app.state.docs.push(mock::Doc {
            id,
            title: "note".to_owned(),
            content: "old".to_owned(),
            path: Some(path.clone()),
        });
        app.state.open_doc(id);
        app.state
            .set_document_cursor(app.state.source_text().len(), false);

        app.state.insert_text("A");
        app.track_auto_save();
        let first_deadline = app.auto_save_deadline.expect("edit schedules a save");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");

        app.state.insert_text("B");
        app.track_auto_save();
        assert!(app.auto_save_deadline.unwrap() >= first_deadline);
        app.tick(first_deadline - Duration::from_millis(1));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");

        app.tick(first_deadline + AUTO_SAVE_DELAY);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "oldAB");
        assert_eq!(app.auto_save_deadline, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn agent_poll_deadline_is_absolute_and_rearms() {
        let mut app = test_app();
        app.state.chat_input.set_text("question");
        assert!(app.submit_chat().is_some());
        let deadline = app.next_deadline().expect("submit schedules a poll");
        // The runner first compares now with next_deadline(), then uses a second value to set WaitUntil;
        // if the deadline were recomputed on every call, it would never expire.
        assert_eq!(app.next_deadline(), Some(deadline));

        // Use a fresh channel pair so results from the real thread's config error do not interfere with the timing assertions.
        let (tx, rx) = mpsc::channel();
        app.agent_tx = tx;
        app.agent_rx = rx;

        app.tick(deadline);
        let next = app.next_deadline().expect("pending task rearms the poll");
        assert!(next > deadline);
        assert_eq!(app.next_deadline(), Some(next));

        app.agent_tx
            .send(AgentEvent::Done(AgentResponse {
                text: "answer".to_owned(),
                tool_log: Vec::new(),
                wrote_files: false,
                written_paths: Vec::new(),
            }))
            .unwrap();
        assert!(app.tick(next));
        assert_eq!(app.next_deadline(), None);
        assert_eq!(app.state.chat_messages.last().unwrap().text, "answer");
    }

    #[test]
    fn auto_save_flush_writes_pending_edit_before_deadline() {
        let (mut app, root) = temp_vault_app();
        let path = root.join("flush.md");
        std::fs::write(&path, "A").unwrap();
        let id = DocId::next();
        app.state.docs.push(mock::Doc {
            id,
            title: "flush".to_owned(),
            content: "A".to_owned(),
            path: Some(path.clone()),
        });
        app.state.open_doc(id);
        app.state
            .set_document_cursor(app.state.source_text().len(), false);
        app.state.insert_text("B");
        app.track_auto_save();
        assert!(app.auto_save_deadline.is_some());

        app.flush();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "AB");
        assert_eq!(app.auto_save_deadline, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ctrl_s_writes_when_auto_save_disabled() {
        let (mut app, root) = temp_vault_app();
        let path = root.join("manual.md");
        std::fs::write(&path, "old").unwrap();
        let id = DocId::next();
        app.state.docs.push(mock::Doc {
            id,
            title: "manual.md".to_owned(),
            content: "old".to_owned(),
            path: Some(path.clone()),
        });
        app.state.open_doc(id);
        app.state.settings.values.auto_save = false;
        app.state
            .set_document_cursor(app.state.source_text().len(), false);
        app.state.insert_text("!");
        app.track_auto_save();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(app.auto_save_deadline, None);

        let mut focus = FocusState::default();
        press_ctrl(&mut app, "s", &mut focus);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old!");
        assert_eq!(app.state.active_doc().unwrap().content, "old!");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn session_state_aligns_tab_editors_with_persisted_tabs() {
        let mut app = test_app();
        let file_id = DocId::next();
        app.state.docs.push(mock::Doc {
            id: file_id,
            title: "disk.md".to_owned(),
            content: String::new(),
            path: Some(PathBuf::from("disk.md")),
        });
        app.state.tabs = vec![
            TabTarget::Doc(file_id),
            TabTarget::Doc(DocId(0)),
            TabTarget::Journals,
        ];
        app.state.active_tab = 1;
        app.state.active_editor_target = Some(TabTarget::Doc(DocId(0)));
        let session = session_state(&app.state);
        assert_eq!(session.tabs.len(), 2);
        assert_eq!(session.tab_editors.len(), session.tabs.len());
        assert_eq!(
            session.tabs[0],
            pl_config::SessionTab::Doc(PathBuf::from("disk.md"))
        );
        assert_eq!(session.tabs[1], pl_config::SessionTab::Journals);
    }

    #[test]
    fn sidebar_journals_opens_virtual_tab_and_creates_today_file() {
        let (mut app, root) = temp_vault_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::sidebar_doc(0)), &mut focus, &mut measurer);

        assert_eq!(app.state.active_tab_target(), Some(TabTarget::Journals));
        assert!(app.state.is_journals_active());
        assert!(focus.is_focused(ids::WYSIWYG_PANE));
        let date = pl_core::journals::today();
        let path = root.join(date.relative_dir()).join(date.file_name());
        assert!(path.exists());
        assert!(app
            .state
            .visible_tree_rows()
            .iter()
            .any(|row| row.name == "Journals"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn journals_open_on_startup_accept_typing_without_tab_switch() {
        let (mut app, root) = temp_vault_app();
        // Simulate session restore: Journals is already the active tab but has not yet been projected into the shared source.
        app.state.tabs.clear();
        app.state.active_tab = 0;
        app.state.open_journals();
        assert!(app.state.is_journals_active());
        assert_eq!(app.journal_day, None);
        app.prepare_journal_editing();

        let active = app.state.journals().unwrap().active;
        assert_eq!(app.journal_day, Some(active));
        assert_eq!(
            app.state.source_text(),
            app.state.journals().unwrap().days[active].body.text
        );

        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        focus.focus(ids::WYSIWYG_PANE);
        app.event(
            Event::KeyDown {
                key: "A".to_owned(),
                text: Some("A".to_owned()),
            },
            &mut focus,
            None,
            &mut measurer,
        );
        app.flush();
        let today = pl_core::journals::today();
        let path = root.join(today.relative_dir()).join(today.file_name());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "A");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn journal_typing_writes_to_the_active_date_file() {
        let (mut app, root) = temp_vault_app();
        let today = pl_core::journals::today();
        let older_date = today.add_days(-3);
        let older = root
            .join(older_date.relative_dir())
            .join(older_date.file_name());
        std::fs::create_dir_all(older.parent().unwrap()).unwrap();
        std::fs::write(&older, "old note\n").unwrap();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.handle_click(Some(ids::sidebar_doc(0)), &mut focus, &mut measurer);

        for value in ["H", "i", "!"] {
            app.event(
                Event::KeyDown {
                    key: value.to_owned(),
                    text: Some(value.to_owned()),
                },
                &mut focus,
                None,
                &mut measurer,
            );
        }
        let today_path = root.join(today.relative_dir()).join(today.file_name());
        app.flush();
        assert_eq!(std::fs::read_to_string(&today_path).unwrap(), "Hi!");

        let older_index = app
            .state
            .journals()
            .unwrap()
            .days
            .iter()
            .position(|day| day.date == older_date)
            .unwrap();
        app.state.journals_mut().unwrap().set_active(older_index);
        app.project_journal_day();
        app.event(
            Event::KeyDown {
                key: "X".to_owned(),
                text: Some("X".to_owned()),
            },
            &mut focus,
            None,
            &mut measurer,
        );
        app.flush();
        assert_eq!(std::fs::read_to_string(&older).unwrap(), "old note\nX");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn journal_task_checkbox_toggles_and_persists() {
        let (mut app, root) = temp_vault_app();
        let day_date = pl_core::journals::today().add_days(-3);
        let day_path = root
            .join(day_date.relative_dir())
            .join(day_date.file_name());
        std::fs::create_dir_all(day_path.parent().unwrap()).unwrap();
        std::fs::write(&day_path, "- [ ] task\n").unwrap();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.handle_click(Some(ids::sidebar_doc(0)), &mut focus, &mut measurer);

        let rect = pl_view::content_rect(&app.state);
        let layout = pl_view::journals::layout(
            &app.state,
            rect,
            &app.cache,
            &app.layout_cache,
            &mut measurer,
        );
        let section = layout
            .sections
            .iter()
            .find(|section| {
                app.state
                    .journals()
                    .and_then(|journals| journals.days.get(section.day_index))
                    .is_some_and(|day| day.body.text.contains("task"))
            })
            .expect("journal day with task");
        let checkbox = section.doc_layout.checkboxes[0];
        let point = (
            checkbox.rect.x + checkbox.rect.width / 2,
            checkbox.rect.y + checkbox.rect.height / 2,
        );

        for expected in ["- [x] task\n", "- [ ] task\n"] {
            app.event(
                Event::PointerDown {
                    x: point.0,
                    y: point.1,
                    button: rr_input::PointerButton::Left,
                },
                &mut focus,
                Some(ids::task_checkbox(checkbox.source)),
                &mut measurer,
            );
            app.flush();
            assert_eq!(std::fs::read_to_string(&day_path).unwrap(), expected);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn clicking_related_journal_entries_jump_to_that_date_section() {
        let (mut app, root) = temp_vault_app();
        let today = pl_core::journals::today();
        let future = today.add_days(3);
        let filler = (0..40)
            .map(|index| format!("filler {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        for (date, body) in [
            (today, format!("- [ ] today task\n{filler}\n")),
            (future, "- [ ] future task\n".to_owned()),
        ] {
            let path = root.join(date.relative_dir()).join(date.file_name());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("# {}\n{}", date.short_label(), body)).unwrap();
        }
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.handle_click(Some(ids::sidebar_doc(0)), &mut focus, &mut measurer);
        app.state.side_panel_page = SidePanelPage::Related;

        let info = app.state.current_doc_info();
        let future_index = info
            .tasks
            .iter()
            .position(|task| task.text == "future task")
            .expect("future task in related");
        let id = ids::related_detail_row(info.outline.len() + future_index);
        app.handle_click(Some(id), &mut focus, &mut measurer);

        let journals = app.state.journals().expect("journals loaded");
        assert_eq!(journals.active_day().expect("active day").date, future);
        assert!(journals.scroll_y > 0);
        assert_eq!(
            app.state.active_editor.wysiwyg_cursor,
            app.state
                .source_text()
                .find("- [ ] future task")
                .expect("task offset")
        );
        assert!(focus.is_focused(ids::WYSIWYG_PANE));

        let today_index = app
            .state
            .journals()
            .expect("journals loaded")
            .days
            .iter()
            .position(|day| day.date == today)
            .expect("today index");
        app.state
            .journals_mut()
            .expect("journals loaded")
            .set_active(today_index);
        app.state.journals_mut().expect("journals loaded").scroll_y = 0;
        app.project_journal_day();
        app.handle_click(Some(ids::related_detail_row(0)), &mut focus, &mut measurer);

        let journals = app.state.journals().expect("journals loaded");
        assert_eq!(journals.active_day().expect("active day").date, future);
        assert!(journals.scroll_y > 0);
        assert_eq!(app.state.active_editor.wysiwyg_cursor, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn clicking_calendar_related_task_switches_to_journals_date_section() {
        let (mut app, root) = temp_vault_app();
        let today = pl_core::journals::today();
        let selected = today.add_days(2);
        let filler = (0..40)
            .map(|index| format!("filler {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let path = root
            .join(selected.relative_dir())
            .join(selected.file_name());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            format!(
                "# {}\n- [ ] selected task\n{filler}\n",
                selected.short_label()
            ),
        )
        .unwrap();
        app.state.calendar.selected = pl_core::calendar::CalendarDate {
            year: selected.year,
            month: selected.month,
            day: selected.day,
        };
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.handle_click(Some(ids::sidebar_doc(1)), &mut focus, &mut measurer);
        app.state.side_panel_page = SidePanelPage::Related;
        assert!(app.state.current_doc_info().outline.is_empty());

        app.handle_click(Some(ids::related_detail_row(0)), &mut focus, &mut measurer);

        assert!(app.state.is_journals_active());
        let journals = app.state.journals().expect("journals loaded");
        assert_eq!(journals.active_day().expect("active day").date, selected);
        assert!(journals.scroll_y > 0);
        assert_eq!(app.state.active_editor.wysiwyg_cursor, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn virtual_journal_tab_does_not_overwrite_last_document() {
        let (mut app, root) = temp_vault_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state.active_editor.lines = vec!["draft".to_owned()].into();

        app.handle_click(Some(ids::sidebar_doc(0)), &mut focus, &mut measurer);
        app.handle_click(Some(ids::tab(0)), &mut focus, &mut measurer);

        assert_eq!(app.state.source_text(), "draft");
        assert!(!app.state.is_journals_active());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn link_in_source(source: &str) -> LinkInfo {
        pl_markdown::link_at(source, source.find("oldtext").unwrap() + 1).expect("link in source")
    }

    fn click_wysiwyg_at_offset(
        app: &mut PlumarkApp,
        offset: usize,
        focus: &mut FocusState,
        measurer: &mut dyn TextMeasurer,
    ) {
        let source = app.state.source_text();
        let (_, pane) = pl_view::panes(&app.state);
        let text_rect = pl_view::editor_text_rect(pane);
        let caret = {
            let layout = app.layout_cache.get_or_layout_with_images(
                app.state.active_doc_key,
                app.state.active_editor.doc_revision,
                &source,
                text_rect,
                &app.cache,
                measurer,
                &[],
                app.state.settings.values.show_remote_images,
                app.state.active_editor.pending_hard_break,
            );
            pl_view::wysiwyg::offset_to_point(&layout, offset).expect("link caret point")
        };
        let point = (caret.x, caret.baseline - 2);
        app.event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Left,
            },
            focus,
            Some(ids::WYSIWYG_PANE),
            measurer,
        );
        app.event(
            Event::PointerUp {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Left,
            },
            focus,
            Some(ids::WYSIWYG_PANE),
            measurer,
        );
    }

    #[test]
    fn clicking_link_text_places_caret_and_opens_toolbar() {
        let mut app = test_app();
        app.state.set_mode(ViewMode::Wysiwyg);
        app.state.active_editor.lines = vec!["[oldtext](https://example.com)".to_owned()].into();
        app.state.active_editor.doc_revision += 1;
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        let source = app.state.source_text();
        let (_, pane) = pl_view::panes(&app.state);
        let text_rect = pl_view::editor_text_rect(pane);
        let layout = app.layout_cache.get_or_layout_with_images(
            app.state.active_doc_key,
            app.state.active_editor.doc_revision,
            &source,
            text_rect,
            &app.cache,
            &mut measurer,
            &[],
            app.state.settings.values.show_remote_images,
            app.state.active_editor.pending_hard_break,
        );
        let caret = pl_view::wysiwyg::offset_to_point(&layout, source.find("oldtext").unwrap() + 3)
            .expect("link caret point");
        let point = (caret.x, caret.baseline - 2);

        app.event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::WYSIWYG_PANE),
            &mut measurer,
        );
        app.event(
            Event::PointerUp {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::WYSIWYG_PANE),
            &mut measurer,
        );

        let toolbar = app
            .state
            .link_toolbar()
            .expect("link toolbar after caret click");
        assert_eq!(toolbar.link.destination, "https://example.com");
        assert_eq!(&source[toolbar.link.label.clone()], "oldtext");
        assert!(app.state.active_editor.wysiwyg_cursor > toolbar.link.label.start);
        assert!(app.state.active_editor.wysiwyg_cursor <= toolbar.link.label.end);
    }

    #[test]
    fn clicking_reference_and_autolinks_opens_icon_toolbar() {
        let reference_source = "### 7.3 Reference links\n\nThis is a [Google][google-link].\n\nThis is another [GitHub][github-link].\n\n[google-link]: https://www.google.com\n[github-link]: https://github.com\n";
        let autolink_source = "### 7.2 Autolinks\n\nhttps://www.example.com\n\n<https://www.example.com>\n\n<user@example.com>\n";
        let cases = [
            (
                reference_source,
                "[Google]",
                1,
                "Google",
                "https://www.google.com",
            ),
            (
                reference_source,
                "[GitHub]",
                1,
                "GitHub",
                "https://github.com",
            ),
            (
                autolink_source,
                "https://www.example.com\n",
                0,
                "https://www.example.com",
                "https://www.example.com",
            ),
            (
                autolink_source,
                "<https://www.example.com>",
                1,
                "https://www.example.com",
                "https://www.example.com",
            ),
            (
                autolink_source,
                "<user@example.com>",
                1,
                "user@example.com",
                "mailto:user@example.com",
            ),
        ];

        for (source, needle, prefix, label, destination) in cases {
            let mut app = test_app();
            app.state.set_mode(ViewMode::Wysiwyg);
            app.state.active_editor.lines =
                source.lines().map(str::to_owned).collect::<Vec<_>>().into();
            app.state.active_editor.doc_revision += 1;
            let mut focus = FocusState::default();
            let mut measurer = rr_shell::ApproxMeasurer;
            let label_start = source.find(needle).expect("link needle") + prefix;
            click_wysiwyg_at_offset(&mut app, label_start + 2, &mut focus, &mut measurer);

            let toolbar = app
                .state
                .link_toolbar()
                .unwrap_or_else(|| panic!("link toolbar for {needle}"));
            assert_eq!(toolbar.link.destination, destination, "{needle}");
            assert_eq!(&source[toolbar.link.label.clone()], label, "{needle}");
            assert!(
                app.state.active_editor.wysiwyg_cursor > toolbar.link.label.start
                    && app.state.active_editor.wysiwyg_cursor <= toolbar.link.label.end,
                "caret should stay inside {label}"
            );
        }
    }

    #[test]
    fn link_toolbar_edit_saves_new_label_and_destination() {
        let mut app = test_app();
        app.state.active_editor.lines =
            vec!["See [oldtext](https://a.example) end".to_owned()].into();
        let link = link_in_source(&app.state.source_text());
        app.state.open_link_toolbar(link, (10, 10));
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::LINK_TOOLBAR_EDIT), &mut focus, &mut measurer);
        assert!(app.state.link_edit().is_some());
        let edit = app.state.link_edit_mut().expect("edit dialog");
        edit.label.select_all();
        edit.label.insert_text("newtext");
        edit.field = LinkEditField::Destination;
        edit.destination.select_all();
        edit.destination.insert_text("https://b.example");

        app.handle_link_dialog_key("Enter", None, &mut focus);
        assert_eq!(
            app.state.source_text(),
            "See [newtext](https://b.example) end"
        );
        assert!(app.state.link_edit().is_none());
    }

    #[test]
    fn link_toolbar_remove_keeps_link_text() {
        let mut app = test_app();
        app.state.active_editor.lines =
            vec!["See [oldtext](https://a.example) end".to_owned()].into();
        let link = link_in_source(&app.state.source_text());
        app.state.open_link_toolbar(link, (10, 10));
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.handle_click(Some(ids::LINK_TOOLBAR_REMOVE), &mut focus, &mut measurer);
        assert_eq!(app.state.source_text(), "See oldtext end");
        assert!(app.state.link_toolbar().is_none());
    }

    #[test]
    fn link_dialog_escape_keeps_source_unchanged() {
        let mut app = test_app();
        app.state.active_editor.lines = vec!["[oldtext](https://a.example)".to_owned()].into();
        let link = link_in_source(&app.state.source_text());
        app.state.open_link_edit(link, "oldtext".to_owned());
        let mut focus = FocusState::default();

        app.handle_link_dialog_key("Escape", None, &mut focus);
        assert!(app.state.link_edit().is_none());
        assert_eq!(app.state.source_text(), "[oldtext](https://a.example)");
    }

    #[test]
    fn emoji_picker_shortcut_inserts_shortcode_at_source_cursor() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);
        app.state.active_editor.cursor_col = "hello world".chars().count();
        app.state.modifiers.control = true;
        app.state.modifiers.shift = true;

        app.handle_key("e", Some("e"), &mut focus);
        assert!(app.state.emoji_picker.open);
        assert_eq!(app.state.emoji_picker.target, EmojiTarget::Source);

        app.state.modifiers.control = false;
        app.state.modifiers.shift = false;
        for character in "fire".chars() {
            let text = character.to_string();
            app.handle_key(&text, Some(&text), &mut focus);
        }
        assert_eq!(pl_emoji::search("fire")[0].shortcode, "fire");
        app.handle_key("Enter", None, &mut focus);

        assert!(!app.state.emoji_picker.open);
        assert_eq!(app.state.source_text(), "hello world:fire:");
        assert!(focus.is_focused(ids::EDITOR));
    }

    #[test]
    fn emoji_picker_click_inserts_shortcode_into_chat() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::CHAT_INPUT);
        app.open_emoji_picker(&mut focus);
        assert_eq!(app.state.emoji_picker.target, EmojiTarget::Chat);

        app.state.emoji_picker.insert_text("rocket");
        assert_eq!(pl_emoji::search("rocket")[0].shortcode, "rocket");
        app.handle_emoji_picker_click(
            Some(ids::emoji_item(0)),
            &mut focus,
            (0, 0),
            &mut rr_shell::ApproxMeasurer,
        );

        assert!(!app.state.emoji_picker.open);
        assert_eq!(app.state.chat_input.text, "hello world:rocket:");
        assert!(focus.is_focused(ids::CHAT_INPUT));
    }

    #[test]
    fn emoji_picker_escape_does_not_modify_document() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        app.open_emoji_picker(&mut focus);
        app.handle_emoji_key("Escape", None, &mut focus);

        assert!(!app.state.emoji_picker.open);
        assert_eq!(app.state.source_text(), "hello world");
    }

    #[test]
    fn convert_block_lines_strips_old_markers_and_applies_target() {
        let mut lines = vec!["> ## oldtitle".to_owned()];
        convert_block_lines(&mut lines, 0, 0, BlockConvertKind::Bullet);
        assert_eq!(lines, vec!["- oldtitle"]);

        let mut lines = vec!["- A".to_owned(), "- B".to_owned()];
        convert_block_lines(&mut lines, 0, 1, BlockConvertKind::Ordered);
        assert_eq!(lines, vec!["1. A", "2. B"]);

        let mut lines = vec![
            "```rust".to_owned(),
            "fn main() {}".to_owned(),
            "```".to_owned(),
        ];
        convert_block_lines(&mut lines, 0, 2, BlockConvertKind::Paragraph);
        assert_eq!(lines, vec!["fn main() {}"]);

        let mut lines = vec!["## title".to_owned()];
        convert_block_lines(&mut lines, 0, 0, BlockConvertKind::Code);
        assert_eq!(lines, vec!["```", "title", "```"]);
    }

    #[test]
    fn block_menu_duplicate_delete_and_add_below() {
        let mut focus = FocusState::default();

        let mut app = test_app();
        app.state.active_editor.lines = vec!["## title".to_owned(), "body".to_owned()].into();
        let end = app.state.source_text().find('\n').unwrap();
        app.state.open_block_menu((100, 100), 0, end);
        app.handle_block_menu_action(2, &mut focus);
        assert_eq!(
            app.state.active_editor.lines,
            vec!["## title", "## title", "body"]
        );

        let mut app = test_app();
        app.state.active_editor.lines = vec!["## title".to_owned(), "body".to_owned()].into();
        let end = app.state.source_text().find('\n').unwrap();
        app.state.open_block_menu((100, 100), 0, end);
        app.handle_block_menu_action(1, &mut focus);
        assert_eq!(app.state.active_editor.lines, vec!["body"]);

        let mut app = test_app();
        app.state.active_editor.lines = vec!["## title".to_owned(), "body".to_owned()].into();
        let end = app.state.source_text().find('\n').unwrap();
        app.state.open_block_menu((100, 100), 0, end);
        app.handle_block_menu_action(3, &mut focus);
        assert_eq!(app.state.active_editor.lines, vec!["## title", "", "body"]);
        assert!(focus.is_focused(ids::WYSIWYG_PANE));
    }

    #[test]
    fn block_menu_convert_toggles_submenu_then_rewrites_block() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        app.state.active_editor.lines = vec!["## title".to_owned(), "body".to_owned()].into();
        let end = app.state.source_text().find('\n').unwrap();
        app.state.open_block_menu((100, 100), 0, end);

        app.handle_block_menu_action(0, &mut focus);
        assert!(app.state.block_menu().unwrap().convert_open);
        assert_eq!(app.state.active_editor.lines, vec!["## title", "body"]);

        app.handle_block_convert_action(4, &mut focus);
        assert!(app.state.block_menu().is_none());
        assert_eq!(app.state.active_editor.lines, vec!["- title", "body"]);
    }

    #[test]
    fn block_drag_reorders_lines_and_supports_undo() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        app.state.active_editor.lines = vec!["A".to_owned(), "B".to_owned(), "C".to_owned()].into();
        app.move_block(0, 1, 3, &mut focus);
        assert_eq!(app.state.active_editor.lines, vec!["B", "C", "A"]);
        assert!(app.state.can_undo());
        assert!(app.state.undo());
        assert_eq!(app.state.active_editor.lines, vec!["A", "B", "C"]);
    }

    fn type_wysiwyg(app: &mut PlumarkApp, value: &str, focus: &mut FocusState) {
        for character in value.chars() {
            let key = character.to_string();
            app.handle_key(&key, Some(&key), focus);
        }
        app.state.refresh_slash_menu();
    }

    #[test]
    fn slash_at_line_start_opens_menu_and_filters() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.active_editor.lines = vec![String::new()].into();
        app.state.set_wysiwyg_cursor(0);

        type_wysiwyg(&mut app, "/h2", &mut focus);
        let menu = app.state.slash_menu().expect("slash menu open");
        assert_eq!(menu.slash_offset, 0);
        assert_eq!(menu.query, "h2");
        assert_eq!(menu.selected, 0);
        assert_eq!(pl_core::filter_slash_items(&menu.query), vec![2]);

        app.handle_key("Escape", None, &mut focus);
        assert!(app.state.slash_menu().is_none());
        assert_eq!(app.state.active_editor.lines, vec!["/h2"]);
    }

    #[test]
    fn slash_arrow_navigation_and_enter_insert_heading() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.active_editor.lines = vec![String::new()].into();
        app.state.set_wysiwyg_cursor(0);

        type_wysiwyg(&mut app, "/", &mut focus);
        app.handle_key("ArrowDown", None, &mut focus);
        app.handle_key("ArrowDown", None, &mut focus);
        assert_eq!(app.state.slash_menu().unwrap().selected, 2);
        app.handle_key("Enter", None, &mut focus);
        assert_eq!(app.state.active_editor.lines, vec!["## "]);
        assert_eq!(app.state.active_editor.wysiwyg_cursor, 3);
        assert!(app.state.slash_menu().is_none());
        assert!(focus.is_focused(ids::WYSIWYG_PANE));
    }

    #[test]
    fn slash_query_inserts_todo_and_code_blocks() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.active_editor.lines = vec![String::new()].into();
        app.state.set_wysiwyg_cursor(0);

        type_wysiwyg(&mut app, "/todo", &mut focus);
        app.handle_key("Enter", None, &mut focus);
        assert_eq!(app.state.active_editor.lines, vec!["- [ ] "]);
        assert_eq!(app.state.active_editor.wysiwyg_cursor, 6);

        // "/" right after a block marker converts that marker instead of stacking two.
        type_wysiwyg(&mut app, "/code", &mut focus);
        assert_eq!(app.state.slash_menu().unwrap().query, "code");
        app.handle_key("Enter", None, &mut focus);
        assert_eq!(app.state.source_text(), "```\n\n```");
        assert_eq!(app.state.active_editor.wysiwyg_cursor, "```\n".len());
    }

    #[test]
    fn slash_menu_closes_on_backspace_mid_line_and_space() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.active_editor.lines = vec!["Hello".to_owned()].into();
        app.state.set_wysiwyg_cursor(5);
        type_wysiwyg(&mut app, "/", &mut focus);
        assert!(app.state.slash_menu().is_none());
        assert_eq!(app.state.active_editor.lines, vec!["Hello/"]);

        app.state.active_editor.lines = vec![String::new()].into();
        app.state.set_wysiwyg_cursor(0);
        type_wysiwyg(&mut app, "/h1 ", &mut focus);
        assert!(app.state.slash_menu().is_none());
    }

    #[test]
    fn slash_menu_dismisses_when_slash_is_deleted() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.active_editor.lines = vec![String::new()].into();
        app.state.set_wysiwyg_cursor(0);
        type_wysiwyg(&mut app, "/h1", &mut focus);
        assert!(app.state.slash_menu().is_some());
        app.handle_key("Backspace", None, &mut focus);
        app.handle_key("Backspace", None, &mut focus);
        assert!(app.state.slash_menu().is_some());
        app.handle_key("Backspace", None, &mut focus);
        assert!(app.state.slash_menu().is_none());
        assert_eq!(app.state.active_editor.lines, vec![""]);
    }

    #[test]
    fn slash_menu_item_click_inserts_block() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.active_editor.lines = vec!["/".to_owned()].into();
        app.state.set_wysiwyg_cursor(1);
        app.state.open_slash_menu(0);
        app.state.refresh_slash_menu();
        app.state.slash_menu_anchor.set((300, 200));

        let mut measurer = rr_shell::ApproxMeasurer;
        let mut frame = Frame::new();
        let mut scratch = Frame::new();
        App::draw(&app, &mut frame, &mut scratch, &focus, &mut measurer, 1.0);
        let target = ids::slash_item(4); // Bulleted list
        let region = frame
            .hits
            .regions()
            .iter()
            .find(|region| region.id == target)
            .expect("slash item hit region");
        let point = (
            region.rect.x + region.rect.width / 2,
            region.rect.y + region.rect.height / 2,
        );
        assert_eq!(
            rr_input::hit_test(&frame.hits, point.0, point.1),
            Some(target)
        );

        app.dispatch_event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(target),
            &mut measurer,
        );
        assert_eq!(app.state.active_editor.lines, vec!["- "]);
        assert!(app.state.slash_menu().is_none());
    }

    #[test]
    fn slash_menu_wheel_scrolls_and_keyboard_auto_scrolls_selection() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.active_editor.lines = vec!["/".to_owned()].into();
        app.state.set_wysiwyg_cursor(1);
        app.state.open_slash_menu(0);
        app.state.refresh_slash_menu();
        let mut measurer = rr_shell::ApproxMeasurer;

        app.dispatch_event(
            Event::Wheel {
                x: 300,
                y: 200,
                delta: -3.0,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert!(app.state.slash_menu().unwrap().scroll_y > 0);
        assert_eq!(app.state.active_editor.lines, vec!["/"]);

        // Arrow navigation keeps the highlighted row within the scrolled viewport.
        app.state
            .scroll_slash_menu(-1000, pl_ui::slash_menu::max_scroll(&app.state));
        for _ in 0..8 {
            app.handle_key("ArrowDown", None, &mut focus);
            pl_ui::ensure_selected_visible(&mut app.state);
        }
        assert!(
            app.state.slash_menu().unwrap().scroll_y > 0,
            "selection: {:?}, scroll: {:?}, max: {}",
            app.state.slash_menu().map(|m| m.selected),
            app.state.slash_menu().map(|m| m.scroll_y),
            pl_ui::slash_menu::max_scroll(&app.state)
        );
    }

    #[test]
    fn slash_menu_wheel_step_moves_about_one_row() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.active_editor.lines = vec!["/".to_owned()].into();
        app.state.set_wysiwyg_cursor(1);
        app.state.open_slash_menu(0);
        app.state.refresh_slash_menu();
        let mut measurer = rr_shell::ApproxMeasurer;

        let delta = -1.0;
        app.dispatch_event(
            Event::Wheel {
                x: 300,
                y: 200,
                delta,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        let scroll = app.state.slash_menu().unwrap().scroll_y;
        assert_eq!(scroll, pl_ui::slash_menu::wheel_pixels(-delta));
        assert!(scroll >= pl_ui::slash_menu::ITEM_HEIGHT);
    }

    #[test]
    fn slash_menu_scrollbar_click_and_drag() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        app.state.active_editor.lines = vec!["/".to_owned()].into();
        app.state.set_wysiwyg_cursor(1);
        app.state.open_slash_menu(0);
        app.state.refresh_slash_menu();
        let mut measurer = rr_shell::ApproxMeasurer;
        let geometry = pl_ui::slash_menu::scrollbar_geometry(&app.state).unwrap();
        assert!(geometry.max_scroll > 0);

        // Click below the thumb to jump down, then drag further down.
        let y = geometry.thumb_y + geometry.thumb_height + 8;
        app.dispatch_event(
            Event::PointerDown {
                x: 300,
                y,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::SLASH_MENU_SCROLL),
            &mut measurer,
        );
        let jumped = app.state.slash_menu().unwrap().scroll_y;
        assert!(jumped > 0);
        assert_eq!(app.state.dragging_scroll(), Some(ScrollTarget::SlashMenu));
        assert_eq!(app.state.slash_menu().unwrap().query, "");

        app.dispatch_event(
            Event::PointerMove { x: 300, y: y + 16 },
            &mut focus,
            Some(ids::SLASH_MENU_SCROLL),
            &mut measurer,
        );
        assert!(app.state.slash_menu().unwrap().scroll_y > jumped);

        app.dispatch_event(
            Event::PointerUp {
                x: 300,
                y: y + 16,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::SLASH_MENU_SCROLL),
            &mut measurer,
        );
        assert_eq!(app.state.dragging_scroll(), None);
        assert!(app.state.slash_menu().is_some());
    }

    #[test]
    fn canvas_mode_draws_and_undo_via_toolbar() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state.set_mode(ViewMode::Canvas);
        assert_eq!(app.state.mode, ViewMode::Canvas);

        app.handle_click(Some(ids::canvas_tool(2)), &mut focus, &mut measurer);
        assert_eq!(app.state.canvas.tool, CanvasTool::Rect);

        let viewport = pl_view::canvas::canvas_viewport(&app.state);
        let start = (viewport.x + 100, viewport.y + 100);
        let end = (viewport.x + 200, viewport.y + 160);
        app.dispatch_event(
            Event::PointerDown {
                x: start.0,
                y: start.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        );
        assert!(app.state.canvas.drag.is_active());
        assert!(app.event(
            Event::PointerMove { x: end.0, y: end.1 },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        ));
        app.dispatch_event(
            Event::PointerUp {
                x: end.0,
                y: end.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        );
        assert_eq!(app.state.canvas.scene.elements.len(), 1);
        assert_eq!(app.state.canvas.selection.len(), 1);

        app.handle_click(Some(ids::CANVAS_UNDO), &mut focus, &mut measurer);
        assert!(app.state.canvas.scene.elements.is_empty());
        app.handle_click(Some(ids::CANVAS_REDO), &mut focus, &mut measurer);
        assert_eq!(app.state.canvas.scene.elements.len(), 1);

        let zoom = app.state.canvas.camera.zoom;
        app.dispatch_event(
            Event::Wheel {
                x: 0,
                y: 0,
                delta: 120.0,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert!(app.state.canvas.camera.zoom > zoom);
    }

    #[test]
    fn canvas_embeds_in_markdown_and_reopens() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state.set_mode(ViewMode::Canvas);
        let mut scene = pl_canvas::CanvasScene::new();
        scene.push(pl_canvas::CanvasElement::new(
            1,
            pl_canvas::ElementKind::Rect {
                x: 0.0,
                y: 0.0,
                w: 80.0,
                h: 40.0,
            },
            pl_canvas::ElementStyle::default(),
        ));
        assert!(app
            .state
            .canvas
            .load_json(&pl_canvas::to_json(&scene))
            .is_ok());

        app.handle_click(Some(ids::CANVAS_EMBED), &mut focus, &mut measurer);
        assert_eq!(app.state.mode, ViewMode::Wysiwyg);
        let source = app.state.source_text();
        assert!(source.contains("```canvas\n"));
        let doc = pl_markdown::parse(&source);
        assert!(doc.blocks.iter().any(|block| matches!(
            &block.content,
            BlockContent::Code { lang, .. } if lang.eq_ignore_ascii_case("canvas")
        )));

        app.open_embedded_canvas(0);
        assert_eq!(app.state.mode, ViewMode::Canvas);
        assert_eq!(app.state.canvas.scene.elements.len(), 1);
    }

    #[test]
    fn canvas_properties_card_applies_style_and_opacity_drag() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        let scroll_before = app.state.max_related_scroll();
        app.state.set_mode(ViewMode::Canvas);
        assert_eq!(app.state.side_panel_page, SidePanelPage::Related);
        assert!(app.state.max_related_scroll() >= scroll_before);

        app.state.canvas.set_tool(CanvasTool::Rect);
        app.dispatch_event(
            Event::PointerDown {
                x: 200,
                y: 200,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        );
        app.dispatch_event(
            Event::PointerMove { x: 280, y: 260 },
            &mut focus,
            None,
            &mut measurer,
        );
        app.dispatch_event(
            Event::PointerUp {
                x: 280,
                y: 260,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        let id = app.state.canvas.scene.elements[0].id;

        for hit in [
            ids::canvas_prop_stroke(1),
            ids::canvas_prop_fill(2),
            ids::canvas_prop_fill_style(1),
            ids::canvas_prop_width(2),
            ids::canvas_prop_dash(1),
            ids::canvas_prop_corner(1),
        ] {
            assert!(app.handle_canvas_property_click(hit, &mut focus));
        }
        let style = app.state.canvas.scene.get(id).unwrap().style;
        assert_eq!(style.stroke, pl_canvas::STROKE_PALETTE[1]);
        assert_eq!(style.fill, pl_canvas::FILL_PALETTE[2]);
        assert_eq!(style.fill_style, pl_canvas::FillStyle::CrossHatch);
        assert_eq!(style.stroke_style, pl_canvas::StrokeStyle::Dashed);
        assert!(style.roundness);
        assert_eq!(style.stroke_width, pl_canvas::WIDTH_PALETTE[2]);

        let list = pl_ui::chat::chat_list_rect(
            pl_ui::chat_panel_rect(&app.state),
            app.state.chat_input_height,
        );
        let track = pl_ui::canvas_properties::opacity_slider_rect(list, app.state.related_scroll_y);
        let target_x = track.x + track.width / 2;
        app.dispatch_event(
            Event::PointerDown {
                x: target_x,
                y: track.y + 8,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::CANVAS_PROP_OPACITY),
            &mut measurer,
        );
        assert!(app.state.canvas.opacity_drag);
        assert!((app.state.canvas.style.opacity as i32 - 50).abs() <= 3);
        app.dispatch_event(
            Event::PointerMove {
                x: track.right(),
                y: track.y + 8,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert_eq!(app.state.canvas.style.opacity, 100);
        app.dispatch_event(
            Event::PointerUp {
                x: track.right(),
                y: track.y + 8,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            None,
            &mut measurer,
        );
        assert!(!app.state.canvas.opacity_drag);
        assert_eq!(app.state.canvas.scene.get(id).unwrap().style.opacity, 100);
    }

    #[test]
    fn canvas_property_card_layers_actions_and_link_editing() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state.set_mode(ViewMode::Canvas);
        for id in [1, 2] {
            let kind = pl_canvas::ElementKind::Rect {
                x: id as f64 * 100.0,
                y: 0.0,
                w: 80.0,
                h: 40.0,
            };
            app.state.canvas.scene.push(pl_canvas::CanvasElement::new(
                id,
                kind,
                pl_canvas::ElementStyle::default(),
            ));
        }
        app.state.canvas.selection = vec![1];

        app.handle_click(Some(ids::CANVAS_PROP_FORWARD), &mut focus, &mut measurer);
        assert_eq!(app.state.canvas.scene.elements[1].id, 1);
        app.handle_click(Some(ids::CANVAS_PROP_BACKWARD), &mut focus, &mut measurer);
        assert_eq!(app.state.canvas.scene.elements[0].id, 1);

        app.handle_click(
            Some(ids::CANVAS_PROP_ACTION_DUPLICATE),
            &mut focus,
            &mut measurer,
        );
        assert_eq!(app.state.canvas.scene.elements.len(), 3);
        app.handle_click(
            Some(ids::CANVAS_PROP_ACTION_DELETE),
            &mut focus,
            &mut measurer,
        );
        assert_eq!(app.state.canvas.scene.elements.len(), 2);

        app.state.canvas.selection = vec![1];
        app.handle_click(
            Some(ids::CANVAS_PROP_ACTION_LINK),
            &mut focus,
            &mut measurer,
        );
        assert!(app.state.canvas.link_editor().is_some());
        assert!(focus.is_focused(ids::CANVAS_PANE));
        for ch in "a.com".chars() {
            let key = ch.to_string();
            app.dispatch_event(
                Event::KeyDown {
                    key: key.clone(),
                    text: Some(key),
                },
                &mut focus,
                Some(ids::CANVAS_PANE),
                &mut measurer,
            );
        }
        app.dispatch_event(
            Event::KeyDown {
                key: "Enter".to_owned(),
                text: None,
            },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        );
        assert!(app.state.canvas.link_editor().is_none());
        assert_eq!(
            app.state.canvas.scene.get(1).unwrap().link.as_deref(),
            Some("a.com")
        );
    }

    fn canvas_context_menu_point(app: &PlumarkApp) -> (i32, i32) {
        let viewport = pl_view::canvas::canvas_viewport(&app.state);
        (viewport.x + 120, viewport.y + 160)
    }

    fn seed_canvas_rect(app: &mut PlumarkApp, id: u64) {
        app.state.canvas.scene.push(pl_canvas::CanvasElement::new(
            id,
            pl_canvas::ElementKind::Rect {
                x: 0.0,
                y: 0.0,
                w: 80.0,
                h: 40.0,
            },
            pl_canvas::ElementStyle::default(),
        ));
        app.state.canvas.revision += 1;
    }

    #[test]
    fn right_click_blank_canvas_opens_menu_and_left_click_outside_dismisses() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state.set_mode(ViewMode::Canvas);
        seed_canvas_rect(&mut app, 1);
        app.state.canvas.selection = vec![1];
        let point = canvas_context_menu_point(&app);
        app.dispatch_event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Right,
            },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        );
        let menu = app.state.canvas_context_menu().expect("canvas menu opens");
        assert_eq!(menu.anchor, point);
        assert!(!app.state.canvas.drag.is_active());
        assert_eq!(app.state.canvas.selection, vec![1]);

        app.dispatch_event(
            Event::PointerDown {
                x: point.0 + 40,
                y: point.1 + 40,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        );
        assert!(app.state.canvas_context_menu().is_none());
        assert_eq!(app.state.canvas.selection, vec![1]);
        assert!(!app.state.canvas.drag.is_active());
    }

    #[test]
    fn canvas_context_menu_toggles_grid_snap_and_selects_all() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state.set_mode(ViewMode::Canvas);
        seed_canvas_rect(&mut app, 1);
        seed_canvas_rect(&mut app, 2);
        app.state.canvas.selection.clear();
        let point = canvas_context_menu_point(&app);

        for (id, check) in [
            (ids::CANVAS_MENU_SHOW_GRID, 0),
            (ids::CANVAS_MENU_SNAP, 1),
            (ids::CANVAS_MENU_SELECT_ALL, 2),
        ] {
            app.dispatch_event(
                Event::PointerDown {
                    x: point.0,
                    y: point.1,
                    button: rr_input::PointerButton::Right,
                },
                &mut focus,
                Some(ids::CANVAS_PANE),
                &mut measurer,
            );
            app.dispatch_event(
                Event::PointerDown {
                    x: point.0,
                    y: point.1,
                    button: rr_input::PointerButton::Left,
                },
                &mut focus,
                Some(id),
                &mut measurer,
            );
            assert!(app.state.canvas_context_menu().is_none());
            match check {
                0 => assert!(!app.state.canvas.show_grid),
                1 => assert!(!app.state.canvas.snap_to_objects),
                2 => assert_eq!(app.state.canvas.selection.len(), 2),
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn canvas_context_menu_closes_on_escape_and_wheel() {
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state.set_mode(ViewMode::Canvas);
        let point = canvas_context_menu_point(&app);
        for _ in 0..2 {
            app.dispatch_event(
                Event::PointerDown {
                    x: point.0,
                    y: point.1,
                    button: rr_input::PointerButton::Right,
                },
                &mut focus,
                Some(ids::CANVAS_PANE),
                &mut measurer,
            );
            assert!(app.state.canvas_context_menu().is_some());
        }
        app.dispatch_event(
            Event::KeyDown {
                key: "Escape".to_owned(),
                text: None,
            },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        );
        assert!(app.state.canvas_context_menu().is_none());

        app.dispatch_event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Right,
            },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        );
        app.dispatch_event(
            Event::Wheel {
                x: point.0,
                y: point.1,
                delta: 120.0,
            },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        );
        assert!(app.state.canvas_context_menu().is_none());
    }

    #[test]
    fn canvas_context_menu_copies_svg_png_and_pastes_text() {
        if !pl_clipboard::write_text("seed") {
            return;
        }
        let mut app = test_app();
        let mut focus = FocusState::default();
        let mut measurer = rr_shell::ApproxMeasurer;
        app.state.set_mode(ViewMode::Canvas);
        seed_canvas_rect(&mut app, 1);
        let point = canvas_context_menu_point(&app);

        app.dispatch_event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Right,
            },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        );
        app.dispatch_event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::CANVAS_MENU_COPY_SVG),
            &mut measurer,
        );
        let svg = pl_clipboard::read_text().unwrap_or_default();
        assert!(svg.contains("<svg") && svg.contains("<rect"));

        assert!(app.copy_canvas_as_png());
        let image = pl_clipboard::read_image().expect("PNG lands on clipboard");
        assert!(image.width > 0 && image.height > 0);

        assert!(pl_clipboard::write_text("Pasted note"));
        app.dispatch_event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Right,
            },
            &mut focus,
            Some(ids::CANVAS_PANE),
            &mut measurer,
        );
        app.dispatch_event(
            Event::PointerDown {
                x: point.0,
                y: point.1,
                button: rr_input::PointerButton::Left,
            },
            &mut focus,
            Some(ids::CANVAS_MENU_PASTE),
            &mut measurer,
        );
        assert!(app.state.canvas.scene.elements.iter().any(|element| {
            matches!(&element.kind, pl_canvas::ElementKind::Text { text, .. } if text == "Pasted note")
        }));
    }
}
