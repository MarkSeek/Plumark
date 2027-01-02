//! pl-view — Main view view::draw: block rendering, layout, and hit-region registration
//!
//! The center column draws in three modes — source, split, and WYSIWYG — with layout and input coordinates both expressed in viewport logical pixels.

pub mod calendar;
pub mod canvas;
pub mod document;
pub mod journals;
pub mod source_editor;
pub mod wysiwyg;

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use pl_core::calendar::CalendarDate;
use pl_core::{ids, AppState, EditorPane, ScrollTarget, ViewMode, PANEL_INSET};
use pl_markdown::MarkdownCache;
use pl_ui::primitives::{approx_text_width, dot, outlined_panel};
use pl_ui::{draw_chat_panel_with_markdown, draw_sidebar, draw_tab_bar};
use rr_core::RectI;
use rr_frame::{scale_commands, DrawCommand, Frame};
use rr_image::RgbaImage;
use rr_input::FocusState;
use rr_text::TextMeasurer;
use rr_widget::{caret_bounds, place_popup, PopupPlacement};

/// Width of the splitter hit region used for dragging. It sits inside the center panel so it does not consume the left column or the gap between columns.
const SPLITTER_HIT_WIDTH: i32 = 4;

/// Font-size scale for read-only Markdown in chat relative to the editing area.
const CHAT_MARKDOWN_FONT_SCALE: f32 = 0.8;

/// Global download timeout for remote images.
const REMOTE_IMAGE_TIMEOUT_SECS: u64 = 10;
/// Maximum response body size for remote images; ureq defaults to 10 MB, relaxed here to 16 MB.
const MAX_REMOTE_IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// Image cache keys: normalized paths for local files, URLs with the fragment removed for remote images.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ImageKey {
    Path(PathBuf),
    Url(String),
}

#[derive(Debug, Clone)]
enum ImageEntry {
    Loading,
    Ready(Arc<RgbaImage>),
    Failed,
}

static IMAGE_CACHE: OnceLock<Mutex<HashMap<ImageKey, ImageEntry>>> = OnceLock::new();

type RedrawCallback = Arc<dyn Fn() + Send + Sync + 'static>;
static REDRAW_CALLBACK: OnceLock<Mutex<Option<RedrawCallback>>> = OnceLock::new();

fn image_cache() -> &'static Mutex<HashMap<ImageKey, ImageEntry>> {
    IMAGE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Register a repaint callback to run when a background task completes; calling again replaces the previous callback.
pub fn set_redraw_callback<F>(callback: F)
where
    F: Fn() + Send + Sync + 'static,
{
    if let Ok(mut slot) = REDRAW_CALLBACK.get_or_init(|| Mutex::new(None)).lock() {
        *slot = Some(Arc::new(callback));
    }
}

/// Wake the event loop to request a repaint when a background task completes.
pub fn request_redraw() {
    let callback = REDRAW_CALLBACK
        .get()
        .and_then(|slot| slot.lock().ok())
        .and_then(|slot| slot.clone());
    if let Some(callback) = callback {
        callback();
    }
}

/// Resolution order for relative Markdown image paths: current document directory, vault root, working directory.
pub(crate) fn image_dirs(state: &AppState) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(parent) = state.active_doc_path().and_then(|path| path.parent()) {
        dirs.push(parent.to_path_buf());
    }
    if !state.vault_root.as_os_str().is_empty() {
        dirs.push(state.vault_root.clone());
    }
    if let Ok(current) = std::env::current_dir() {
        dirs.push(current);
    }
    dirs.dedup();
    dirs
}

/// Convert a Markdown image target into a local path or a remote URL cache key.
pub(crate) fn image_key(dest: &str, dirs: &[PathBuf], allow_remote: bool) -> Option<ImageKey> {
    let dest = dest.trim();
    let lower = dest.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        if !allow_remote {
            return None;
        }
        let url = normalize_remote_url(dest);
        return (!url.is_empty()).then(|| ImageKey::Url(url));
    }
    if lower.starts_with("data:") || lower.starts_with("mailto:") {
        return None;
    }
    let path = resolve_image(dest, dirs)?;
    Some(ImageKey::Path(path))
}

/// Resolve the local path in a Markdown image target; return `None` for files that cannot be read.
pub(crate) fn resolve_image(dest: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    if is_remote_dest(dest) {
        return None;
    }
    let dest = dest.trim_start_matches('<').trim_end_matches('>');
    let decoded = decode_percent(dest);
    if decoded.is_empty() {
        return None;
    }
    let path = PathBuf::from(decoded);
    if path.is_absolute() {
        return path.is_file().then_some(path);
    }
    dirs.iter()
        .map(|base| base.join(&path))
        .find(|candidate| candidate.is_file())
}

fn is_remote_dest(dest: &str) -> bool {
    let lower = dest.trim().to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || lower.starts_with("mailto:")
}

/// URL fragments do not take part in resource fetching; removing them avoids downloading the same image twice because of different anchors.
fn normalize_remote_url(value: &str) -> String {
    let value = value.trim().trim_start_matches('<').trim_end_matches('>');
    let end = value.find('#').unwrap_or(value.len());
    value[..end].to_owned()
}

/// Get an image bitmap; on the first call for a remote image, start a background download and return `None`.
pub(crate) fn cached_image_key(key: &ImageKey) -> Option<Arc<RgbaImage>> {
    match key {
        ImageKey::Path(path) => {
            if let Some(image) = image_cache()
                .lock()
                .ok()?
                .get(key)
                .and_then(|entry| match entry {
                    ImageEntry::Ready(image) => Some(image.clone()),
                    _ => None,
                })
            {
                return Some(image);
            }
            let loaded = std::fs::read(path)
                .ok()
                .and_then(|bytes| decode_image_bytes(&bytes, None));
            let entry = loaded
                .clone()
                .map(ImageEntry::Ready)
                .unwrap_or(ImageEntry::Failed);
            if let Ok(mut cache) = image_cache().lock() {
                cache.insert(key.clone(), entry);
            }
            loaded
        }
        ImageKey::Url(_) => {
            let should_start = match image_cache().lock().ok()?.get(key) {
                Some(ImageEntry::Ready(image)) => return Some(image.clone()),
                Some(_) => false,
                None => true,
            };
            if !should_start {
                return None;
            }
            let download_key = key.clone();
            let url = match key {
                ImageKey::Url(url) => url.clone(),
                ImageKey::Path(_) => unreachable!(),
            };
            if let Ok(mut cache) = image_cache().lock() {
                cache.insert(download_key.clone(), ImageEntry::Loading);
            }
            std::thread::spawn(move || {
                let entry = fetch_remote_image(&url)
                    .map(ImageEntry::Ready)
                    .unwrap_or(ImageEntry::Failed);
                if let Ok(mut cache) = image_cache().lock() {
                    cache.insert(download_key, entry);
                }
                request_redraw();
            });
            None
        }
    }
}

/// Download and decode a remote image in the background. It is read into memory only and never written to a disk cache.
fn fetch_remote_image(url: &str) -> Option<Arc<RgbaImage>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(
            REMOTE_IMAGE_TIMEOUT_SECS,
        )))
        .build()
        .into();
    let mut response = agent.get(url).call().ok()?;
    let mime = response.body_mut().mime_type().map(str::to_owned);
    let bytes = response.body_mut().read_to_vec().ok()?;
    if bytes.is_empty() || bytes.len() > MAX_REMOTE_IMAGE_BYTES {
        return None;
    }
    decode_image_bytes(&bytes, mime.as_deref())
}

/// PNG/JPEG are decoded by `rr-image`; SVG is rasterized with `resvg`.
fn decode_image_bytes(bytes: &[u8], mime: Option<&str>) -> Option<Arc<RgbaImage>> {
    if matches!(mime, Some(value) if value.eq_ignore_ascii_case("image/svg+xml"))
        || looks_like_svg(bytes)
    {
        return pl_ui::icons::decode_svg(bytes).ok();
    }
    rr_image::decode(bytes).ok().map(Arc::new)
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let prefix = &bytes[..bytes.len().min(256)];
    let text = String::from_utf8_lossy(prefix)
        .trim_start()
        .to_ascii_lowercase();
    text.starts_with("<svg") || (text.starts_with("<?xml") && text.contains("<svg"))
}

/// Discard decoded caches when an image file changes or the document switches, for example when pasting a new image.
pub fn clear_image_cache() {
    if let Ok(mut cache) = image_cache().lock() {
        cache.clear();
    }
}

/// Save a clipboard image under `Assets/YYYY-MM-DD/` in the working directory and return a slash-separated path suitable for Markdown.
pub fn save_pasted_image(width: u32, height: u32, rgba: &[u8]) -> Option<String> {
    let copied = rr_image::encode_png(width, height, rgba).ok()?;
    let relative = pasted_relative_path(SystemTime::now());
    let target = std::env::current_dir().ok()?.join(&relative);
    std::fs::create_dir_all(target.parent()?).ok()?;
    std::fs::write(&target, copied).ok()?;
    clear_image_cache();
    Some(relative.to_string_lossy().replace('\\', "/"))
}

/// Date directories and file names depend only on the timestamp, which makes testing and diagnosing duplicate pastes easier.
fn pasted_relative_path(now: SystemTime) -> PathBuf {
    let duration = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let date = CalendarDate::from_days_since_epoch((duration.as_secs() / 86_400) as i64);
    let folder = format!("{:04}-{:02}-{:02}", date.year, date.month, date.day);
    let compact = format!("{:04}{:02}{:02}", date.year, date.month, date.day);
    let name = format!("paste-{compact}-{}.png", duration.as_nanos());
    PathBuf::from("Assets").join(folder).join(name)
}

