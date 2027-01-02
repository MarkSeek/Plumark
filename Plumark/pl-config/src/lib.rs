//! pl-config — Unified configuration persistence: global settings are written to
//! `config/settings.json` (nested by category).
//!
//! All settings not tied to a specific vault, window geometry, and the last opened vault
//! path are stored in the single `config/settings.json`, grouped at the top level into
//! general / appearance / editor / markdown / ai / window / workspace categories. Dynamic
//! state that changes with the vault — recent files, expanded folders, tabs, and side-panel
//! state — is stored in `config/sessions/<vault-key>/session.json`, with `workspace.json`
//! in the same directory recording the vault's absolute path for validation. When no vault
//! is open, `_no_vault` is used.
//! The old, scattered settings.json / llm.json / window.txt / vault.txt / session.txt /
//! recent.txt files are migrated to the new layout at startup and then deleted.

use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

use serde_json::{json, Value};

use pl_core::mock::{ChatMessage, ChatMessageState, ChatRole};
use pl_core::settings::{SettingValue, SettingsValues};
use pl_core::{AppState, ChatHistoryEntry, ChatHistoryState, RecentEntry, SidePanelPage, ViewMode};

/// Maximum number of recent files to keep.
pub const MAX_RECENT_FILES: usize = 7;

/// Configuration file directory: the `config` folder alongside the executable.
pub fn config_dir() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("config")
}

/// Path to the unified settings file.
pub fn settings_file() -> PathBuf {
    config_dir().join("settings.json")
}

/// Root path of the session directories.
pub fn sessions_dir() -> PathBuf {
    config_dir().join("sessions")
}

/// Computes a stable session directory name from a vault's absolute path
/// (64-bit FNV-1a, stable across platforms).
pub fn vault_key(root: &Path) -> String {
    let normalized = root
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in normalized.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The session directory for a single vault; uses the fixed directory `_no_vault`
/// when no vault is open.
pub fn session_dir(root: &Path) -> PathBuf {
    session_dir_in(&config_dir(), root)
}

fn session_dir_in(base: &Path, root: &Path) -> PathBuf {
    let key = if root.as_os_str().is_empty() {
        "_no_vault".to_owned()
    } else {
        vault_key(root)
    };
    base.join("sessions").join(key)
}

/// The session file path for a single vault.
pub fn session_file(root: &Path) -> PathBuf {
    session_dir(root).join("session.json")
}

/// The path-validation file for a single vault.
pub fn workspace_file(root: &Path) -> PathBuf {
    session_dir(root).join("workspace.json")
}

/// The chat history file for a single vault, located in the same session directory
/// as `session.json`.
pub fn chat_history_file(root: &Path) -> PathBuf {
    session_dir(root).join("chat_history.json")
}

/// Window geometry state: size is in logical pixels, position is in physical pixels
/// of the window frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowGeometryState {
    pub width: u32,
    pub height: u32,
    pub position: Option<(i32, i32)>,
    pub maximized: bool,
}

impl Default for WindowGeometryState {
    fn default() -> Self {
        Self {
            width: AppState::DEFAULT_WIDTH,
            height: AppState::DEFAULT_HEIGHT,
            position: None,
            maximized: false,
        }
    }
}

/// The single global configuration: setting values, window geometry, and the last
/// opened vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub values: SettingsValues,
    pub window: WindowGeometryState,
    pub last_vault: Option<PathBuf>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            values: SettingsValues::default(),
            window: WindowGeometryState::default(),
            last_vault: None,
        }
    }
}

/// Mapping from setting keys to their top-level category.
const SETTING_KEYS: &[(&str, &str)] = &[
    ("theme", "appearance"),
    ("language", "general"),
    ("default_mode", "general"),
    ("auto_save", "general"),
    ("show_sidebar", "appearance"),
    ("show_chat", "appearance"),
    ("font_size", "appearance"),
    ("preview_width", "editor"),
    ("show_line_numbers", "editor"),
    ("word_wrap", "editor"),
    ("search_case_sensitive", "editor"),
    ("show_remote_images", "markdown"),
    ("recent_limit", "general"),
];

/// Reads the unified configuration; missing, corrupted, or unknown keys fall back
/// to default values.
pub fn load_config() -> AppConfig {
    read_config(&settings_file()).unwrap_or_default()
}

/// Writes the unified configuration; write failures are silently ignored so the main
/// editing flow is unaffected.
pub fn save_config(config: &AppConfig) {
    let _ = write_config(&settings_file(), config);
}

/// Reads the unified configuration from a specified file, for tests and custom
/// configuration directories.
pub fn read_config(path: &Path) -> io::Result<AppConfig> {
    let text = fs::read_to_string(path)?;
    parse_config(&text)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid settings json"))
}

/// Writes the unified configuration to a specified file, creating parent directories
/// automatically.
pub fn write_config(path: &Path, config: &AppConfig) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, render_config(config))
}

/// Returns the settings object for a given category.
fn category_fields(fields: &[(&'static str, SettingValue)], category: &str) -> Value {
    let mut object = serde_json::Map::new();
    for (key, value) in fields.iter().filter(|(key, _)| {
        SETTING_KEYS
            .iter()
            .any(|(known, group)| *known == *key && *group == category)
    }) {
        let value = match value {
            SettingValue::Bool(value) => Value::Bool(*value),
            SettingValue::Int(value) => json!(value),
        };
        object.insert((*key).to_owned(), value);
    }
    Value::Object(object)
}

/// Serializes the unified configuration into category-based JSON with two-space indentation.
pub fn render_config(config: &AppConfig) -> String {
    let fields = config.values.fields();
    let llm = &config.values.llm;
    let window = &config.window;
    let position = match config.window.position {
        Some((x, y)) => json!({ "x": x, "y": y }),
        None => Value::Null,
    };
    let value = json!({
        "general": category_fields(&fields, "general"),
        "appearance": category_fields(&fields, "appearance"),
        "editor": category_fields(&fields, "editor"),
        "markdown": category_fields(&fields, "markdown"),
        "ai": {
            "base_url": llm.base_url,
            "api_key": llm.api_key,
            "model": llm.model,
        },
        "window": {
            "width": window.width,
            "height": window.height,
            "position": position,
            "maximized": window.maximized,
        },
        "workspace": {
            "last_vault": config.last_vault.as_deref().map(encode_vault_path),
        },
    });
    match serde_json::to_string_pretty(&value) {
        Ok(text) => format!("{text}\n"),
        Err(_) => String::new(),
    }
}

/// Parses category-based JSON; unknown keys, values of the wrong type, and corrupted
/// categories do not affect other entries.
pub fn parse_config(text: &str) -> Option<AppConfig> {
    let value: Value = serde_json::from_str(text).ok()?;
    if !value.is_object() {
        return None;
    }
    let mut config = AppConfig::default();
    for (key, category) in SETTING_KEYS {
        let Some(field) = value.get(*category).and_then(|group| group.get(*key)) else {
            continue;
        };
        let parsed = match field {
            Value::Bool(value) => Some(SettingValue::Bool(*value)),
            Value::Number(number) => number.as_i64().map(SettingValue::Int),
            _ => None,
        };
        if let Some(parsed) = parsed {
            config.values.apply_field(key, parsed);
        }
    }
    if let Some(ai) = value.get("ai") {
        read_string(ai, "base_url", &mut config.values.llm.base_url);
        read_string(ai, "api_key", &mut config.values.llm.api_key);
        read_string(ai, "model", &mut config.values.llm.model);
    }
    if let Some(window) = value.get("window") {
        if let Some(width) = window.get("width").and_then(Value::as_u64) {
            config.window.width = width.max(1) as u32;
        }
        if let Some(height) = window.get("height").and_then(Value::as_u64) {
            config.window.height = height.max(1) as u32;
        }
        config.window.maximized = window
            .get("maximized")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(position) = window.get("position") {
            if let (Some(x), Some(y)) = (
                position.get("x").and_then(Value::as_i64),
                position.get("y").and_then(Value::as_i64),
            ) {
                config.window.position = Some((x as i32, y as i32));
            }
        }
    }
    if let Some(last_vault) = value
        .get("workspace")
        .and_then(|workspace| workspace.get("last_vault"))
        .and_then(Value::as_str)
        .and_then(decode_vault_path)
    {
        config.last_vault = Some(last_vault);
    }
    Some(config)
}

fn read_string(object: &Value, key: &str, target: &mut String) {
    if let Some(value) = object.get(key).and_then(Value::as_str) {
        *target = value.to_owned();
    }
}

/// Encodes a vault path for storage in configuration: normalizes separators and escapes
/// characters likely to conflict with the separator.
fn encode_vault_path(root: &Path) -> String {
    root.to_string_lossy()
        .replace('\\', "/")
        .replace('%', "%25")
        .replace('|', "%7C")
}

/// Decodes a vault path from configuration; only absolute paths are accepted.
fn decode_vault_path(value: &str) -> Option<PathBuf> {
    let decoded = value.replace("%7C", "|").replace("%25", "%");
    let root = PathBuf::from(decoded.replace('/', std::path::MAIN_SEPARATOR_STR));
    root.is_absolute().then_some(root)
}

/// A tab open in a session: either a real file or a virtual page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionTab {
    Doc(PathBuf),
    Journals,
    Calendar,
}

/// Cursor and scroll state of one tab's independent editor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TabEditorState {
    pub source_cursor: usize,
    pub wysiwyg_cursor: usize,
    pub doc_scroll_y: i32,
    pub wysiwyg_scroll_y: i32,
}

/// Dynamic state for a single vault: tabs, panels, expanded directories, cursor/scroll
/// position, and recent files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionState {
    pub tabs: Vec<SessionTab>,
    pub active_tab: usize,
    pub sidebar_collapsed: bool,
    pub chat_collapsed: bool,
    /// User-set widths of the left and right panels (logical pixels); preserved even
    /// when the panels are collapsed.
    pub sidebar_width: i32,
    pub chat_width: i32,
    pub side_panel_page: SidePanelPage,
    pub view_mode: ViewMode,
    pub source_cursor: usize,
    pub wysiwyg_cursor: usize,
    pub doc_scroll_y: i32,
    pub wysiwyg_scroll_y: i32,
    /// Per-tab cursor/scroll state, aligned with `tabs`; empty for legacy sessions.
    pub tab_editors: Vec<TabEditorState>,
    /// Whether the MEMORY group expands its entire tree.
    pub tree_root_expanded: bool,
    /// Expanded folder paths, relative to the vault root.
    pub expanded_dirs: Vec<PathBuf>,
    /// Recently opened files, with paths relative to the vault root.
    pub recent: Vec<RecentEntry>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            active_tab: 0,
            sidebar_collapsed: false,
            chat_collapsed: false,
            sidebar_width: pl_core::DEFAULT_SIDEBAR_WIDTH,
            chat_width: pl_core::DEFAULT_CHAT_WIDTH,
            side_panel_page: SidePanelPage::Chat,
            view_mode: ViewMode::Wysiwyg,
            source_cursor: 0,
            wysiwyg_cursor: 0,
            doc_scroll_y: 0,
            wysiwyg_scroll_y: 0,
            tab_editors: Vec::new(),
            tree_root_expanded: true,
            expanded_dirs: Vec::new(),
            recent: Vec::new(),
        }
    }
}