/// Decode only `%XX` and do not treat `+` as a space; a plus sign is a valid character in a Markdown path.
fn decode_percent(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let pair = (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]));
            if let (Some(high), Some(low)) = pair {
                decoded.push(high << 4 | low);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Logical-pixel rectangle of the left column, aligned at the top with the center panel at the same `PANEL_INSET`.
fn sidebar_rect(state: &AppState) -> RectI {
    pl_ui::sidebar_rect(state)
}

/// Logical-pixel rectangles of the center and right columns; the surrounding padding and the gap between them all use `PANEL_INSET`.
fn panel_rects(state: &AppState) -> (RectI, RectI) {
    let canvas_width = state.canvas_width();
    let canvas_height = state.canvas_height();
    let editor_x = state.effective_sidebar_width() + PANEL_INSET;
    let chat_x = canvas_width - state.effective_chat_width();
    let editor = RectI::new(
        editor_x,
        PANEL_INSET,
        (chat_x - PANEL_INSET - editor_x).max(0),
        (canvas_height - PANEL_INSET * 2).max(0),
    );
    let chat = RectI::new(
        chat_x,
        PANEL_INSET,
        (state.effective_chat_width() - PANEL_INSET).max(0),
        (canvas_height - PANEL_INSET * 2).max(0),
    );
    (editor, chat)
}

/// Logical-pixel rectangles of the two outer splitters; their hit regions are registered last so they cover the adjacent panel edges.
/// The sidebar splitter hugs the inner-left edge of the center panel and does not enter the left column or the gap; the file-tree scrollbar accordingly stays on the left-column side.
fn splitter_rects(state: &AppState) -> (RectI, RectI) {
    let (editor, chat) = panel_rects(state);
    let chat_center = chat.x - PANEL_INSET / 2;
    let height = (state.canvas_height() - PANEL_INSET * 2).max(0);
    (
        RectI::new(editor.x, PANEL_INSET, SPLITTER_HIT_WIDTH, height),
        RectI::new(
            chat_center - SPLITTER_HIT_WIDTH / 2,
            PANEL_INSET,
            SPLITTER_HIT_WIDTH,
            height,
        ),
    )
}

/// The existing BAR strips at the top of the left, center, and right columns together form the window title drag area; buttons are drawn over them.
fn title_bar_rects(state: &AppState) -> [RectI; 3] {
    let width = state.canvas_width();
    let height = (PANEL_INSET + pl_theme::TAB_BAR_HEIGHT).min(state.canvas_height());
    let editor_x = state.effective_sidebar_width() + PANEL_INSET;
    let chat_x = width - state.effective_chat_width();
    [
        RectI::new(0, 0, state.sidebar_width.max(0), height),
        RectI::new(editor_x, 0, (chat_x - editor_x).max(0), height),
        RectI::new(chat_x, 0, (width - chat_x).max(0), height),
    ]
}

/// Eight-direction resize hit handles for the borderless window, wide enough for a finger or mouse to grab reliably.
const RESIZE_HANDLE: i32 = 6;
/// System-level handles have a higher hit priority than ordinary panels and overlays.
const RESIZE_HIT_LAYER: u32 = 1000;

/// Return the widget Ids and rectangles of the eight resize handles.
fn resize_handles(state: &AppState) -> Vec<(rr_core::WidgetId, RectI)> {
    let width = state.canvas_width();
    let height = state.canvas_height();
    let edge = RESIZE_HANDLE.min(width / 4).min(height / 4).max(1);
    let top = RectI::new(0, 0, width, edge);
    let bottom = RectI::new(0, height - edge, width, edge);
    let left = RectI::new(0, 0, edge, height);
    let right = RectI::new(width - edge, 0, edge, height);
    vec![
        (ids::RESIZE_TOP, top),
        (ids::RESIZE_BOTTOM, bottom),
        (ids::RESIZE_LEFT, left),
        (ids::RESIZE_RIGHT, right),
        (ids::RESIZE_TOP_LEFT, RectI::new(0, 0, edge, edge)),
        (
            ids::RESIZE_TOP_RIGHT,
            RectI::new(width - edge, 0, edge, edge),
        ),
        (
            ids::RESIZE_BOTTOM_LEFT,
            RectI::new(0, height - edge, edge, edge),
        ),
        (
            ids::RESIZE_BOTTOM_RIGHT,
            RectI::new(width - edge, height - edge, edge, edge),
        ),
    ]
}

/// Logical-pixel rectangle of the selection toolbar: by default centered above the mouse, flipped below when there is not enough room, and clamped inside the canvas.
pub fn selection_toolbar_rect(state: &AppState) -> Option<RectI> {
    let toolbar = state.selection_toolbar()?;
    Some(place_popup(
        pl_ui::primitives::canvas_rect(state),
        toolbar.anchor,
        (
            pl_ui::selection_toolbar::TOOLBAR_WIDTH,
            pl_ui::selection_toolbar::TOOLBAR_HEIGHT,
        ),
        PopupPlacement::AboveOrBelow {
            above_gap: 10,
            below_gap: 14,
        },
    ))
}

/// Logical-pixel rectangle of the link toolbar: like the selection toolbar, centered above the click position.
pub fn link_toolbar_rect(state: &AppState) -> Option<RectI> {
    let toolbar = state.link_toolbar()?;
    Some(place_popup(
        pl_ui::primitives::canvas_rect(state),
        toolbar.anchor,
        (pl_ui::link_toolbar_width(), pl_ui::LINK_TOOLBAR_HEIGHT),
        PopupPlacement::AboveOrBelow {
            above_gap: 10,
            below_gap: 14,
        },
    ))
}

/// Logical-pixel rectangle of the context menu; flip left/up near the right/bottom edge and clamp inside the canvas.
pub fn context_menu_rect(state: &AppState) -> Option<RectI> {
    let anchor = state.context_menu()?.anchor;
    Some(pl_ui::primitives::popup_rect(
        state,
        anchor,
        (
            pl_ui::context_menu::MENU_WIDTH,
            pl_ui::context_menu::menu_height(state),
        ),
    ))
}

/// Logical-pixel rectangle of the canvas blank-area context menu, flipped near the right/bottom edge.
pub fn canvas_context_menu_rect(state: &AppState) -> Option<RectI> {
    let menu = state.canvas_context_menu()?;
    Some(pl_ui::canvas_context_menu::menu_rect(state, menu.anchor))
}

/// Logical-pixel rectangle of the slash-command menu, placed below the caret and flipped
/// above or clamped when it would overflow the canvas.
pub fn slash_menu_rect(state: &AppState) -> Option<RectI> {
    state.slash_menu()?;
    Some(pl_ui::slash_menu::menu_rect(state))
}

/// Logical-pixel caret anchor `(x, baseline)` in the WYSIWYG pane, used to position popups.
pub fn wysiwyg_caret_anchor(
    state: &AppState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
) -> Option<(i32, i32)> {
    let (_, rendered) = panes(state);
    let text_rect = editor_text_rect(rendered);
    let source = state.source_text();
    let layout = layout_cache.get_or_layout_with_images_and_details(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &source,
        text_rect,
        cache,
        measurer,
        &image_dirs(state),
        state.settings.values.show_remote_images,
        &state.active_editor.collapsed_details,
        state.active_editor.details_revision,
        state.active_editor.pending_hard_break,
    );
    let point = wysiwyg::offset_to_point(&layout, state.active_editor.wysiwyg_cursor)?;
    Some((
        point.x,
        point.baseline - state.active_editor.wysiwyg_scroll_y,
    ))
}

/// Logical-pixel rectangle of the block-handle menu; flip near the right/bottom edge and clamp inside the canvas.
pub fn block_menu_rect(state: &AppState) -> Option<RectI> {
    let menu = state.block_menu()?;
    Some(pl_ui::primitives::popup_rect(
        state,
        menu.anchor,
        (
            pl_ui::block_handle::MENU_WIDTH,
            pl_ui::block_handle::menu_height(),
        ),
    ))
}

/// Rectangle of the "Convert to" submenu: prefer the right side of the main menu, flipping to the left when space is insufficient.
pub fn block_convert_menu_rect(state: &AppState) -> Option<RectI> {
    let menu = state.block_menu()?;
    if !menu.convert_open {
        return None;
    }
    let main = block_menu_rect(state)?;
    Some(place_popup(
        pl_ui::primitives::canvas_rect(state),
        (main.right(), main.y),
        (
            pl_ui::block_handle::CONVERT_MENU_WIDTH,
            pl_ui::block_handle::convert_menu_height(),
        ),
        PopupPlacement::FlipX { gap: 6 },
    ))
}

/// Convert all colors in this frame to the current theme before scaling.
fn apply_theme_to_commands(commands: &mut [DrawCommand]) {
    for command in commands {
        match command {
            DrawCommand::FillRect { color, .. }
            | DrawCommand::RoundRect { color, .. }
            | DrawCommand::Line { color, .. }
            | DrawCommand::SmoothLine { color, .. }
            | DrawCommand::FillPolygon { color, .. }
            | DrawCommand::Text { color, .. } => *color = pl_theme::resolve_color(*color),
            _ => {}
        }
    }
}

/// Main view entry point: layout commands are drawn in logical pixels and scaled to physical pixels only by DPI; hit regions keep logical coordinates.
pub fn draw(
    state: &AppState,
    frame: &mut Frame,
    scratch: &mut Frame,
    focus: &FocusState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    source_cache: &source_editor::SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
    dpi_scale: f32,
) {
    let width = state.viewport_width as i32;
    let height = state.viewport_height as i32;
    if width <= 0 || height <= 0 {
        return;
    }

    scratch.begin();
    scratch.rect(
        RectI::new(0, 0, state.canvas_width(), state.canvas_height()),
        pl_theme::WINDOW,
    );
    draw_layout(
        state,
        scratch,
        focus,
        cache,
        layout_cache,
        source_cache,
        measurer,
    );

    apply_theme_to_commands(&mut scratch.commands);
    frame
        .commands
        .extend(scale_commands(&scratch.commands, dpi_scale));
    for region in scratch.hits.regions() {
        frame.hits.push(region.clone());
    }
    frame.ime_cursor = scratch.ime_cursor;
}

/// Shell input coordinates match layout coordinates; the conversion entry point is kept so callers need not know about coordinate-system changes.
pub fn viewport_to_design(_state: &AppState, point: (i32, i32)) -> (i32, i32) {
    point
}

/// Logical-pixel rectangle of the Chat panel, reused when translating input-box clicks.
pub fn chat_panel_rect(state: &AppState) -> RectI {
    pl_ui::chat_panel_rect(state)
}

/// Whether a logical-pixel coordinate falls inside the right-hand Chat panel.
pub fn is_chat_design_point(state: &AppState, point: (i32, i32)) -> bool {
    !state.chat_collapsed && panel_rects(state).1.contains(point)
}

/// Visible area of the file tree below the MEMORY heading in the sidebar.
pub fn sidebar_tree_rect(state: &AppState) -> RectI {
    pl_ui::sidebar::tree_viewport(sidebar_rect(state), state)
}

/// Maximum scroll offset for the current file-tree contents.
pub fn sidebar_tree_max_scroll(state: &AppState) -> i32 {
    state.tree_max_scroll(sidebar_tree_rect(state).height)
}

/// Whether a logical-pixel coordinate falls on the sidebar file tree, used to route wheel events.
pub fn is_sidebar_tree_design_point(state: &AppState, point: (i32, i32)) -> bool {
    !state.sidebar_collapsed && sidebar_tree_rect(state).contains(point)
}

/// Rectangle of the tab bar at the top of the center column, reused when translating drag-drop positions.
pub fn tab_bar_rect(state: &AppState) -> RectI {
    let (editor, _) = panel_rects(state);
    RectI::new(editor.x, editor.y, editor.width, pl_theme::TAB_BAR_HEIGHT)
}

/// Content area below the center column's tab bar.
pub fn content_rect(state: &AppState) -> RectI {
    let (editor, _) = panel_rects(state);
    RectI::new(
        editor.x + 2,
        editor.y + pl_theme::TAB_BAR_HEIGHT,
        editor.width - 4,
        editor.height - pl_theme::TAB_BAR_HEIGHT - 3,
    )
}

/// Content rectangles of the source and WYSIWYG areas in the current mode; in single-pane mode the other area has zero width.
pub fn panes(state: &AppState) -> (RectI, RectI) {
    let content = content_rect(state);
    let (source, preview) = match state.mode {
        ViewMode::Source => (content, RectI::new(0, 0, 0, 0)),
        ViewMode::Wysiwyg | ViewMode::Canvas => (RectI::new(0, 0, 0, 0), content),
        ViewMode::Split => {
            let gap = pl_theme::SPLIT_DIVIDER_WIDTH;
            let available = (content.width - gap).max(0);
            let min_pane = pl_core::MIN_SPLIT_PANE_WIDTH.min(available / 2);
            let left_width = (available as f32 * state.split_ratio).round() as i32;
            let left_width = left_width.clamp(min_pane, available - min_pane);
            let right_x = content.x + left_width + gap;
            (
                RectI::new(content.x, content.y, left_width, content.height),
                RectI::new(right_x, content.y, available - left_width, content.height),
            )
        }
    };
    let preview = center_preview(state, preview);
    (source, preview)
}

/// Narrow and center the preview pane according to the configured body width; leave it unchanged when set to full width.
fn center_preview(state: &AppState, pane: RectI) -> RectI {
    let limit = match state.settings.values.preview_width {
        0 => 760,
        1 => 1020,
        _ => return pane,
    };
    if pane.width <= limit {
        return pane;
    }
    RectI::new(
        pane.x + (pane.width - limit) / 2,
        pane.y,
        limit,
        pane.height,
    )
}

/// Rectangle used for layout inside a pane: fixed margins on both sides, with room for the scrollbar on the right.
pub fn editor_text_rect(pane: RectI) -> RectI {
    let padding = pl_theme::EDITOR_PADDING.min((pane.width / 2).max(0));
    RectI::new(
        pane.x + padding,
        pane.y,
        (pane.width - padding * 2).max(0),
        pane.height,
    )
}

/// Whether a logical-pixel coordinate falls inside the WYSIWYG editing area.
pub fn is_wysiwyg_design_point(state: &AppState, point: (i32, i32)) -> bool {
    panes(state).1.contains(point)
}

/// Whether a logical-pixel coordinate falls inside the source editing area.
pub fn is_source_design_point(state: &AppState, point: (i32, i32)) -> bool {
    panes(state).0.contains(point)
}

/// Whether a logical-pixel coordinate falls inside the Journals virtual page content area.
pub fn is_journals_design_point(state: &AppState, point: (i32, i32)) -> bool {
    state.is_journals_active() && content_rect(state).contains(point)
}

/// Whether a logical-pixel coordinate falls inside the Calendar virtual page content area.
pub fn is_calendar_design_point(state: &AppState, point: (i32, i32)) -> bool {
    state.is_calendar_active() && content_rect(state).contains(point)
}

/// Estimate the line and column position in the source editor from a logical-pixel coordinate.
pub fn editor_position_to_cursor(
    state: &AppState,
    source_cache: &source_editor::SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
    point: (i32, i32),
) -> Option<(usize, usize)> {
    let (source, _) = panes(state);
    if !source.contains(point) {
        return None;
    }
    if point.1 < source.y || point.1 >= source.bottom() - 2 {
        return None;
    }

    let line_height = pl_theme::SOURCE_LINE_HEIGHT;
    let first_baseline = source.y + pl_theme::SOURCE_TOP_PADDING;
    let offset = point.1 - first_baseline + state.active_editor.doc_scroll_y;
    let text_rect = editor_text_rect(source);
    let text_x =
        text_rect.x + source_editor::source_gutter_width(state.active_editor.lines.len(), measurer);
    let layout = source_cache.get_or_layout(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &state.active_editor.lines,
        text_rect,
        state.settings.values.word_wrap,
        measurer,
    );
    if layout.visuals.is_empty() {
        return None;
    }
    let visual_index = (offset as f32 / line_height as f32).round().max(0.0) as usize;
    let visual_index = visual_index.min(layout.visuals.len() - 1);
    let visual = &layout.visuals[visual_index];
    let byte_in_line = layout.offset_at_x(visual_index, point.0 as f32 - text_x as f32);
    let prefix = &state.active_editor.lines[visual.line][..byte_in_line];
    let col = prefix.chars().count().min(state.line_char_len(visual.line));
    Some((visual.line, col))
}

/// Clamp out-of-bounds points back into the source area during drag selection so the selection can reach the first or last line.
pub fn clamped_editor_position_to_cursor(
    state: &AppState,
    source_cache: &source_editor::SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
    point: (i32, i32),
) -> Option<(usize, usize)> {
    let (source, _) = panes(state);
    if source.width <= 0 || source.height <= 0 {
        return None;
    }
    let clamped = (
        point.0.clamp(source.x, source.right() - 1),
        point.1.clamp(source.y, source.bottom() - 3),
    );
    editor_position_to_cursor(state, source_cache, measurer, clamped)
}

/// Source byte offset corresponding to a WYSIWYG click position.
pub fn wysiwyg_hit_offset(
    state: &AppState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
    point: (i32, i32),
) -> Option<usize> {
    let (_, pane) = panes(state);
    if !pane.contains(point) {
        return None;
    }
    let source = state.source_text();
    let layout = layout_cache.get_or_layout_with_images(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &source,
        editor_text_rect(pane),
        cache,
        measurer,
        &image_dirs(state),
        state.settings.values.show_remote_images,
        state.active_editor.pending_hard_break,
    );
    // Layout is always in unscrolled coordinates; add the scroll offset to the hit point to reuse it.
    wysiwyg::hit_to_offset(
        &layout,
        &source,
        (point.0, point.1 + state.active_editor.wysiwyg_scroll_y),
    )
}

/// Markdown link under a WYSIWYG click position.
pub fn wysiwyg_link_at(
    state: &AppState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
    point: (i32, i32),
) -> Option<pl_core::LinkInfo> {
    let offset = wysiwyg_hit_offset(state, cache, layout_cache, measurer, point)?;
    let source = state.source_text();
    let maybe_link = cache.with_doc(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &source,
        |doc| pl_markdown::has_link_at(doc, &source, offset),
    );
    if !maybe_link {
        return None;
    }
    pl_markdown::link_at(&source, offset)
}

/// Clamp out-of-bounds points back into the WYSIWYG area during drag selection.
pub fn clamped_wysiwyg_hit_offset(
    state: &AppState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
    point: (i32, i32),
) -> Option<usize> {
    let (_, pane) = panes(state);
    if pane.width <= 0 || pane.height <= 0 {
        return None;
    }
    let right = editor_text_rect(pane).right() - 1;
    let clamped = (
        point.0.clamp(pane.x, right.max(pane.x)),
        point.1.clamp(pane.y, pane.bottom() - 1),
    );
    wysiwyg_hit_offset(state, cache, layout_cache, measurer, clamped)
}

/// Byte offset corresponding to a chat input-box click, using the shared cached wrap layout.
pub fn chat_position_to_cursor(
    state: &AppState,
    measurer: &mut dyn TextMeasurer,
    point: (i32, i32),
) -> usize {
    let input = pl_ui::chat_input_text_rect(chat_panel_rect(state), state.chat_input_height);
    let placeholder = match state.chat_mode {
        pl_core::ChatMode::Qa => pl_i18n::tr("Q&A mode: questions only read notes"),
        pl_core::ChatMode::Agent => pl_i18n::tr("Agent mode: questions may modify notes"),
    };
    let style = pl_ui::chat_input_style(placeholder);
    rr_widget::hit_text_input_or_measure(&state.chat_input, &style, input, point, measurer)
}

/// Byte offset corresponding to a click in a chat reply body; out-of-bounds points are clamped to either end of the body.
pub fn chat_message_hit_offset(
    state: &AppState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
    message: usize,
    point: (i32, i32),
) -> Option<usize> {
    let body = state
        .chat_message_bodies
        .borrow()
        .get(message)
        .and_then(|body| body.clone())?;
    let rect = body.rect;
    let layout_rect = body.layout_rect;
    let clamped = (
        point
            .0
            .clamp(rect.x, rect.right().saturating_sub(1).max(rect.x)),
        point
            .1
            .clamp(rect.y, rect.bottom().saturating_sub(1).max(rect.y)),
    );
    if body.markdown {
        let text = state.chat_messages.get(message)?.text.as_str();
        pl_theme::with_font_scale(CHAT_MARKDOWN_FONT_SCALE, || {
            let mut hasher = DefaultHasher::new();
            text.hash(&mut hasher);
            let doc_index = pl_core::CHAT_DOC_KEY_BASE + message;
            let layout_rect =
                RectI::new(layout_rect.x, layout_rect.y, layout_rect.width, 1_000_000);
            let layout = layout_cache.get_or_layout_with_images(
                doc_index,
                hasher.finish(),
                text,
                layout_rect,
                cache,
                measurer,
                &image_dirs(state),
                state.settings.values.show_remote_images,
                None,
            );
            wysiwyg::hit_to_offset(&layout, text, clamped)
        })
    } else {
        let mut line_offset = 0usize;
        for (index, line) in body.lines.iter().enumerate() {
            let baseline = layout_rect.y + 11 + index as i32 * pl_core::CHAT_MESSAGE_LINE_HEIGHT;
            let line_bottom = baseline - 13 + pl_core::CHAT_MESSAGE_LINE_HEIGHT;
            if clamped.1 < line_bottom || index + 1 == body.lines.len() {
                let mut advance = 0.0f32;
                let mut chosen = line_offset + line.len();
                for (char_index, character) in line.char_indices() {
                    let width =
                        approx_text_width(&character.to_string(), pl_core::CHAT_TEXT_FONT_SIZE);
                    if ((clamped.0 - layout_rect.x) as f32) < advance + width * 0.5 {
                        chosen = line_offset + char_index;
                        break;
                    }
                    advance += width;
                }
                return Some(chosen.min(body.text.len()));
            }
            line_offset += line.len() + 1;
        }
        Some(body.text.len())
    }
}

/// Maximum scroll offset of the current WYSIWYG content.
pub fn wysiwyg_max_scroll(
    state: &AppState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
) -> i32 {
    let (_, pane) = panes(state);
    if pane.height <= 0 {
        return 0;
    }
    let text_rect = editor_text_rect(pane);
    (document::content_height(state, cache, layout_cache, text_rect, measurer) - pane.height).max(0)
}

/// Scrolls the WYSIWYG pane so a source byte offset is visible, clamped to the laid-out
/// content height; source line counts do not reflect rendered wrapping and block gaps.
pub fn scroll_wysiwyg_to_offset(
    state: &mut AppState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
    offset: usize,
) {
    let (_, pane) = panes(state);
    if pane.height <= 0 {
        return;
    }
    let text_rect = editor_text_rect(pane);
    let source = state.source_text();
    let layout = layout_cache.get_or_layout_with_images_and_details(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &source,
        text_rect,
        cache,
        measurer,
        &image_dirs(state),
        state.settings.values.show_remote_images,
        &state.active_editor.collapsed_details,
        state.active_editor.details_revision,
        state.active_editor.pending_hard_break,
    );
    let target_y = layout_y_for_source_offset(&layout, offset) - text_rect.y;
    let preferred = (target_y - pane.height / 2).max(0);
    state.active_editor.wysiwyg_scroll_y = preferred.clamp(0, (layout.height - pane.height).max(0));
}

/// Keep the caret of the active editor pane visible after keyboard or IME movement and edits.
/// Returns whether either pane's scroll offset changed.
pub fn ensure_editor_cursor_visible(
    state: &mut AppState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    source_cache: &source_editor::SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
) -> bool {
    if state.is_journals_active() || state.is_calendar_active() {
        return false;
    }
    let before = (
        state.active_editor.doc_scroll_y,
        state.active_editor.wysiwyg_scroll_y,
    );
    match state.active_editor.active_pane {
        EditorPane::Source => {
            source_editor::ensure_source_cursor_visible(state, source_cache, measurer);
        }
        EditorPane::Wysiwyg => {
            ensure_wysiwyg_cursor_visible(state, cache, layout_cache, measurer);
        }
    }
    (
        state.active_editor.doc_scroll_y,
        state.active_editor.wysiwyg_scroll_y,
    ) != before
}

/// Scroll the WYSIWYG pane just enough to bring the caret bounds inside the visible area.
fn ensure_wysiwyg_cursor_visible(
    state: &mut AppState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
) {
    let (_, pane) = panes(state);
    if pane.height <= 0 {
        return;
    }
    let text_rect = editor_text_rect(pane);
    let source = state.source_text();
    let layout = layout_cache.get_or_layout_with_images_and_details(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &source,
        text_rect,
        cache,
        measurer,
        &image_dirs(state),
        state.settings.values.show_remote_images,
        &state.active_editor.collapsed_details,
        state.active_editor.details_revision,
        state.active_editor.pending_hard_break,
    );
    let Some(point) = wysiwyg::offset_to_point(&layout, state.active_editor.wysiwyg_cursor) else {
        return;
    };
    let (ascent, descent) = caret_bounds(point.font_size, 0.92, 0.16);
    let margin = 4;
    let top = point.baseline - pane.y + ascent - margin;
    let bottom = point.baseline - pane.y + descent + margin;
    let max = wysiwyg_max_scroll(state, cache, layout_cache, measurer);
    let next = rr_core::ensure_visible(
        top,
        bottom,
        state.active_editor.wysiwyg_scroll_y,
        pane.height,
    )
    .clamp(0, max);
    state.active_editor.wysiwyg_scroll_y = next;
}

/// In Split mode, synchronize scrolling from one pane to the other based on a source byte offset.
/// The two panes differ in content height and wrapping, so copying a pixel offset directly would misalign the corresponding content.
pub fn sync_split_scroll(
    state: &mut AppState,
    changed: ScrollTarget,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    source_cache: &source_editor::SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
) {
    if state.mode != ViewMode::Split || state.is_journals_active() || state.is_calendar_active() {
        return;
    }
    let (source_pane, preview_pane) = panes(state);
    if source_pane.width <= 0 || preview_pane.width <= 0 {
        return;
    }
    let source_text = state.source_text();
    match changed {
        ScrollTarget::Doc => {
            let offset = source_offset_at_scroll(state, source_pane, source_cache, measurer);
            let target = wysiwyg_scroll_for_offset(
                state,
                &source_text,
                preview_pane,
                cache,
                layout_cache,
                measurer,
                offset,
            );
            let max = wysiwyg_max_scroll(state, cache, layout_cache, measurer);
            state.active_editor.wysiwyg_scroll_y = target.clamp(0, max);
        }
        ScrollTarget::Wysiwyg => {
            let offset = wysiwyg_offset_at_scroll(
                state,
                &source_text,
                preview_pane,
                cache,
                layout_cache,
                measurer,
            );
            let target =
                source_scroll_for_offset(state, source_pane, source_cache, measurer, offset);
            let max = source_editor::source_max_scroll(state, source_pane, source_cache, measurer);
            state.active_editor.doc_scroll_y = target.clamp(0, max);
        }
        _ => {}
    }
}

/// Document-wide byte offset corresponding to the top of the source viewport.
fn source_offset_at_scroll(
    state: &AppState,
    pane: RectI,
    cache: &source_editor::SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
) -> usize {
    let layout = cache.get_or_layout(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &state.active_editor.lines,
        editor_text_rect(pane),
        state.settings.values.word_wrap,
        measurer,
    );
    let line_height = pl_theme::SOURCE_LINE_HEIGHT;
    let index = (state.active_editor.doc_scroll_y.max(0) / line_height) as usize;
    let Some(visual) = layout.visuals.get(index).or_else(|| layout.visuals.last()) else {
        return 0;
    };
    state.byte_from_line_col(visual.line, 0) + visual.start
}

/// WYSIWYG scroll position corresponding to a source byte offset.
fn wysiwyg_scroll_for_offset(
    state: &AppState,
    source: &str,
    pane: RectI,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
    offset: usize,
) -> i32 {
    let text_rect = editor_text_rect(pane);
    let layout = layout_cache.get_or_layout_with_images(
        state.active_doc_key,
        state.active_editor.doc_revision,
        source,
        text_rect,
        cache,
        measurer,
        &image_dirs(state),
        state.settings.values.show_remote_images,
        state.active_editor.pending_hard_break,
    );
    (layout_y_for_source_offset(&layout, offset) - text_rect.y).max(0)
}

/// Rendered vertical coordinate corresponding to a source offset.
/// Blank lines are zero-width anchors in the rendered layout and must be matched exactly first, otherwise lookup falls back to the start of the document.
fn layout_y_for_source_offset(layout: &wysiwyg::DocLayout, offset: usize) -> i32 {
    if let Some((pending_offset, point)) = layout.pending_caret {
        if pending_offset == offset {
            return point.baseline - point.font_size as i32;
        }
    }
    for span in &layout.spans {
        if span.source.start == offset && span.source.end == offset {
            return span.baseline - span.font_size as i32;
        }
    }
    for block in &layout.blocks {
        if block.source.start == offset && block.source.end == offset {
            return block.y;
        }
    }
    for span in &layout.spans {
        if (span.source.start..span.source.end).contains(&offset) {
            return span.baseline - span.font_size as i32;
        }
    }
    for block in &layout.blocks {
        if (block.source.start..block.source.end).contains(&offset) {
            return block.y;
        }
    }
    // Source markers or paragraph gaps may fall outside every interval: take the nearest following content
    // instead of falling back to the first block, otherwise scrolling would suddenly jump to the start of the document.
    let mut next: Option<(usize, i32)> = None;
    let mut previous: Option<(usize, i32)> = None;
    for block in &layout.blocks {
        let candidate = (block.source.start, block.y);
        if block.source.start > offset {
            if next.is_none_or(|(start, _)| block.source.start < start) {
                next = Some(candidate);
            }
        } else if previous.is_none_or(|(start, _)| block.source.start > start) {
            previous = Some(candidate);
        }
    }
    for span in &layout.spans {
        let y = span.baseline - span.font_size as i32;
        let candidate = (span.source.start, y);
        if span.source.start > offset {
            if next.is_none_or(|(start, _)| span.source.start < start) {
                next = Some(candidate);
            }
        } else if previous.is_none_or(|(start, _)| span.source.start > start) {
            previous = Some(candidate);
        }
    }
    next.or(previous).map(|(_, y)| y).unwrap_or(0)
}

/// Source byte offset corresponding to the top of the WYSIWYG viewport.
fn wysiwyg_offset_at_scroll(
    state: &AppState,
    source: &str,
    pane: RectI,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
) -> usize {
    let text_rect = editor_text_rect(pane);
    let layout = layout_cache.get_or_layout_with_images(
        state.active_doc_key,
        state.active_editor.doc_revision,
        source,
        text_rect,
        cache,
        measurer,
        &image_dirs(state),
        state.settings.values.show_remote_images,
        state.active_editor.pending_hard_break,
    );
    layout_source_offset_at_y(&layout, text_rect.y + state.active_editor.wysiwyg_scroll_y)
}

/// Take the first span whose baseline lies below the viewport top; image-only blocks fall back to the block range.
fn layout_source_offset_at_y(layout: &wysiwyg::DocLayout, y: i32) -> usize {
    if let Some(span) = layout.spans.iter().find(|span| span.baseline >= y) {
        return span.source.start;
    }
    for block in &layout.blocks {
        if (block.y..block.y + block.height).contains(&y) {
            return block.source.start;
        }
    }
    layout
        .spans
        .last()
        .map(|span| span.source.start)
        .or_else(|| layout.blocks.first().map(|block| block.source.start))
        .unwrap_or(0)
}

/// Source scroll position corresponding to a source byte offset, aligning soft-wrapped lines to their first visual line.
fn source_scroll_for_offset(
    state: &AppState,
    pane: RectI,
    cache: &source_editor::SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
    offset: usize,
) -> i32 {
    let layout = cache.get_or_layout(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &state.active_editor.lines,
        editor_text_rect(pane),
        state.settings.values.word_wrap,
        measurer,
    );
    let (line, _) = state.line_col_from_byte(offset);
    let byte_in_line = offset.saturating_sub(state.byte_from_line_col(line, 0));
    let visual = source_editor::cursor_visual_index(&layout.visuals, line, byte_in_line);
    visual as i32 * pl_theme::SOURCE_LINE_HEIGHT
}

/// Query the source range of a block in the current layout by its start offset.
pub fn block_source_range(
    state: &AppState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
    start: usize,
) -> Option<(usize, usize)> {
    let (_, pane) = panes(state);
    if pane.width <= 0 {
        return None;
    }
    let source = state.source_text();
    let layout = layout_cache.get_or_layout_with_images(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &source,
        editor_text_rect(pane),
        cache,
        measurer,
        &image_dirs(state),
        state.settings.values.show_remote_images,
        state.active_editor.pending_hard_break,
    );
    layout
        .blocks
        .iter()
        .find(|block| block.source.start == start)
        .map(|block| (block.source.start, block.source.end))
}

/// Source line index corresponding to a block drag-drop position: insert before the block when the pointer is in its upper half, otherwise after it.
pub fn wysiwyg_drop_line(
    state: &AppState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    measurer: &mut dyn TextMeasurer,
    point: (i32, i32),
) -> Option<usize> {
    let (_, pane) = panes(state);
    if !pane.contains(point) {
        return None;
    }
    let source_text = state.source_text();
    let layout = layout_cache.get_or_layout_with_images(
        state.active_doc_key,
        state.active_editor.doc_revision,
        &source_text,
        editor_text_rect(pane),
        cache,
        measurer,
        &image_dirs(state),
        state.settings.values.show_remote_images,
        state.active_editor.pending_hard_break,
    );
    let mut target = state.active_editor.lines.len();
    for block in &layout.blocks {
        let top = block.y - state.active_editor.wysiwyg_scroll_y;
        let bottom = top + block.height;
        let (first, _) = state.line_col_from_byte(block.source.start);
        let mut last_byte = block.source.end.saturating_sub(1).max(block.source.start);
        last_byte = last_byte.min(source_text.len());
        while last_byte > block.source.start && !source_text.is_char_boundary(last_byte) {
            last_byte -= 1;
        }
        let (last, _) = state.line_col_from_byte(last_byte);
        if point.1 < top {
            target = first;
            break;
        }
        if point.1 < bottom {
            target = if point.1 < top + block.height / 2 {
                first
            } else {
                last + 1
            };
            break;
        }
    }
    Some(target.min(state.active_editor.lines.len()))
}

/// Vertical divider and grab handle in the center column in Split mode.
fn draw_split_divider(frame: &mut Frame, source: RectI, pane: RectI, active: bool) {
    let x = source.right();
    let color = if active {
        pl_theme::ACCENT
    } else {
        pl_theme::SPLIT_DIVIDER
    };
    frame.line(x, pane.y, x, pane.bottom(), 1, pl_theme::BORDER);
    let center_y = pane.y + pane.height / 2;
    for offset in [-10, -3, 4] {
        dot(frame, x - 1, center_y + offset, 2, color);
    }
}

/// Assemble the three-column interface in the logical-pixel coordinate system.
fn draw_layout(
    state: &AppState,
    frame: &mut Frame,
    focus: &FocusState,
    cache: &MarkdownCache,
    layout_cache: &wysiwyg::LayoutCache,
    source_cache: &source_editor::SourceLayoutCache,
    measurer: &mut dyn TextMeasurer,
) {
    frame.round_rect(
        RectI::new(0, 0, state.canvas_width(), state.canvas_height()),
        10,
        pl_theme::WINDOW,
    );
    for rect in title_bar_rects(state) {
        frame.hit_rect(ids::TITLE_BAR, rect);
    }
    for (id, rect) in resize_handles(state) {
        frame.hit_rect_at(id, rect, RESIZE_HIT_LAYER);
    }

    if !state.sidebar_collapsed {
        draw_sidebar(frame, sidebar_rect(state), state, measurer);
    }

    let (editor, chat) = panel_rects(state);
    if !state.chat_collapsed {
        // Compute the chat input layout with real shaped glyph widths; drawing, caret, and hit testing share it.
        let chat_input_rect = pl_ui::chat_input_text_rect(chat, state.chat_input_height);
        let placeholder = match state.chat_mode {
            pl_core::ChatMode::Qa => pl_i18n::tr("Q&A mode: questions only read notes"),
            pl_core::ChatMode::Agent => pl_i18n::tr("Agent mode: questions may modify notes"),
        };
        let layout = rr_widget::layout_text_input(
            &state.chat_input,
            &pl_ui::chat_input_style(placeholder),
            chat_input_rect,
            measurer,
        );
        state.chat_input.layout.set(layout);

        // Assistant replies are laid out with the WYSIWYG pipeline but are only drawn; no editing hit regions are registered.
        let mut chat_markdown =
            |frame: &mut Frame, rect: RectI, text: &str, index: usize, draw: bool| -> i32 {
                pl_theme::with_font_scale(CHAT_MARKDOWN_FONT_SCALE, || {
                    let mut hasher = DefaultHasher::new();
                    text.hash(&mut hasher);
                    let doc_index = pl_core::CHAT_DOC_KEY_BASE + index;
                    let layout = layout_cache.get_or_layout_with_images(
                        doc_index,
                        hasher.finish(),
                        text,
                        rect,
                        cache,
                        measurer,
                        &image_dirs(state),
                        state.settings.values.show_remote_images,
                        None,
                    );
                    if draw {
                        let selection = state
                            .chat_message_selection
                            .filter(|selection| selection.message == index)
                            .map(|selection| selection.range());
                        wysiwyg::draw(frame, &layout, rect, 0, None, "", selection, &[], measurer);
                    }
                    layout.height.saturating_sub(40).max(20)
                })
            };
        let mut chat_content_height = 0;
        draw_chat_panel_with_markdown(
            frame,
            chat,
            state,
            focus.is_focused(ids::CHAT_INPUT),
            &mut chat_markdown,
            &mut chat_content_height,
        );
        state.chat_content_height.set(chat_content_height);
    }

    outlined_panel(
        frame,
        editor,
        pl_theme::RADIUS,
        pl_theme::PANEL,
        pl_theme::BORDER,
    );
    let tab_bar_rect = tab_bar_rect(state);
    draw_tab_bar(frame, tab_bar_rect, state, state.chat_collapsed);
    if state.chat_collapsed {
        pl_ui::draw_window_controls(frame, tab_bar_rect, state, state.window_maximized);
    }

    if state.is_journals_active() {
        let content = content_rect(state);
        let journal_layout = journals::layout(state, content, cache, layout_cache, measurer);
        let scrolls = journals::max_scroll(&journal_layout, content) > 0;
        frame.hit_rect(ids::JOURNALS_PANE, content);
        if scrolls {
            frame.hit_rect(
                ids::JOURNALS_SCROLL,
                RectI::new(content.right() - 14, content.y, 14, content.height),
            );
        }
        journals::draw(
            frame,
            state,
            content,
            focus.is_focused(ids::WYSIWYG_PANE),
            &journal_layout,
            measurer,
        );
    } else if state.is_calendar_active() {
        let content = content_rect(state);
        let calendar_layout = calendar::layout(state, content, measurer);
        frame.hit_rect(ids::CALENDAR_PANE, content);
        calendar::draw(frame, state, content, &calendar_layout);
    } else if state.mode == ViewMode::Canvas {
        canvas::draw_canvas(frame, state, measurer);
    } else {
        let (source, rendered) = panes(state);
        let source_focused = focus.is_focused(ids::EDITOR);
        let wysiwyg_focused = focus.is_focused(ids::WYSIWYG_PANE);

        match state.mode {
            ViewMode::Source => {
                frame.hit_rect(ids::EDITOR, source);
                if source_editor::source_max_scroll(state, source, source_cache, measurer) > 0 {
                    frame.hit_rect(
                        ids::DOC_SCROLL,
                        RectI::new(source.right() - 14, source.y, 14, source.height),
                    );
                }
                source_editor::draw_source(
                    frame,
                    source,
                    state,
                    source_focused,
                    source_cache,
                    measurer,
                );
            }
            ViewMode::Wysiwyg => {
                frame.hit_rect(ids::WYSIWYG_PANE, rendered);
                if wysiwyg_max_scroll(state, cache, layout_cache, measurer) > 0 {
                    frame.hit_rect(
                        ids::WYSIWYG_SCROLL,
                        RectI::new(rendered.right() - 14, rendered.y, 14, rendered.height),
                    );
                }
                document::draw_document(
                    frame,
                    rendered,
                    state,
                    cache,
                    layout_cache,
                    wysiwyg_focused,
                    measurer,
                );
            }
            ViewMode::Split => {
                frame.hit_rect(ids::EDITOR, source);
                frame.hit_rect(ids::WYSIWYG_PANE, rendered);
                if source_editor::source_max_scroll(state, source, source_cache, measurer) > 0 {
                    frame.hit_rect(
                        ids::DOC_SCROLL,
                        RectI::new(source.right() - 14, source.y, 14, source.height),
                    );
                }
                if wysiwyg_max_scroll(state, cache, layout_cache, measurer) > 0 {
                    frame.hit_rect(
                        ids::WYSIWYG_SCROLL,
                        RectI::new(rendered.right() - 14, rendered.y, 14, rendered.height),
                    );
                }
                source_editor::draw_source(
                    frame,
                    source,
                    state,
                    source_focused,
                    source_cache,
                    measurer,
                );
                document::draw_document(
                    frame,
                    rendered,
                    state,
                    cache,
                    layout_cache,
                    wysiwyg_focused,
                    measurer,
                );
                let divider = RectI::new(
                    source.right() - pl_theme::SPLIT_DIVIDER_WIDTH / 2,
                    rendered.y,
                    pl_theme::SPLIT_DIVIDER_WIDTH,
                    rendered.height,
                );
                let divider_active = state.hovered() == Some(ids::SPLIT_DIVIDER)
                    || state.dragging_splitter() == Some(pl_core::Splitter::Middle);
                draw_split_divider(frame, source, rendered, divider_active);
                frame.hit_rect(ids::SPLIT_DIVIDER, divider);
            }
            ViewMode::Canvas => {}
        }
    }

    let (sidebar_splitter, chat_splitter) = splitter_rects(state);
    if !state.sidebar_collapsed {
        frame.hit_rect(ids::SIDEBAR_SPLITTER, sidebar_splitter);
    }
    if !state.chat_collapsed {
        frame.hit_rect(ids::CHAT_SPLITTER, chat_splitter);
    }

    if let Some(toolbar) = state.selection_toolbar() {
        if let Some(rect) = selection_toolbar_rect(state) {
            pl_ui::selection_toolbar::draw(frame, state, rect, toolbar.target);
        }
    }
    if let Some(menu) = state.context_menu() {
        if let Some(rect) = context_menu_rect(state) {
            pl_ui::context_menu::draw_context_menu(frame, state, rect, menu.target);
        }
    }
    if let Some(rect) = canvas_context_menu_rect(state) {
        pl_ui::draw_canvas_context_menu(frame, state, rect);
    }
    if let Some(rect) = block_menu_rect(state) {
        pl_ui::block_handle::draw(frame, state, rect, block_convert_menu_rect(state));
    }
    if let Some(menu) = state.code_language_menu() {
        let source = state.source_text();
        let language = wysiwyg::code_block_language(&source, menu.block_start)
            .unwrap_or_else(|| "text".to_owned());
        pl_ui::draw_language_menu(
            frame,
            state,
            pl_ui::language_menu_rect(state, menu.anchor),
            &language,
        );
    }
    if let Some(menu) = state.tree_menu() {
        let rect = pl_ui::tree_menu::menu_rect(state, menu.anchor);
        pl_ui::tree_menu::draw_tree_menu(frame, state, rect);
    }
    if let Some(menu) = state.tab_menu() {
        let rect = pl_ui::tab_menu_rect(state, menu.anchor);
        pl_ui::draw_tab_menu(frame, state, rect);
    }
    if let Some(menu) = state.tab_context_menu() {
        let rect = pl_ui::tab_context_menu_rect(state, menu.anchor);
        pl_ui::draw_tab_context_menu(frame, state, rect);
    }
    if let Some(menu) = state.chat_mode_menu() {
        let rect = pl_ui::chat_mode_menu_rect(state, menu.anchor);
        pl_ui::draw_chat_mode_menu(frame, state, rect);
    }
    if state.link_toolbar().is_some() {
        if let Some(rect) = link_toolbar_rect(state) {
            pl_ui::draw_link_toolbar(frame, state, rect);
        }
    }
    if state.link_edit().is_some() {
        let focused = state.link_edit().map(|edit| edit.field);
        pl_ui::draw_link_dialog(frame, state, focused, measurer);
    }
    if state.search.open {
        pl_ui::draw_search_dialog(frame, state, focus.is_focused(ids::SEARCH_INPUT), measurer);
    }
    if state.settings.open {
        pl_ui::draw_settings_dialog(
            frame,
            state,
            focus.is_focused(ids::SETTINGS_SEARCH_INPUT),
            measurer,
        );
    }
    if state.emoji_picker.open {
        pl_ui::draw_emoji_picker(
            frame,
            state,
            focus.is_focused(ids::EMOJI_SEARCH_INPUT),
            measurer,
        );
    }
    if state.slash_menu().is_some() {
        if let Some(anchor) = wysiwyg_caret_anchor(state, cache, layout_cache, measurer) {
            state.slash_menu_anchor.set(anchor);
        }
        if let Some(rect) = slash_menu_rect(state) {
            pl_ui::slash_menu::draw(frame, state, rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn draw_commands_follow_the_selected_theme() {
        let sample = || {
            vec![
                DrawCommand::FillRect {
                    rect: RectI::new(0, 0, 10, 10),
                    color: pl_theme::WINDOW,
                },
                DrawCommand::Line {
                    x0: 0,
                    y0: 0,
                    x1: 1,
                    y1: 1,
                    thickness: 1,
                    color: pl_theme::BORDER,
                },
                DrawCommand::ClipPop,
            ]
        };

        pl_theme::set_theme(pl_theme::Theme::Light);
        let mut commands = sample();
        apply_theme_to_commands(&mut commands);
        match &commands[0] {
            DrawCommand::FillRect { color, .. } => assert_eq!(*color, pl_theme::light::WINDOW),
            _ => unreachable!(),
        }
        match &commands[1] {
            DrawCommand::Line { color, .. } => assert_eq!(*color, pl_theme::light::BORDER),
            _ => unreachable!(),
        }

        pl_theme::set_theme(pl_theme::Theme::Dark);
        let mut commands = sample();
        apply_theme_to_commands(&mut commands);
        match &commands[0] {
            DrawCommand::FillRect { color, .. } => assert_eq!(*color, pl_theme::WINDOW),
            _ => unreachable!(),
        }
    }

    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn image_key_recognizes_remote_urls() {
        assert_eq!(
            image_key(" https://example.com/a.png#section ", &[], true),
            Some(ImageKey::Url("https://example.com/a.png".to_owned()))
        );
        assert_eq!(
            image_key("http://example.com/b.png", &[], true),
            Some(ImageKey::Url("http://example.com/b.png".to_owned()))
        );
        assert_eq!(image_key("http://example.com/b.png", &[], false), None);
        assert_eq!(image_key("data:image/png;base64,AAAA", &[], true), None);
    }

    #[test]
    fn svg_payload_is_detected_without_mime_type() {
        assert!(looks_like_svg(
            b"\n<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"
        ));
        assert!(!looks_like_svg(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn redraw_callback_is_invoked() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        CALLS.store(0, Ordering::SeqCst);
        set_redraw_callback(|| {
            CALLS.fetch_add(1, Ordering::SeqCst);
        });
        request_redraw();
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn fetch_remote_image_decodes_http_response() {
        let png = rr_image::encode_png(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let address = listener.local_addr().unwrap();
        let served = png.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept test request");
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request).unwrap();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                served.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&served).unwrap();
        });

        let image = fetch_remote_image(&format!("http://{address}/pixel.png"))
            .expect("remote image should decode");
        assert_eq!((image.width, image.height), (2, 1));
        server.join().unwrap();
    }

    #[test]
    fn pasted_relative_path_uses_date_folder() {
        let now = UNIX_EPOCH + Duration::from_secs(2 * 86_400 + 3_600);
        let path = pasted_relative_path(now);
        assert_eq!(
            path.parent(),
            Some(PathBuf::from("Assets").join("1970-01-03").as_path())
        );
        let name = path.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("paste-19700103-"), "{name}");
        assert!(name.ends_with(".png"));
    }

    #[test]
    fn resolve_image_accepts_absolute_local_path() {
        let dir = std::env::temp_dir().join(format!("plumark-image-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("pixel.png");
        std::fs::write(&file, b"placeholder").expect("test image");
        let markdown_path = file.to_string_lossy().replace('\\', "/");

        assert_eq!(
            resolve_image(&markdown_path, &[]).as_deref(),
            Some(file.as_path())
        );
        assert_eq!(resolve_image("https://example.com/a.png", &[]), None);

        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn split_scroll_syncs_by_source_content() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.active_editor.lines = (0..60)
            .map(|index| format!("## Heading {index}"))
            .collect::<Vec<_>>()
            .into();
        state.active_editor.doc_revision += 1;
        state.set_mode(ViewMode::Split);
        let cache = MarkdownCache::new();
        let layout_cache = wysiwyg::LayoutCache::new();
        let source_cache = source_editor::SourceLayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;

        let expected = pl_theme::SOURCE_LINE_HEIGHT * 20;
        state.active_editor.doc_scroll_y = expected;
        sync_split_scroll(
            &mut state,
            ScrollTarget::Doc,
            &cache,
            &layout_cache,
            &source_cache,
            &mut measurer,
        );
        assert!(state.active_editor.wysiwyg_scroll_y > 0);

        state.active_editor.doc_scroll_y = 0;
        sync_split_scroll(
            &mut state,
            ScrollTarget::Wysiwyg,
            &cache,
            &layout_cache,
            &source_cache,
            &mut measurer,
        );
        assert!(
            (state.active_editor.doc_scroll_y - expected).abs() <= pl_theme::SOURCE_LINE_HEIGHT,
            "source scroll {} expected {}",
            state.active_editor.doc_scroll_y,
            expected
        );
    }

    #[test]
    fn split_scroll_on_blank_line_does_not_jump_to_top() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        let mut lines = Vec::new();
        for index in 0..40 {
            lines.push(format!("## Heading {index}"));
            lines.push(String::new());
        }
        state.active_editor.lines = lines.into();
        state.active_editor.doc_revision += 1;
        state.set_mode(ViewMode::Split);
        let cache = MarkdownCache::new();
        let layout_cache = wysiwyg::LayoutCache::new();
        let source_cache = source_editor::SourceLayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;

        // The fifth visual line is blank; the old mapping could not match the zero-width anchor and incorrectly fell back to the start of the document.
        state.active_editor.doc_scroll_y = pl_theme::SOURCE_LINE_HEIGHT * 5;
        sync_split_scroll(
            &mut state,
            ScrollTarget::Doc,
            &cache,
            &layout_cache,
            &source_cache,
            &mut measurer,
        );
        assert!(
            state.active_editor.wysiwyg_scroll_y > 0,
            "blank line sync reset visual scroll to top"
        );
    }

    fn draw_frame(state: &AppState, dpi_scale: f32) -> Frame {
        draw_frame_with_focus(state, &FocusState::default(), dpi_scale)
    }

    fn draw_frame_with_focus(state: &AppState, focus: &FocusState, dpi_scale: f32) -> Frame {
        let cache = MarkdownCache::new();
        let layout_cache = wysiwyg::LayoutCache::new();
        let source_cache = source_editor::SourceLayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let mut frame = Frame::new();
        let mut scratch = Frame::new();
        frame.begin();
        draw(
            state,
            &mut frame,
            &mut scratch,
            focus,
            &cache,
            &layout_cache,
            &source_cache,
            &mut measurer,
            dpi_scale,
        );
        frame
    }

    #[test]
    fn draw_records_ime_anchor_for_focused_editors() {
        let mut state = AppState::default();
        state.resize(1112, 647);

        state.mode = ViewMode::Wysiwyg;
        let mut focus = FocusState::default();
        focus.focus(ids::WYSIWYG_PANE);
        let frame = draw_frame_with_focus(&state, &focus, 1.0);
        assert!(
            frame.ime_cursor.is_some(),
            "focused wysiwyg caret should set ime anchor"
        );

        state.mode = ViewMode::Source;
        let mut focus = FocusState::default();
        focus.focus(ids::EDITOR);
        let frame = draw_frame_with_focus(&state, &focus, 1.0);
        assert!(
            frame.ime_cursor.is_some(),
            "focused source caret should set ime anchor"
        );
    }

    #[test]
    fn draw_without_focus_leaves_ime_anchor_unset() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        let frame = draw_frame(&state, 1.0);
        assert!(frame.ime_cursor.is_none());
    }

    fn painted_sizes(state: &AppState) -> (Vec<f32>, Vec<(i32, i32)>) {
        let frame = draw_frame(state, 1.0);
        let mut fonts = Vec::new();
        let mut icons = Vec::new();
        for command in &frame.commands {
            match command {
                rr_frame::DrawCommand::Text { font_size, .. } => fonts.push(*font_size),
                rr_frame::DrawCommand::Image { width, height, .. } => icons.push((*width, *height)),
                _ => {}
            }
        }
        fonts.sort_by(f32::total_cmp);
        fonts.dedup();
        icons.sort_unstable();
        icons.dedup();
        (fonts, icons)
    }

    #[test]
    fn window_resize_keeps_font_and_icon_sizes_fixed() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        let base = painted_sizes(&state);
        assert!(!base.0.is_empty());

        for (width, height) in [(1600, 647), (1112, 900), (1600, 900)] {
            state.resize(width, height);
            assert_eq!(painted_sizes(&state), base);
        }
    }

    #[test]
    fn dpi_scale_still_scales_text_and_icons() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        let base = painted_sizes(&state);
        let frame = draw_frame(&state, 2.0);
        let mut fonts = Vec::new();
        let mut icons = Vec::new();
        for command in &frame.commands {
            match command {
                rr_frame::DrawCommand::Text { font_size, .. } => fonts.push(*font_size),
                rr_frame::DrawCommand::Image { width, height, .. } => icons.push((*width, *height)),
                _ => {}
            }
        }
        fonts.sort_by(f32::total_cmp);
        fonts.dedup();
        icons.sort_unstable();
        icons.dedup();
        let expected_fonts: Vec<f32> = base.0.iter().map(|size| size * 2.0).collect();
        let expected_icons: Vec<(i32, i32)> = base
            .1
            .iter()
            .map(|(width, height)| (width * 2, height * 2))
            .collect();
        assert_eq!(fonts, expected_fonts);
        assert_eq!(icons, expected_icons);
    }

    #[test]
    fn resize_only_changes_column_geometry() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        let (editor, chat) = panel_rects(&state);
        let sidebar_width = state.sidebar_width;

        state.resize(1600, 900);
        let (wide_editor, wide_chat) = panel_rects(&state);
        assert_eq!(state.sidebar_width, sidebar_width);
        assert_eq!(wide_chat.width, chat.width);
        assert_eq!(wide_editor.width, editor.width + 488);
        assert_eq!(wide_editor.height, editor.height + 253);
        assert_eq!(wide_chat.height, chat.height + 253);
        assert_eq!(sidebar_rect(&state).width, sidebar_width - 1);
    }

    #[test]
    fn narrow_viewport_keeps_non_negative_column_rects() {
        let mut state = AppState::default();
        state.resize(800, 600);
        let (editor, chat) = panel_rects(&state);
        assert!(editor.width >= pl_core::MIN_EDITOR_WIDTH);
        assert_eq!(editor.right() + PANEL_INSET, chat.x);
        assert!(chat.width >= 0);
        assert!(sidebar_rect(&state).width >= 0);
    }

    #[test]
    fn hit_regions_match_logical_pointer_coordinates() {
        let mut state = AppState::default();
        state.resize(1600, 647);
        state.set_mode(ViewMode::Source);
        assert_eq!(viewport_to_design(&state, (700, 300)), (700, 300));

        let frame = draw_frame(&state, 1.0);
        let source = panes(&state).0;
        let point = (source.x + 40, source.y + 100);
        assert_eq!(frame.hits.hit_test(point.0, point.1), Some(ids::EDITOR));
    }

    #[test]
    fn calendar_page_draws_month_grid_and_registers_hits() {
        use pl_core::{CalendarDate, CalendarState};

        let mut state = AppState::default();
        state.resize(1112, 647);
        state.calendar = CalendarState::at(CalendarDate {
            year: 2026,
            month: 12,
            day: 6,
        });
        state.open_calendar();
        assert!(is_calendar_design_point(&state, (400, 200)));

        let frame = draw_frame(&state, 1.0);
        let hits: Vec<rr_core::WidgetId> = frame
            .hits
            .regions()
            .iter()
            .map(|region| region.id)
            .collect();
        for id in [
            ids::CALENDAR_PANE,
            ids::CALENDAR_PREV_MONTH,
            ids::CALENDAR_NEXT_MONTH,
            ids::CALENDAR_TODAY,
            ids::calendar_day(0),
        ] {
            assert!(hits.contains(&id), "missing calendar hit region {id:?}");
        }

        let mut measurer = rr_text::ApproxMeasurer;
        let layout = calendar::layout(&state, content_rect(&state), &mut measurer);
        assert_eq!(layout.cells.len(), 35);
        assert_eq!(
            layout.cells[0].date,
            CalendarDate {
                year: 2026,
                month: 11,
                day: 30
            }
        );
        assert_eq!(
            calendar::cell_date(&layout, 6),
            Some(CalendarDate {
                year: 2026,
                month: 12,
                day: 6
            })
        );
        assert!(layout.cells[6].is_today);
    }

    #[test]
    fn column_top_bars_and_resize_handles_are_registered() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        let frame = draw_frame(&state, 1.0);
        let registered: Vec<rr_core::WidgetId> = frame
            .hits
            .regions()
            .iter()
            .map(|region| region.id)
            .collect();
        for id in [
            ids::TITLE_BAR,
            ids::WINDOW_MINIMIZE,
            ids::WINDOW_MAXIMIZE,
            ids::WINDOW_CLOSE,
            ids::RESIZE_TOP_LEFT,
            ids::RESIZE_BOTTOM_RIGHT,
        ] {
            assert!(
                registered.contains(&id),
                "missing title bar hit region {id:?}"
            );
        }
        for x in [20, 400, 1050] {
            assert_eq!(
                frame.hits.hit_test(x, 10),
                Some(ids::TITLE_BAR),
                "the top BAR of column {x} should drag the window"
            );
        }
        assert_eq!(frame.hits.hit_test(2, 2), Some(ids::RESIZE_TOP_LEFT));
        assert_eq!(
            frame.hits.hit_test(1110, 645),
            Some(ids::RESIZE_BOTTOM_RIGHT)
        );
    }

    #[test]
    fn tree_scrollbar_hit_is_not_stolen_by_sidebar_splitter() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        let nodes: Vec<pl_core::vault::FileNode> = (0..40)
            .map(|index| pl_core::vault::FileNode {
                name: format!("note-{index}.md"),
                path: std::path::PathBuf::from(format!("notes/note-{index}.md")),
                is_dir: false,
                children: Vec::new(),
            })
            .collect();
        state.set_file_tree(std::path::PathBuf::from("notes"), nodes);
        assert!(
            sidebar_tree_max_scroll(&state) > 0,
            "tree should be scrollable"
        );

        let frame = draw_frame(&state, 1.0);
        let scroll = frame
            .hits
            .regions()
            .iter()
            .find(|region| region.id == ids::TREE_SCROLL)
            .expect("scrollbar hit region should be registered");
        let splitter = frame
            .hits
            .regions()
            .iter()
            .find(|region| region.id == ids::SIDEBAR_SPLITTER)
            .expect("sidebar divider hit region should be registered");

        assert!(
            scroll.rect.right() <= splitter.rect.x,
            "scrollbar hit region right edge {} should not exceed divider left edge {}",
            scroll.rect.right(),
            splitter.rect.x
        );
        let center_x = scroll.rect.x + scroll.rect.width / 2;
        let center_y = scroll.rect.y + scroll.rect.height / 2;
        assert_eq!(
            frame.hits.hit_test(center_x, center_y),
            Some(ids::TREE_SCROLL),
            "clicking the scrollbar center should hit the scrollbar, not the divider"
        );
    }

    #[test]
    fn sidebar_splitter_sits_inside_editor_panel() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        let (editor, _) = panel_rects(&state);
        let (sidebar_splitter, _) = splitter_rects(&state);

        assert_eq!(sidebar_splitter.x, editor.x);
        assert!(sidebar_splitter.x >= sidebar_rect(&state).right());
        assert!(sidebar_splitter.right() <= editor.right());
        assert_eq!(sidebar_splitter.y, editor.y);
        assert_eq!(sidebar_splitter.bottom(), editor.bottom());

        let frame = draw_frame(&state, 1.0);
        let center_x = sidebar_splitter.x + sidebar_splitter.width / 2;
        let center_y = sidebar_splitter.y + sidebar_splitter.height / 2;
        assert_eq!(
            frame.hits.hit_test(center_x, center_y),
            Some(ids::SIDEBAR_SPLITTER)
        );
        assert_ne!(
            frame
                .hits
                .hit_test(sidebar_rect(&state).right() - 1, center_y),
            Some(ids::SIDEBAR_SPLITTER)
        );
    }

    #[test]
    fn editor_and_chat_panels_use_uniform_window_margins() {
        let mut state = AppState::default();
        state.resize(1600, 647);
        let (editor, chat) = panel_rects(&state);
        assert_eq!(chat.right(), state.canvas_width() - PANEL_INSET);
        assert_eq!(editor.y, PANEL_INSET);
        assert_eq!(chat.y, PANEL_INSET);
        assert_eq!(state.canvas_height() - editor.bottom(), PANEL_INSET);
        assert_eq!(state.canvas_height() - chat.bottom(), PANEL_INSET);
        assert_eq!(chat.x - editor.right(), PANEL_INSET);
        assert!(!is_chat_design_point(
            &state,
            (state.canvas_width() - 1, 100)
        ));
    }

    #[test]
    fn chat_message_body_registers_selection_hit_and_maps_point() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.chat_messages.push(pl_core::mock::ChatMessage {
            role: pl_core::mock::ChatRole::User,
            text: "hello world".to_owned(),
            state: pl_core::mock::ChatMessageState::Done,
            tool_log: Vec::new(),
        });
        let rect = chat_panel_rect(&state);
        let mut frame = Frame::new();
        frame.begin();
        let mut renderer = |_: &mut Frame, _: RectI, _: &str, _: usize, _: bool| 0;
        let mut height = 0;
        draw_chat_panel_with_markdown(&mut frame, rect, &state, false, &mut renderer, &mut height);

        let bodies = state.chat_message_bodies.borrow();
        assert_eq!(bodies.len(), 1);
        let body = bodies[0].as_ref().unwrap().clone();
        assert_eq!(body.text, "hello world");
        drop(bodies);

        let point = (body.rect.x + 3, body.rect.y + 11);
        assert_eq!(
            frame.hits.hit_test(point.0, point.1),
            Some(ids::chat_message(0))
        );
        let mut measurer = rr_text::ApproxMeasurer;
        let cache = MarkdownCache::new();
        let layout_cache = wysiwyg::LayoutCache::default();
        let offset =
            chat_message_hit_offset(&state, &cache, &layout_cache, &mut measurer, 0, point);
        assert!(offset.is_some_and(|offset| offset <= body.text.len()));
    }

    #[test]
    fn chat_input_caret_uses_measured_advances() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state
            .chat_input
            .set_text("1234567890111233EEEEEEEEerewrewrewr");
        let input = pl_ui::chat_input_text_rect(chat_panel_rect(&state), state.chat_input_height);
        let mut focus = FocusState::default();
        focus.focus(ids::CHAT_INPUT);
        let frame = draw_frame_with_focus(&state, &focus, 1.0);

        let layout = state.chat_input.layout.get();
        assert_eq!(layout.advances.len(), layout.visible.len() + 1);
        assert!(!layout.lines.is_empty());
        let caret = frame
            .ime_cursor
            .expect("IME anchor should be set when the input is focused");
        let line_start = layout
            .lines
            .iter()
            .find(|&&(start, end)| layout.caret >= start && layout.caret <= end)
            .map(|&(start, _)| start)
            .unwrap_or(0);
        let prefix = layout.advances.get(layout.caret).copied().unwrap_or(0.0)
            - layout.advances.get(line_start).copied().unwrap_or(0.0);
        assert_eq!(
            caret.x,
            input.x + prefix as i32,
            "caret should land at the end of the prefix measured with real glyph widths in the current wrap line"
        );
        assert!(
            caret.x <= input.right(),
            "caret should not extend beyond the input text area"
        );
    }

    #[test]
    fn sidebar_top_aligns_with_editor_panel() {
        let mut state = AppState::default();
        state.resize(1600, 647);
        assert_eq!(sidebar_rect(&state).y, panel_rects(&state).0.y);
    }

    #[test]
    fn collapsed_panels_release_space_to_editor() {
        let mut state = AppState::default();
        state.resize(1600, 647);
        let expanded = panel_rects(&state).0;

        state.toggle_sidebar();
        state.toggle_chat();
        let (editor, chat) = panel_rects(&state);
        assert_eq!(editor.x, PANEL_INSET);
        assert_eq!(editor.right(), state.canvas_width() - PANEL_INSET);
        assert_eq!(chat.width, 0);
        assert!(editor.width > expanded.width);
        assert!(!is_chat_design_point(
            &state,
            (state.canvas_width() - 1, 100)
        ));
    }

    #[test]
    fn split_panes_do_not_overlap() {
        let mut state = AppState::default();
        state.set_mode(ViewMode::Split);
        let (source, rendered) = panes(&state);
        assert!(source.right() <= rendered.x);
        assert_eq!(source.y, rendered.y);
        assert_eq!(source.height, rendered.height);
    }

    #[test]
    fn split_ratio_controls_pane_widths() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.set_mode(ViewMode::Split);
        let (source, _) = panes(&state);
        let equal_width = source.width;

        state.set_split_ratio(0.7);
        let (source, preview) = panes(&state);
        assert!(source.width > equal_width);
        assert!(preview.width > 0);
        assert_eq!(source.right() + pl_theme::SPLIT_DIVIDER_WIDTH, preview.x);

        state.set_split_ratio(0.2);
        let (source, preview) = panes(&state);
        assert!(source.width < equal_width);
        assert_eq!(source.right() + pl_theme::SPLIT_DIVIDER_WIDTH, preview.x);
    }

    #[test]
    fn source_first_line_is_clickable_at_content_top() {
        let mut state = AppState::default();
        state.set_mode(ViewMode::Source);
        let (source, _) = panes(&state);
        let point = (source.x + 100, source.y + pl_theme::SOURCE_TOP_PADDING + 4);
        let source_cache = source_editor::SourceLayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        assert_eq!(
            editor_position_to_cursor(&state, &source_cache, &mut measurer, point)
                .map(|(line, _)| line),
            Some(0)
        );
    }

    #[test]
    fn source_first_baseline_matches_wysiwyg() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.active_editor.lines = vec!["hello".to_owned()].into();
        state.active_editor.doc_revision += 1;
        state.set_mode(ViewMode::Source);
        let source_baseline = panes(&state).0.y + pl_theme::SOURCE_TOP_PADDING;

        state.set_mode(ViewMode::Wysiwyg);
        let (_, rendered) = panes(&state);
        let source_text = state.source_text();
        let cache = MarkdownCache::new();
        let doc = cache.doc(
            state.active_doc_key,
            state.active_editor.doc_revision,
            &source_text,
        );
        let mut measurer = rr_text::ApproxMeasurer;
        let layout = wysiwyg::layout(
            &doc,
            &source_text,
            editor_text_rect(rendered),
            0,
            &mut measurer,
        );
        let visual_baseline = layout
            .spans
            .iter()
            .map(|span| span.baseline)
            .min()
            .expect("rendered text should have a baseline");
        assert_eq!(source_baseline, visual_baseline);
    }

    #[test]
    fn source_click_uses_actual_character_advances() {
        use pl_ui::primitives::approx_text_width;

        let mut state = AppState::default();
        state.active_editor.lines = vec!["a b".to_owned()].into();
        state.set_mode(ViewMode::Source);
        let (source, _) = panes(&state);
        let text_x = editor_text_rect(source).x + pl_theme::SOURCE_GUTTER_WIDTH;
        let first_width = approx_text_width("a", pl_theme::body_font_size());
        let space_width = approx_text_width(" ", pl_theme::body_font_size());
        let point = (
            text_x + (first_width + space_width * 0.75).round() as i32,
            source.y + pl_theme::SOURCE_TOP_PADDING - 4,
        );
        let source_cache = source_editor::SourceLayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let (line, col) =
            editor_position_to_cursor(&state, &source_cache, &mut measurer, point).unwrap();
        assert_eq!(line, 0);
        assert_eq!(col, 2);
    }

    #[test]
    fn source_and_wysiwyg_points_are_distinct_in_split() {
        let mut state = AppState::default();
        state.set_mode(ViewMode::Split);
        let (source, rendered) = panes(&state);
        let source_point = (source.x + source.width / 2, source.y + 40);
        let rendered_point = (rendered.x + rendered.width / 2, rendered.y + 40);
        assert!(is_source_design_point(&state, source_point));
        assert!(is_wysiwyg_design_point(&state, rendered_point));
        assert!(!is_wysiwyg_design_point(&state, source_point));
    }

    #[test]
    fn editor_text_rect_uses_fixed_padding() {
        for pane in [
            RectI::new(100, 50, 200, 500),
            RectI::new(100, 50, 600, 500),
            RectI::new(100, 50, 1600, 500),
        ] {
            let text = editor_text_rect(pane);
            assert_eq!(text.x - pane.x, pl_theme::EDITOR_PADDING);
            assert_eq!(text.x - pane.x, pane.right() - text.right());
            assert_eq!(text.y, pane.y);
            assert_eq!(text.height, pane.height);
        }
    }

    #[test]
    fn context_menu_flips_inside_design_canvas() {
        use pl_core::TextTarget;

        let mut state = AppState::default();
        state.resize(1112, 647);
        let width = state.canvas_width();
        let height = state.canvas_height();
        state.open_context_menu(TextTarget::Source, (width + 40, height + 40), None);
        let rect = context_menu_rect(&state).unwrap();
        assert!(rect.x >= 0 && rect.y >= 0);
        assert!(rect.right() <= width);
        assert!(rect.bottom() <= height);
    }

    #[test]
    fn canvas_context_menu_flips_inside_design_canvas() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        let width = state.canvas_width();
        let height = state.canvas_height();
        state.open_canvas_context_menu((width + 40, height + 40));
        let rect = canvas_context_menu_rect(&state).unwrap();
        assert!(rect.x >= 0 && rect.y >= 0);
        assert!(rect.right() <= width);
        assert!(rect.bottom() <= height);
    }

    #[test]
    fn selection_toolbar_stays_near_anchor_and_inside_canvas() {
        use pl_core::TextTarget;

        let mut state = AppState::default();
        state.resize(1112, 647);
        state.open_selection_toolbar(TextTarget::Source, (400, 200));
        let rect = selection_toolbar_rect(&state).unwrap();
        assert!(rect.x <= 400 && rect.right() >= 400);
        assert!(rect.bottom() <= 190);

        state.open_selection_toolbar(TextTarget::Source, (0, 0));
        let rect = selection_toolbar_rect(&state).unwrap();
        assert_eq!(rect.x, 0);
        assert!(rect.y >= 0 && rect.bottom() <= state.canvas_height());
    }

    #[test]
    fn selection_toolbar_hits_are_registered_topmost() {
        use pl_core::TextTarget;
        use rr_core::WidgetId;

        let mut state = AppState::default();
        state.resize(1112, 647);
        state.set_mode(ViewMode::Source);
        state.open_selection_toolbar(TextTarget::Source, (300, 200));
        let cache = MarkdownCache::new();
        let layout_cache = wysiwyg::LayoutCache::new();
        let source_cache = source_editor::SourceLayoutCache::new();
        let focus = FocusState::default();
        let mut measurer = rr_text::ApproxMeasurer;
        let mut frame = Frame::new();
        let mut scratch = Frame::new();
        frame.begin();
        draw(
            &state,
            &mut frame,
            &mut scratch,
            &focus,
            &cache,
            &layout_cache,
            &source_cache,
            &mut measurer,
            1.0,
        );

        let hits: Vec<WidgetId> = frame
            .hits
            .regions()
            .iter()
            .map(|region| region.id)
            .collect();
        let start = hits.len() - ids::SELECTION_TOOL_ITEMS.len();
        assert_eq!(&hits[start..], &ids::SELECTION_TOOL_ITEMS);
        let editor_layer = hits.iter().position(|id| *id == ids::EDITOR).unwrap();
        let toolbar_layer = frame.hits.regions()[start].layer as usize;
        assert!(toolbar_layer > editor_layer);
    }

    #[test]
    fn context_menu_hits_are_registered_topmost() {
        use pl_core::TextTarget;
        use rr_core::WidgetId;

        let mut state = AppState::default();
        state.resize(1112, 647);
        state.set_mode(ViewMode::Source);
        state.open_context_menu(TextTarget::Source, (250, 200), None);
        let cache = MarkdownCache::new();
        let layout_cache = wysiwyg::LayoutCache::new();
        let source_cache = source_editor::SourceLayoutCache::new();
        let focus = FocusState::default();
        let mut measurer = rr_text::ApproxMeasurer;
        let mut frame = Frame::new();
        let mut scratch = Frame::new();
        frame.begin();
        draw(
            &state,
            &mut frame,
            &mut scratch,
            &focus,
            &cache,
            &layout_cache,
            &source_cache,
            &mut measurer,
            1.0,
        );

        let hits: Vec<WidgetId> = frame
            .hits
            .regions()
            .iter()
            .map(|region| region.id)
            .collect();
        let start = hits.len() - ids::CONTEXT_MENU_ITEMS.len();
        assert_eq!(&hits[start..], &ids::CONTEXT_MENU_ITEMS);
        let editor_layer = hits.iter().position(|id| *id == ids::EDITOR).unwrap();
        let menu_layer = frame.hits.regions()[start].layer as usize;
        assert!(menu_layer > editor_layer);
    }

    #[test]
    fn search_dialog_hits_are_registered_topmost() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.set_mode(ViewMode::Source);
        state.search.open = true;
        state.search.input.set_text("review");
        let cache = MarkdownCache::new();
        let layout_cache = wysiwyg::LayoutCache::new();
        let source_cache = source_editor::SourceLayoutCache::new();
        let focus = FocusState::default();
        let mut measurer = rr_text::ApproxMeasurer;
        let mut frame = Frame::new();
        let mut scratch = Frame::new();
        frame.begin();
        draw(
            &state,
            &mut frame,
            &mut scratch,
            &focus,
            &cache,
            &layout_cache,
            &source_cache,
            &mut measurer,
            1.0,
        );

        let regions = frame.hits.regions();
        let input = regions
            .iter()
            .find(|region| region.id == ids::SEARCH_INPUT)
            .expect("search input should register a hit");
        let editor = regions
            .iter()
            .find(|region| region.id == ids::EDITOR)
            .expect("editor area should register a hit");
        assert!(input.layer > editor.layer);
        assert!(regions
            .iter()
            .any(|region| region.id == ids::SEARCH_CASE_TOGGLE));
        assert!(regions.iter().any(|region| region.id == ids::SEARCH_CLOSE));
        let dialog = regions
            .iter()
            .find(|region| region.id == ids::SEARCH_DIALOG)
            .expect("search dialog body should register a hit");
        assert!(dialog.layer > editor.layer);
        assert!(dialog.layer < input.layer);
    }

    #[test]
    fn scrollbar_hit_is_registered_only_when_content_overflows() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.set_mode(ViewMode::Source);
        state.active_editor.lines = vec!["short".to_owned()].into();

        let cache = MarkdownCache::new();
        let layout_cache = wysiwyg::LayoutCache::new();
        let source_cache = source_editor::SourceLayoutCache::new();
        let focus = FocusState::default();
        let mut measurer = rr_text::ApproxMeasurer;

        let mut frame = Frame::new();
        let mut scratch = Frame::new();
        frame.begin();
        draw(
            &state,
            &mut frame,
            &mut scratch,
            &focus,
            &cache,
            &layout_cache,
            &source_cache,
            &mut measurer,
            1.0,
        );
        assert!(!frame
            .hits
            .regions()
            .iter()
            .any(|region| region.id == ids::DOC_SCROLL));

        state.active_editor.lines = (0..200)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .into();
        state.active_editor.doc_revision += 1;
        let mut frame = Frame::new();
        let mut scratch = Frame::new();
        frame.begin();
        draw(
            &state,
            &mut frame,
            &mut scratch,
            &focus,
            &cache,
            &layout_cache,
            &source_cache,
            &mut measurer,
            1.0,
        );
        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| region.id == ids::DOC_SCROLL));
    }

    #[test]
    fn wysiwyg_link_at_finds_link_under_pointer() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.set_mode(ViewMode::Wysiwyg);
        state.active_editor.lines = vec!["[document](https://example.com/a)".to_owned()].into();

        let cache = MarkdownCache::new();
        let layout_cache = wysiwyg::LayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let (_, pane) = panes(&state);
        let text_rect = editor_text_rect(pane);
        let source = state.source_text();
        let layout = layout_cache.get_or_layout_with_images(
            state.active_doc_key,
            state.active_editor.doc_revision,
            &source,
            text_rect,
            &cache,
            &mut measurer,
            &image_dirs(&state),
            state.settings.values.show_remote_images,
            None,
        );
        let point =
            wysiwyg::offset_to_point(&layout, source.find("document").unwrap() + 3).unwrap();
        let point = (point.x, point.baseline - 2);

        let link = wysiwyg_link_at(&state, &cache, &layout_cache, &mut measurer, point)
            .expect("link under pointer");
        assert_eq!(link.destination, "https://example.com/a");
        assert_eq!(&source[link.label], "document");
    }

    #[test]
    fn block_menu_hits_are_registered_topmost() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.set_mode(ViewMode::Wysiwyg);
        state.open_block_menu((260, 200), 0, 5);
        state.set_block_convert_open(true);

        let frame = draw_frame(&state, 1.0);
        let regions = frame.hits.regions();
        let editor_layer = regions
            .iter()
            .find(|region| region.id == ids::EDITOR)
            .or_else(|| regions.iter().find(|region| region.id == ids::WYSIWYG_PANE))
            .unwrap()
            .layer;
        for id in ids::BLOCK_MENU_ITEMS
            .iter()
            .chain(ids::BLOCK_CONVERT_ITEMS.iter())
        {
            let region = regions
                .iter()
                .find(|region| region.id == *id)
                .unwrap_or_else(|| panic!("menu item {id:?} should register a hit"));
            assert!(region.layer > editor_layer);
        }
        let menu_rect = block_menu_rect(&state).expect("main menu rect");
        let convert_rect = block_convert_menu_rect(&state).expect("submenu rect");
        assert!(menu_rect.width > 0 && menu_rect.height > 0);
        assert!(convert_rect.x >= menu_rect.right());
    }

    #[test]
    fn block_handle_hit_is_registered_when_hovering_block() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.set_mode(ViewMode::Wysiwyg);
        state.active_editor.lines = vec!["hello".to_owned(), "world".to_owned()].into();
        state.active_editor.doc_revision += 1;
        let (_, pane) = panes(&state);
        state.pointer = (pane.x + 120, pane.y + 40);

        let frame = draw_frame(&state, 1.0);
        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| ids::block_handle_offset(region.id) == Some(0)));
    }

    #[test]
    fn block_source_range_and_drop_line_follow_layout() {
        let mut state = AppState::default();
        state.resize(1112, 647);
        state.set_mode(ViewMode::Wysiwyg);
        state.active_editor.lines = vec!["first".to_owned(), "second".to_owned()].into();
        state.active_editor.doc_revision += 1;
        let cache = MarkdownCache::new();
        let layout_cache = wysiwyg::LayoutCache::new();
        let mut measurer = rr_text::ApproxMeasurer;
        let range = block_source_range(&state, &cache, &layout_cache, &mut measurer, 0)
            .expect("first block should be locatable");
        assert_eq!(range.0, 0);

        let (_, pane) = panes(&state);
        let below = wysiwyg_drop_line(
            &state,
            &cache,
            &layout_cache,
            &mut measurer,
            (pane.x + 120, pane.y + 200),
        )
        .expect("there should be a drop point within the page");
        assert_eq!(below, state.active_editor.lines.len());
    }
}