/// Reads the session for a single vault; returns an empty session when path validation
/// fails, or the file is missing or corrupted.
pub fn load_session(root: &Path) -> SessionState {
    load_session_at(&session_file(root), &workspace_file(root), root)
}

/// Reads a session from a specified path and validates the vault, for tests.
fn load_session_at(session_path: &Path, workspace_path: &Path, root: &Path) -> SessionState {
    if !root.as_os_str().is_empty() && !workspace_matches_at(workspace_path, root) {
        return SessionState::default();
    }
    let text = match fs::read_to_string(session_path) {
        Ok(text) => text,
        Err(_) => return SessionState::default(),
    };
    parse_session(&text).unwrap_or_default()
}

/// Writes the session for a single vault and the path-validation file; write failures
/// are silently ignored.
pub fn save_session(root: &Path, session: &SessionState) {
    let _ = write_session_for(root, session);
}

fn write_session_for(root: &Path, session: &SessionState) -> io::Result<()> {
    write_session_in(&config_dir(), root, session)
}

fn write_session_in(base: &Path, root: &Path, session: &SessionState) -> io::Result<()> {
    let dir = session_dir_in(base, root);
    fs::create_dir_all(&dir)?;
    write_session(&dir.join("session.json"), session)?;
    if !root.as_os_str().is_empty() {
        let value = json!({ "vault": encode_vault_path(root) });
        let text = serde_json::to_string_pretty(&value)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        fs::write(dir.join("workspace.json"), format!("{text}\n"))?;
    }
    Ok(())
}

/// Validates that the vault path recorded for a session directory matches the current path.
fn workspace_matches_at(workspace_path: &Path, root: &Path) -> bool {
    let text = match fs::read_to_string(workspace_path) {
        Ok(text) => text,
        Err(_) => return false,
    };
    let value: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(_) => return false,
    };
    let Some(recorded) = value
        .get("vault")
        .and_then(Value::as_str)
        .and_then(decode_vault_path)
    else {
        return false;
    };
    normalized_vault(&recorded) == normalized_vault(root)
}

fn normalized_vault(root: &Path) -> String {
    root.to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase()
}

/// Reads the chat history for a single vault; returns an empty history when the file is
/// missing, the path does not match, or the file is corrupted.
pub fn load_chat_history(root: &Path) -> ChatHistoryState {
    if !root.as_os_str().is_empty() {
        let dir = session_dir(root);
        let workspace = dir.join("workspace.json");
        if !workspace_matches_at(&workspace, root) {
            return ChatHistoryState::default();
        }
    }
    let text = match fs::read_to_string(chat_history_file(root)) {
        Ok(text) => text,
        Err(_) => return ChatHistoryState::default(),
    };
    parse_chat_history(&text).unwrap_or_default()
}

/// Writes the chat history for a single vault; write failures are silently ignored so
/// the main chat flow is unaffected.
pub fn save_chat_history(root: &Path, history: &ChatHistoryState) {
    let _ = write_chat_history_in(&config_dir(), root, history);
}

fn write_chat_history_in(base: &Path, root: &Path, history: &ChatHistoryState) -> io::Result<()> {
    let dir = session_dir_in(base, root);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("chat_history.json"), render_chat_history(history))
}

/// Writes chat history to a specified file, for tests and custom paths.
pub fn write_chat_history(path: &Path, history: &ChatHistoryState) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, render_chat_history(history))
}

/// Serializes chat history into JSON with two-space indentation; panel toggles and
/// scroll positions are not persisted.
pub fn render_chat_history(history: &ChatHistoryState) -> String {
    let entries: Vec<Value> = history.entries.iter().map(render_history_entry).collect();
    let value = json!({
        "active_id": history.active_id,
        "entries": entries,
    });
    match serde_json::to_string_pretty(&value) {
        Ok(text) => format!("{text}\n"),
        Err(_) => String::new(),
    }
}

fn render_history_entry(entry: &ChatHistoryEntry) -> Value {
    let messages: Vec<Value> = entry.messages.iter().map(render_chat_message).collect();
    json!({
        "id": entry.id,
        "title": entry.title,
        "updated_at": entry.updated_at,
        "messages": messages,
    })
}

fn render_chat_message(message: &ChatMessage) -> Value {
    json!({
        "role": match message.role {
            ChatRole::User => "user",
            ChatRole::Assistant => "assistant",
        },
        "state": match message.state {
            ChatMessageState::Pending => "pending",
            ChatMessageState::Done => "done",
            ChatMessageState::Failed => "failed",
        },
        "text": message.text,
        "tool_log": message.tool_log,
    })
}

/// Parses chat history JSON; invalid entries are skipped and a corrupted file returns `None`.
pub fn parse_chat_history(text: &str) -> Option<ChatHistoryState> {
    let value: Value = serde_json::from_str(text).ok()?;
    if !value.is_object() {
        return None;
    }
    let mut history = ChatHistoryState::default();
    history.active_id = value
        .get("active_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if let Some(entries) = value.get("entries").and_then(Value::as_array) {
        history.entries = entries
            .iter()
            .filter_map(parse_history_entry)
            .take(pl_core::MAX_CHAT_HISTORY)
            .collect();
    }
    if !history
        .entries
        .iter()
        .any(|entry| Some(entry.id.as_str()) == history.active_id.as_deref())
    {
        history.active_id = None;
    }
    Some(history)
}

fn parse_history_entry(value: &Value) -> Option<ChatHistoryEntry> {
    let id = value.get("id")?.as_str()?.to_owned();
    if id.is_empty() {
        return None;
    }
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("New Chat")
        .to_owned();
    let updated_at = value.get("updated_at").and_then(Value::as_u64).unwrap_or(0);
    let messages = value
        .get("messages")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(parse_chat_message).collect())
        .unwrap_or_default();
    Some(ChatHistoryEntry {
        id,
        title,
        updated_at,
        messages,
    })
}

fn parse_chat_message(value: &Value) -> Option<ChatMessage> {
    let role = match value.get("role")?.as_str()? {
        "user" => ChatRole::User,
        "assistant" => ChatRole::Assistant,
        _ => return None,
    };
    // A reply that was still being generated at the previous exit is treated as
    // interrupted; after restore it is shown as failed rather than waiting forever.
    let state = match value.get("state").and_then(Value::as_str) {
        Some("pending") => ChatMessageState::Failed,
        Some("failed") => ChatMessageState::Failed,
        _ => ChatMessageState::Done,
    };
    let text = value
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let tool_log = value
        .get("tool_log")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some(ChatMessage {
        role,
        text,
        state,
        tool_log,
    })
}

/// Writes a session to a specified file, for tests and custom paths.
pub fn write_session(path: &Path, session: &SessionState) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, render_session(session))
}

/// Serializes a session into JSON with two-space indentation.
pub fn render_session(session: &SessionState) -> String {
    let tabs: Vec<Value> = session.tabs.iter().map(render_tab).collect();
    let dirs: Vec<String> = session
        .expanded_dirs
        .iter()
        .map(|path| encode_path(path))
        .collect();
    let recent: Vec<Value> = session
        .recent
        .iter()
        .take(MAX_RECENT_FILES)
        .map(|entry| {
            json!({
                "path": encode_path(&entry.path),
                "opened_at": entry.opened_at,
            })
        })
        .collect();
    let tab_editors: Vec<Value> = session
        .tab_editors
        .iter()
        .map(|editor| {
            json!({
                "source_cursor": editor.source_cursor,
                "wysiwyg_cursor": editor.wysiwyg_cursor,
                "doc_scroll_y": editor.doc_scroll_y,
                "wysiwyg_scroll_y": editor.wysiwyg_scroll_y,
            })
        })
        .collect();
    let value = json!({
        "active_tab": session.active_tab,
        "sidebar_collapsed": session.sidebar_collapsed,
        "chat_collapsed": session.chat_collapsed,
        "sidebar_width": session.sidebar_width,
        "chat_width": session.chat_width,
        "side_panel_page": match session.side_panel_page {
            SidePanelPage::Chat => "chat",
            SidePanelPage::Related => "related",
        },
        "view_mode": match session.view_mode {
            ViewMode::Source => "source",
            ViewMode::Split => "split",
            ViewMode::Wysiwyg => "wysiwyg",
            ViewMode::Canvas => "canvas",
        },
        "source_cursor": session.source_cursor,
        "wysiwyg_cursor": session.wysiwyg_cursor,
        "doc_scroll_y": session.doc_scroll_y,
        "wysiwyg_scroll_y": session.wysiwyg_scroll_y,
        "tab_editors": tab_editors,
        "tree_root_expanded": session.tree_root_expanded,
        "expanded_dirs": dirs,
        "tabs": tabs,
        "recent": recent,
    });
    match serde_json::to_string_pretty(&value) {
        Ok(text) => format!("{text}\n"),
        Err(_) => String::new(),
    }
}

fn render_tab(tab: &SessionTab) -> Value {
    match tab {
        SessionTab::Doc(path) => json!({ "kind": "doc", "path": encode_path(path) }),
        SessionTab::Journals => json!({ "kind": "journals" }),
        SessionTab::Calendar => json!({ "kind": "calendar" }),
    }
}

/// Parses session JSON; unknown keys and invalid values are ignored and a corrupted
/// file returns `None`.
pub fn parse_session(text: &str) -> Option<SessionState> {
    let value: Value = serde_json::from_str(text).ok()?;
    if !value.is_object() {
        return None;
    }
    let mut session = SessionState::default();
    if let Some(active) = value.get("active_tab").and_then(Value::as_u64) {
        session.active_tab = active as usize;
    }
    if let Some(value) = value.get("sidebar_collapsed").and_then(Value::as_bool) {
        session.sidebar_collapsed = value;
    }
    if let Some(value) = value.get("chat_collapsed").and_then(Value::as_bool) {
        session.chat_collapsed = value;
    }
    if let Some(value) = value.get("sidebar_width").and_then(Value::as_i64) {
        session.sidebar_width = value.max(0) as i32;
    }
    if let Some(value) = value.get("chat_width").and_then(Value::as_i64) {
        session.chat_width = value.max(0) as i32;
    }
    if let Some(value) = value.get("side_panel_page").and_then(Value::as_str) {
        session.side_panel_page = if value == "related" {
            SidePanelPage::Related
        } else {
            SidePanelPage::Chat
        };
    }
    if let Some(value) = value.get("view_mode").and_then(Value::as_str) {
        session.view_mode = match value {
            "source" => ViewMode::Source,
            "split" => ViewMode::Split,
            "canvas" => ViewMode::Canvas,
            _ => ViewMode::Wysiwyg,
        };
    }
    if let Some(value) = value.get("source_cursor").and_then(Value::as_u64) {
        session.source_cursor = value as usize;
    }
    if let Some(value) = value.get("wysiwyg_cursor").and_then(Value::as_u64) {
        session.wysiwyg_cursor = value as usize;
    }
    if let Some(value) = value.get("doc_scroll_y").and_then(Value::as_i64) {
        session.doc_scroll_y = value as i32;
    }
    if let Some(value) = value.get("wysiwyg_scroll_y").and_then(Value::as_i64) {
        session.wysiwyg_scroll_y = value as i32;
    }
    if let Some(entries) = value.get("tab_editors").and_then(Value::as_array) {
        session.tab_editors = entries
            .iter()
            .map(|entry| TabEditorState {
                source_cursor: entry
                    .get("source_cursor")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize,
                wysiwyg_cursor: entry
                    .get("wysiwyg_cursor")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize,
                doc_scroll_y: entry
                    .get("doc_scroll_y")
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32,
                wysiwyg_scroll_y: entry
                    .get("wysiwyg_scroll_y")
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32,
            })
            .collect();
    }
    if let Some(value) = value.get("tree_root_expanded").and_then(Value::as_bool) {
        session.tree_root_expanded = value;
    }
    if let Some(dirs) = value.get("expanded_dirs").and_then(Value::as_array) {
        session.expanded_dirs = dirs
            .iter()
            .filter_map(Value::as_str)
            .filter_map(decode_path)
            .collect();
    }
    if let Some(tabs) = value.get("tabs").and_then(Value::as_array) {
        session.tabs = tabs.iter().filter_map(parse_tab).collect();
    }
    if let Some(recent) = value.get("recent").and_then(Value::as_array) {
        session.recent = recent
            .iter()
            .filter_map(|entry| {
                let path = decode_path(entry.get("path")?.as_str()?)?;
                let opened_at = entry.get("opened_at").and_then(Value::as_u64).unwrap_or(0);
                Some(RecentEntry { path, opened_at })
            })
            .take(MAX_RECENT_FILES)
            .collect();
    }
    Some(session)
}

fn parse_tab(value: &Value) -> Option<SessionTab> {
    match value.get("kind")?.as_str()? {
        "doc" => value
            .get("path")
            .and_then(Value::as_str)
            .and_then(decode_path)
            .map(SessionTab::Doc),
        "journals" => Some(SessionTab::Journals),
        "calendar" => Some(SessionTab::Calendar),
        _ => None,
    }
}

/// Parser for the legacy line-based session text; used only during migration.
fn parse_legacy_session(text: &str) -> Option<SessionState> {
    let mut session = SessionState::default();
    let mut saw_known = false;
    for raw in text.lines() {
        let Some((key, value)) = raw.trim().split_once('=') else {
            continue;
        };
        saw_known |= matches!(
            key,
            "active_tab"
                | "sidebar"
                | "chat"
                | "sidebar_width"
                | "chat_width"
                | "panel"
                | "mode"
                | "source_cursor"
                | "wysiwyg_cursor"
                | "doc_scroll"
                | "wysiwyg_scroll"
                | "tree_root"
                | "dir"
                | "tab"
        );
        match key {
            "active_tab" => session.active_tab = value.parse().unwrap_or(0),
            "sidebar" => session.sidebar_collapsed = value == "1",
            "chat" => session.chat_collapsed = value == "1",
            "sidebar_width" => {
                session.sidebar_width = value
                    .parse()
                    .unwrap_or(pl_core::DEFAULT_SIDEBAR_WIDTH)
                    .max(0)
            }
            "chat_width" => {
                session.chat_width = value.parse().unwrap_or(pl_core::DEFAULT_CHAT_WIDTH).max(0)
            }
            "panel" => {
                session.side_panel_page = match value {
                    "related" => SidePanelPage::Related,
                    _ => SidePanelPage::Chat,
                }
            }
            "mode" => {
                session.view_mode = match value {
                    "0" => ViewMode::Source,
                    "1" => ViewMode::Split,
                    "canvas" => ViewMode::Canvas,
                    _ => ViewMode::Wysiwyg,
                }
            }
            "source_cursor" => session.source_cursor = value.parse().unwrap_or(0),
            "wysiwyg_cursor" => session.wysiwyg_cursor = value.parse().unwrap_or(0),
            "doc_scroll" => session.doc_scroll_y = value.parse().unwrap_or(0),
            "wysiwyg_scroll" => session.wysiwyg_scroll_y = value.parse().unwrap_or(0),
            "tree_root" => session.tree_root_expanded = value == "1",
            "dir" => {
                if let Some(path) = decode_path(value) {
                    session.expanded_dirs.push(path);
                }
            }
            "tab" => {
                if let Some(tab) = parse_legacy_tab(value) {
                    session.tabs.push(tab);
                }
            }
            _ => {}
        }
    }
    saw_known.then_some(session)
}

fn parse_legacy_tab(value: &str) -> Option<SessionTab> {
    match value {
        "journals" => Some(SessionTab::Journals),
        "calendar" => Some(SessionTab::Calendar),
        value => value
            .strip_prefix("doc|")
            .and_then(decode_path)
            .map(SessionTab::Doc),
    }
}

fn encode_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .replace('%', "%25")
        .replace('|', "%7C")
}

fn decode_path(value: &str) -> Option<PathBuf> {
    let decoded = value.replace("%7C", "|").replace("%25", "%");
    parse_path(&decoded)
}

fn parse_path(value: &str) -> Option<PathBuf> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed.replace('/', std::path::MAIN_SEPARATOR_STR));
    if path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    Some(path)
}

/// Parser for legacy window geometry; used only during migration.
fn parse_window_geometry(text: &str) -> Option<WindowGeometryState> {
    let mut geometry = WindowGeometryState::default();
    let mut saw_known = false;
    let mut x = None;
    let mut y = None;
    for raw in text.lines() {
        let Some((key, value)) = raw.trim().split_once('=') else {
            continue;
        };
        saw_known |= matches!(key, "width" | "height" | "x" | "y" | "maximized");
        match key {
            "width" => geometry.width = value.parse().unwrap_or(geometry.width).max(1),
            "height" => geometry.height = value.parse().unwrap_or(geometry.height).max(1),
            "x" => x = value.parse().ok(),
            "y" => y = value.parse().ok(),
            "maximized" => geometry.maximized = value == "1",
            _ => {}
        }
    }
    if let (Some(x), Some(y)) = (x, y) {
        geometry.position = Some((x, y));
    }
    saw_known.then_some(geometry)
}

/// Parses a legacy `recent` line: `<open time TAB relative path>`; a bare path line
/// is recorded as 0.
fn parse_entry(line: &str) -> Option<(PathBuf, u64)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (opened_at, path) = match trimmed.split_once('\t') {
        Some((head, tail))
            if !head.is_empty() && head.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            (head.parse().unwrap_or(0), tail)
        }
        _ => (0, trimmed),
    };
    parse_path(path).map(|path| (path, opened_at))
}

/// Migrates the 6 legacy configuration files to the unified layout, deleting the old
/// files on success.
///
/// Any single write failure aborts the migration and preserves the old files so it
/// can be retried at the next startup.
pub fn migrate_legacy() -> io::Result<()> {
    migrate_legacy_from(&config_dir())
}

/// Performs the migration in a specified configuration directory, for tests.
fn migrate_legacy_from(dir: &Path) -> io::Result<()> {
    let settings = dir.join("settings.json");
    let llm = dir.join("llm.json");
    let window = dir.join("window.txt");
    let vault = dir.join("vault.txt");
    let session = dir.join("session.txt");
    let recent = dir.join("recent.txt");

    // Already in the new format: if category objects exist at the top level, skip.
    if let Ok(text) = fs::read_to_string(&settings) {
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            if value.get("general").is_some_and(Value::is_object)
                || value.get("appearance").is_some_and(Value::is_object)
            {
                return Ok(());
            }
        }
    }
    if !settings.exists()
        && !llm.exists()
        && !window.exists()
        && !vault.exists()
        && !session.exists()
        && !recent.exists()
    {
        return Ok(());
    }

    let mut config = AppConfig::default();
    if let Ok(text) = fs::read_to_string(&settings) {
        if let Some(values) = parse_legacy_settings_json(&text) {
            config.values = values;
        }
    }
    if let Ok(text) = fs::read_to_string(&llm) {
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            read_string(&value, "base_url", &mut config.values.llm.base_url);
            read_string(&value, "api_key", &mut config.values.llm.api_key);
            read_string(&value, "model", &mut config.values.llm.model);
        }
    }
    if let Ok(text) = fs::read_to_string(&window) {
        if let Some(geometry) = parse_window_geometry(&text) {
            config.window = geometry;
        }
    }
    let last_vault = fs::read_to_string(&vault)
        .ok()
        .and_then(|text| decode_vault_path(text.trim()));
    config.last_vault = last_vault.clone();

    let mut migrated_session = fs::read_to_string(&session)
        .ok()
        .and_then(|text| parse_legacy_session(&text))
        .unwrap_or_default();
    if let Ok(text) = fs::read_to_string(&recent) {
        migrated_session.recent = text
            .lines()
            .filter_map(parse_entry)
            .take(MAX_RECENT_FILES)
            .map(|(path, opened_at)| RecentEntry { path, opened_at })
            .collect();
    }
    let target_root = last_vault.as_deref().unwrap_or(Path::new(""));

    write_config(&settings, &config)?;
    write_session_in(dir, target_root, &migrated_session)?;
    for path in [llm, window, vault, session, recent] {
        if path.exists() {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

/// A scalar value in a configuration file; values of unknown types are skipped without
/// affecting other fields.
enum JsonScalar {
    Bool(bool),
    Int(i64),
    Other,
}

/// Parser for legacy flat settings JSON; used only for migration.
fn parse_legacy_settings_json(text: &str) -> Option<SettingsValues> {
    let mut parser = JsonParser {
        bytes: text.as_bytes(),
        pos: 0,
    };
    let mut values = SettingsValues::default();
    parser.skip_whitespace();
    parser.expect(b'{')?;
    parser.skip_whitespace();
    if parser.peek() == Some(b'}') {
        parser.pos += 1;
        parser.skip_whitespace();
        return (parser.pos == parser.bytes.len()).then_some(values);
    }
    loop {
        parser.skip_whitespace();
        let key = parser.parse_string()?;
        parser.skip_whitespace();
        parser.expect(b':')?;
        parser.skip_whitespace();
        match parser.parse_scalar()? {
            JsonScalar::Bool(value) => {
                values.apply_field(&key, SettingValue::Bool(value));
            }
            JsonScalar::Int(value) => {
                values.apply_field(&key, SettingValue::Int(value));
            }
            JsonScalar::Other => {}
        }
        parser.skip_whitespace();
        match parser.next()? {
            b',' => continue,
            b'}' => break,
            _ => return None,
        }
    }
    parser.skip_whitespace();
    (parser.pos == parser.bytes.len()).then_some(values)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    fn expect(&mut self, byte: u8) -> Option<()> {
        (self.next()? == byte).then_some(())
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        self.expect(b'"')?;
        let mut value = String::new();
        loop {
            match self.next()? {
                b'"' => return Some(value),
                b'\\' => match self.next()? {
                    b'"' => value.push('"'),
                    b'\\' => value.push('\\'),
                    b'/' => value.push('/'),
                    b'b' => value.push('\u{8}'),
                    b'f' => value.push('\u{c}'),
                    b'n' => value.push('\n'),
                    b'r' => value.push('\r'),
                    b't' => value.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        value.push(char::from_u32(code)?);
                    }
                    _ => return None,
                },
                byte if byte < 0x20 => return None,
                byte if byte < 0x80 => value.push(byte as char),
                byte => value.push(self.parse_utf8(byte)?),
            }
        }
    }

    /// Handles a UTF-8 multibyte character in the string; `first` has already been
    /// consumed from the input.
    fn parse_utf8(&mut self, first: u8) -> Option<char> {
        let length = match first {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => return None,
        };
        let start = self.pos - 1;
        let end = start + length;
        let value = std::str::from_utf8(self.bytes.get(start..end)?).ok()?;
        self.pos = end;
        value.chars().next()
    }

    fn parse_hex4(&mut self) -> Option<u32> {
        let mut code = 0u32;
        for _ in 0..4 {
            let digit = match self.next()? {
                byte @ b'0'..=b'9' => u32::from(byte - b'0'),
                byte @ b'a'..=b'f' => u32::from(byte - b'a') + 10,
                byte @ b'A'..=b'F' => u32::from(byte - b'A') + 10,
                _ => return None,
            };
            code = code * 16 + digit;
        }
        Some(code)
    }

    fn parse_scalar(&mut self) -> Option<JsonScalar> {
        match self.peek()? {
            b't' => self.expect_literal("true").map(|_| JsonScalar::Bool(true)),
            b'f' => self
                .expect_literal("false")
                .map(|_| JsonScalar::Bool(false)),
            b'n' => self.expect_literal("null").map(|_| JsonScalar::Other),
            b'"' => self.parse_string().map(|_| JsonScalar::Other),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => None,
        }
    }

    fn expect_literal(&mut self, literal: &str) -> Option<()> {
        let end = self.pos + literal.len();
        let value = self.bytes.get(self.pos..end)?;
        (value == literal.as_bytes()).then(|| {
            self.pos = end;
        })
    }

    fn parse_number(&mut self) -> Option<JsonScalar> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.pos == digits_start {
            return None;
        }
        let mut integer = true;
        if self.peek() == Some(b'.') {
            integer = false;
            self.pos += 1;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            integer = false;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        if integer {
            Some(
                text.parse()
                    .map(JsonScalar::Int)
                    .unwrap_or(JsonScalar::Other),
            )
        } else {
            Some(JsonScalar::Other)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("pl-config-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn config_json_round_trip_preserves_categories() {
        let root = temp_dir("config");
        let file = root.join("settings.json");
        let mut config = AppConfig::default();
        config.values.theme = 1;
        config.values.font_size = 19;
        config.values.show_sidebar = false;
        config.values.recent_limit = 30;
        config.values.llm.api_key = "sk-\"test\"/\\".to_owned();
        config.window = WindowGeometryState {
            width: 1440,
            height: 900,
            position: Some((120, -40)),
            maximized: true,
        };
        config.last_vault = Some(PathBuf::from("D:/notes"));

        write_config(&file, &config).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"appearance\""));
        assert!(text.contains("\"font_size\": 19"));
        assert!(text.contains("\"api_key\":"));
        assert!(text.contains("\"last_vault\":"));
        assert_eq!(read_config(&file).unwrap(), config);

        let patched = text.replacen("\n}", ",\n  \"unknown\": 1\n}", 1);
        assert_eq!(parse_config(&patched), Some(config.clone()));
        assert_eq!(parse_config("{\"theme\":}"), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn session_json_round_trip_preserves_tabs_and_recent() {
        let root = temp_dir("session");
        let file = root.join("session.json");
        let session = SessionState {
            tabs: vec![
                SessionTab::Doc(PathBuf::from("daily/note.md")),
                SessionTab::Journals,
                SessionTab::Calendar,
            ],
            active_tab: 1,
            sidebar_collapsed: true,
            sidebar_width: 300,
            chat_width: 320,
            side_panel_page: SidePanelPage::Related,
            view_mode: ViewMode::Source,
            source_cursor: 12,
            wysiwyg_cursor: 14,
            doc_scroll_y: 30,
            wysiwyg_scroll_y: -5,
            tree_root_expanded: false,
            expanded_dirs: vec![PathBuf::from("Journals/2026"), PathBuf::from("daily")],
            recent: vec![
                RecentEntry {
                    path: PathBuf::from("daily/note.md"),
                    opened_at: 1_700_000_100,
                },
                RecentEntry {
                    path: PathBuf::from("readme.md"),
                    opened_at: 0,
                },
            ],
            ..SessionState::default()
        };
        write_session(&file, &session).unwrap();
        assert_eq!(
            parse_session(&fs::read_to_string(&file).unwrap()),
            Some(session)
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sessions_are_isolated_per_vault() {
        let root = temp_dir("vaults");
        let first = root.join("first");
        let second = root.join("second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();

        let mut one = SessionState::default();
        one.tabs.push(SessionTab::Doc(PathBuf::from("a.md")));
        one.recent.push(RecentEntry {
            path: PathBuf::from("a.md"),
            opened_at: 7,
        });
        let mut two = SessionState::default();
        two.tabs.push(SessionTab::Journals);
        two.sidebar_collapsed = true;

        write_session_in(&root, &first, &one).unwrap();
        write_session_in(&root, &second, &two).unwrap();
        assert_ne!(
            session_dir_in(&root, &first),
            session_dir_in(&root, &second)
        );
        assert!(session_dir_in(&root, &first)
            .join("workspace.json")
            .exists());
        assert_eq!(
            load_session_at(
                &session_dir_in(&root, &first).join("session.json"),
                &session_dir_in(&root, &first).join("workspace.json"),
                &first,
            ),
            one
        );
        assert_eq!(
            load_session_at(
                &session_dir_in(&root, &second).join("session.json"),
                &session_dir_in(&root, &second).join("workspace.json"),
                &second,
            ),
            two
        );

        fs::write(
            session_dir_in(&root, &first).join("workspace.json"),
            json!({ "vault": encode_vault_path(&second) }).to_string(),
        )
        .unwrap();
        assert_eq!(
            load_session_at(
                &session_dir_in(&root, &first).join("session.json"),
                &session_dir_in(&root, &first).join("workspace.json"),
                &first,
            ),
            SessionState::default()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn vault_key_is_stable_and_normalizes_separators() {
        let key = vault_key(Path::new("D:/Projects/Notes"));
        assert_eq!(key.len(), 16);
        assert_eq!(key, vault_key(Path::new("d:\\projects\\notes")));
        assert_ne!(key, vault_key(Path::new("D:/Projects/Other")));
        assert_eq!(session_dir(Path::new("")), sessions_dir().join("_no_vault"));
    }

    #[test]
    fn migrate_legacy_files_into_unified_layout() {
        let root = temp_dir("migrate");
        fs::write(
            root.join("settings.json"),
            "{\"theme\":1,\"font_size\":19,\"unknown\":1}",
        )
        .unwrap();
        fs::write(
            root.join("llm.json"),
            json!({"base_url":"https://api.example.com","api_key":"k","model":"m"}).to_string(),
        )
        .unwrap();
        fs::write(
            root.join("window.txt"),
            "width=1440\nheight=900\nx=12\ny=34\nmaximized=1\n",
        )
        .unwrap();
        fs::write(root.join("vault.txt"), "D:/notes\n").unwrap();
        fs::write(
            root.join("session.txt"),
            "active_tab=1\ntab=doc|a.md\ndir=daily\nsidebar=1\n",
        )
        .unwrap();
        fs::write(root.join("recent.txt"), "1700000000\ta.md\n").unwrap();

        migrate_legacy_from(&root).unwrap();

        for name in [
            "llm.json",
            "window.txt",
            "vault.txt",
            "session.txt",
            "recent.txt",
        ] {
            assert!(!root.join(name).exists(), "{name} should be deleted");
        }
        let migrated = read_config(&root.join("settings.json")).unwrap();
        assert_eq!(migrated.values.theme, 1);
        assert_eq!(migrated.values.font_size, 19);
        assert_eq!(migrated.values.llm.model, "m");
        assert_eq!(migrated.values.llm.api_key, "k");
        assert_eq!(migrated.window.width, 1440);
        assert_eq!(migrated.window.maximized, true);
        assert_eq!(migrated.last_vault, Some(PathBuf::from("D:/notes")));

        let vault = PathBuf::from("D:/notes");
        let dir = session_dir_in(&root, &vault);
        let session = load_session_at(
            &dir.join("session.json"),
            &dir.join("workspace.json"),
            &vault,
        );
        assert_eq!(session.tabs, vec![SessionTab::Doc(PathBuf::from("a.md"))]);
        assert_eq!(session.expanded_dirs, vec![PathBuf::from("daily")]);
        assert!(session.sidebar_collapsed);
        assert_eq!(
            session.recent,
            vec![RecentEntry {
                path: PathBuf::from("a.md"),
                opened_at: 1_700_000_000,
            }]
        );

        // Repeated calls stay idempotent: an already migrated settings.json is not reverted.
        migrate_legacy_from(&root).unwrap();
        assert_eq!(read_config(&root.join("settings.json")).unwrap(), migrated);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn chat_history_json_round_trip_preserves_messages() {
        let root = temp_dir("chat-history");
        let file = root.join("chat_history.json");
        let mut history = ChatHistoryState::default();
        history.entries.push(ChatHistoryEntry {
            id: "session-1".to_owned(),
            title: "Historical title".to_owned(),
            updated_at: 1_700_000_000,
            messages: vec![
                ChatMessage {
                    role: ChatRole::User,
                    text: "Question".to_owned(),
                    state: ChatMessageState::Done,
                    tool_log: Vec::new(),
                },
                ChatMessage {
                    role: ChatRole::Assistant,
                    text: "Answer".to_owned(),
                    state: ChatMessageState::Done,
                    tool_log: vec!["Read a.md".to_owned()],
                },
            ],
        });
        history.active_id = Some("session-1".to_owned());

        write_chat_history(&file, &history).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"tool_log\""));
        let parsed = parse_chat_history(&text).unwrap();
        assert_eq!(parsed.entries, history.entries);
        assert_eq!(parsed.active_id, history.active_id);
        assert!(!parsed.open);
        assert_eq!(parsed.scroll_y, 0);

        let broken = text.replace("\"user\"", "\"unknown\"");
        let parsed = parse_chat_history(&broken).unwrap();
        assert_eq!(parsed.entries[0].messages.len(), 1);
        assert_eq!(parsed.entries[0].messages[0].role, ChatRole::Assistant);
        assert!(parse_chat_history("{ invalid").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn chat_history_pending_message_restores_as_failed() {
        let text = r#"{
            "active_id": "a",
            "entries": [{
                "id": "a", "title": "t", "updated_at": 1,
                "messages": [{
                    "role": "assistant", "state": "pending", "text": "Incomplete", "tool_log": []
                }]
            }]
        }"#;
        let history = parse_chat_history(text).unwrap();
        assert_eq!(
            history.entries[0].messages[0].state,
            ChatMessageState::Failed
        );
    }

    #[test]
    fn canvas_view_mode_roundtrips_in_session() {
        let mut session = SessionState::default();
        session.view_mode = ViewMode::Canvas;
        let rendered = render_session(&session);
        assert!(rendered.contains("\"view_mode\": \"canvas\""));
        let parsed = parse_session(&rendered).expect("parse canvas session");
        assert_eq!(parsed.view_mode, ViewMode::Canvas);
    }
}
