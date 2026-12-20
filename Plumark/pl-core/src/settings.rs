//! Settings model: categories, row metadata, persisted values, and panel interaction state.
//!
//! Metadata lives here; `pl-ui` draws it and `pl-app` applies value changes to the editor.
//! Source strings are English; `pl-i18n` translates them at draw time.

use std::path::Path;

use super::{clamp_char_boundary, AppState, TextSelection, ViewMode};

/// Left-hand navigation category in the settings panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsCategory {
    #[default]
    General,
    Appearance,
    Editor,
    Markdown,
    Files,
    Shortcuts,
    Ai,
    About,
}

impl SettingsCategory {
    /// Fixed navigation order, matching the sidebar drawing order.
    pub const ALL: [Self; 8] = [
        Self::General,
        Self::Appearance,
        Self::Editor,
        Self::Markdown,
        Self::Files,
        Self::Shortcuts,
        Self::Ai,
        Self::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Editor => "Editor",
            Self::Markdown => "Markdown",
            Self::Files => "Files",
            Self::Shortcuts => "Shortcuts",
            Self::Ai => "AI / Agent",
            Self::About => "About",
        }
    }
}

/// Stable identifier of a single adjustable setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingId {
    Theme,
    Language,
    DefaultMode,
    AutoSave,
    ShowSidebar,
    ShowChat,
    FontSize,
    PreviewWidth,
    ShowLineNumbers,
    WordWrap,
    SearchCaseSensitive,
    ShowRemoteImages,
    RecentLimit,
    VaultPath,
    LlmBaseUrl,
    LlmApiKey,
    LlmModel,
    OpenSettingsShortcut,
    SearchShortcut,
    ModeShortcut,
    Version,
}

/// Interaction control type of a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingControl {
    Toggle,
    Choice(&'static [&'static str]),
    Stepper {
        min: i32,
        max: i32,
    },
    /// Single-line text input; `secret` masks the value in the UI.
    Text {
        secret: bool,
    },
    Info,
}

/// One row in the settings panel; adjacent rows with the same `section` share a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingRow {
    pub id: SettingId,
    pub category: SettingsCategory,
    pub section: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub control: SettingControl,
    /// Extra keywords used for search.
    pub keywords: &'static str,
}

impl SettingRow {
    /// Case-insensitive match across title, description, and keywords.
    ///
    /// Both the English source and the active-language translation are checked,
    /// so search works in either English or Chinese.
    pub fn matches(self, query: &str) -> bool {
        let query = query.trim().to_ascii_lowercase();
        if query.is_empty() {
            return true;
        }
        let haystack = [
            self.title.to_ascii_lowercase(),
            self.description.to_ascii_lowercase(),
            self.keywords.to_ascii_lowercase(),
            pl_i18n::tr(self.title).to_lowercase(),
            pl_i18n::tr(self.description).to_lowercase(),
            pl_i18n::tr(self.section).to_lowercase(),
        ];
        haystack.iter().any(|field| field.contains(&query))
    }
}

const THEMES: &[&str] = &["Dark", "Light"];
const LANGUAGES: &[&str] = &["English", "Chinese"];
const MODES: &[&str] = &["Source", "Split", "Visual"];
const WIDTHS: &[&str] = &["Standard", "Wide", "Full"];
const RECENT_LIMITS: &[&str] = &["7", "15", "30"];

/// Fixed order of all settings; drawing and clicking both map through this order to stable IDs.
pub const ROWS: &[SettingRow] = &[
    SettingRow {
        id: SettingId::Theme,
        category: SettingsCategory::Appearance,
        section: "Theme",
        title: "Color Theme",
        description: "Switch between dark and light color schemes; applies to the whole UI immediately",
        control: SettingControl::Choice(THEMES),
        keywords: "theme dark light color",
    },
    SettingRow {
        id: SettingId::Language,
        category: SettingsCategory::General,
        section: "Startup & Layout",
        title: "Interface Language",
        description: "Choose the UI language; takes effect immediately",
        control: SettingControl::Choice(LANGUAGES),
        keywords: "language english chinese locale i18n",
    },
    SettingRow {
        id: SettingId::DefaultMode,
        category: SettingsCategory::General,
        section: "Startup & Layout",
        title: "Default View",
        description: "Editing mode used when opening a note; can also be changed from the toolbar",
        control: SettingControl::Choice(MODES),
        keywords: "mode source split visual view",
    },
    SettingRow {
        id: SettingId::AutoSave,
        category: SettingsCategory::General,
        section: "Startup & Layout",
        title: "Auto Save",
        description: "Write changes to disk when switching documents or tabs; when off, changes are kept only for this session",
        control: SettingControl::Toggle,
        keywords: "save disk",
    },
    SettingRow {
        id: SettingId::ShowSidebar,
        category: SettingsCategory::General,
        section: "Startup & Layout",
        title: "Show Sidebar",
        description: "Show the file tree, Journals and Calendar entries on the left",
        control: SettingControl::Toggle,
        keywords: "sidebar file tree",
    },
    SettingRow {
        id: SettingId::ShowChat,
        category: SettingsCategory::General,
        section: "Startup & Layout",
        title: "Show Right Panel",
        description: "Show the assistant chat and related notes panel on the right",
        control: SettingControl::Toggle,
        keywords: "chat related right panel",
    },
    SettingRow {
        id: SettingId::FontSize,
        category: SettingsCategory::Appearance,
        section: "Font",
        title: "Body Font Size",
        description: "Markdown body font size in the editor and preview",
        control: SettingControl::Stepper { min: 12, max: 24 },
        keywords: "font size body",
    },
    SettingRow {
        id: SettingId::PreviewWidth,
        category: SettingsCategory::Appearance,
        section: "Preview",
        title: "Body Width",
        description: "Maximum width of the WYSIWYG preview; body is centered on wide screens",
        control: SettingControl::Choice(WIDTHS),
        keywords: "width preview center",
    },
    SettingRow {
        id: SettingId::ShowLineNumbers,
        category: SettingsCategory::Editor,
        section: "Source Editing",
        title: "Line Numbers",
        description: "Show line numbers on the left of the source editor",
        control: SettingControl::Toggle,
        keywords: "line number source",
    },
    SettingRow {
        id: SettingId::WordWrap,
        category: SettingsCategory::Editor,
        section: "Source Editing",
        title: "Word Wrap",
        description: "Wrap source lines wider than the editor without changing the file content",
        control: SettingControl::Toggle,
        keywords: "wrap source",
    },
    SettingRow {
        id: SettingId::SearchCaseSensitive,
        category: SettingsCategory::Editor,
        section: "Search",
        title: "Case Sensitive",
        description: "Match case in Ctrl+P full-text search",
        control: SettingControl::Toggle,
        keywords: "search case",
    },
    SettingRow {
        id: SettingId::ShowRemoteImages,
        category: SettingsCategory::Markdown,
        section: "Preview",
        title: "Remote Images",
        description: "Render http/https images in Markdown; show alt text when off",
        control: SettingControl::Toggle,
        keywords: "image network http",
    },
    SettingRow {
        id: SettingId::RecentLimit,
        category: SettingsCategory::Files,
        section: "Recent Files",
        title: "Keep Count",
        description: "Number of recent files kept in the sidebar RECENT group and config file",
        control: SettingControl::Choice(RECENT_LIMITS),
        keywords: "recent files count",
    },
    SettingRow {
        id: SettingId::VaultPath,
        category: SettingsCategory::Files,
        section: "Vault",
        title: "Current Directory",
        description: "Plumark scans Markdown notes and saves journals in this directory",
        control: SettingControl::Info,
        keywords: "vault notes path",
    },
    SettingRow {
        id: SettingId::OpenSettingsShortcut,
        category: SettingsCategory::Shortcuts,
        section: "Panels",
        title: "Open Settings",
        description: "Open this settings panel from any editing state",
        control: SettingControl::Info,
        keywords: "settings shortcut",
    },
    SettingRow {
        id: SettingId::SearchShortcut,
        category: SettingsCategory::Shortcuts,
        section: "Panels",
        title: "Cross-Document Search",
        description: "Open the search dialog; enter a keyword to jump to matches",
        control: SettingControl::Info,
        keywords: "search shortcut",
    },
    SettingRow {
        id: SettingId::ModeShortcut,
        category: SettingsCategory::Shortcuts,
        section: "Editing",
        title: "Switch Editing Mode",
        description: "Cycle in the order Source -> Split -> WYSIWYG",
        control: SettingControl::Info,
        keywords: "mode editing shortcut",
    },
    SettingRow {
        id: SettingId::LlmBaseUrl,
        category: SettingsCategory::Ai,
        section: "Model API",
        title: "Base URL",
        description: "Root URL of an OpenAI-compatible service, e.g. https://api.deepseek.com/v1",
        control: SettingControl::Text { secret: false },
        keywords: "llm api base url model",
    },
    SettingRow {
        id: SettingId::LlmApiKey,
        category: SettingsCategory::Ai,
        section: "Model API",
        title: "API Key",
        description: "Stored only in local config/llm.json; never share this file",
        control: SettingControl::Text { secret: true },
        keywords: "llm api key model",
    },
    SettingRow {
        id: SettingId::LlmModel,
        category: SettingsCategory::Ai,
        section: "Model API",
        title: "Model Name",
        description: "e.g. gpt-4o-mini or deepseek-chat; must support Function Calling",
        control: SettingControl::Text { secret: false },
        keywords: "llm model name",
    },
    SettingRow {
        id: SettingId::Version,
        category: SettingsCategory::About,
        section: "Plumark",
        title: "Version",
        description: "A local Markdown notes app built on the in-house RustRaster CPU rendering engine",
        control: SettingControl::Info,
        keywords: "about version",
    },
];

/// Rows in the active category; with a search query, all matches across categories are returned.
pub fn visible_rows(state: &AppState) -> Vec<SettingRow> {
    let query = state.settings.query.trim();
    ROWS.iter()
        .copied()
        .filter(|row| {
            if query.is_empty() {
                row.category == state.settings.category
            } else {
                row.matches(query)
            }
        })
        .collect()
}

/// Group rows by adjacent `section` for drawing the right-hand cards.
pub fn group_rows(rows: &[SettingRow]) -> Vec<(&'static str, Vec<SettingRow>)> {
    let mut groups: Vec<(&'static str, Vec<SettingRow>)> = Vec::new();
    for row in rows {
        match groups.last_mut() {
            Some((title, items)) if *title == row.section => items.push(*row),
            _ => groups.push((row.section, vec![*row])),
        }
    }
    groups
}

/// A scalar setting value in the config file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingValue {
    Bool(bool),
    Int(i64),
}

impl SettingValue {
    /// Read as a boolean; numeric 0/1 values are also accepted.
    pub fn as_bool(self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(value),
            Self::Int(0) => Some(false),
            Self::Int(1) => Some(true),
            Self::Int(_) => None,
        }
    }

    /// Read as an integer.
    pub fn as_int(self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(value),
            Self::Bool(_) => None,
        }
    }
}

/// LLM connection configuration, stored separately in `config/llm.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmSettings {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

impl Default for LlmSettings {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            api_key: String::new(),
            model: "gpt-4o-mini".to_owned(),
        }
    }
}

/// Editing state of a single-line text input in the settings panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextField {
    pub text: String,
    pub cursor: usize,
    pub selection: Option<TextSelection>,
    pub preedit: String,
}

impl TextField {
    pub fn new(text: String) -> Self {
        let cursor = text.len();
        Self {
            text,
            cursor,
            selection: None,
            preedit: String::new(),
        }
    }

    pub fn displayed(&self) -> String {
        if self.preedit.is_empty() {
            return self.text.clone();
        }
        let mut value = self.text.clone();
        let cursor = clamp_char_boundary(&value, self.cursor);
        value.insert_str(cursor, &self.preedit);
        value
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        self.selection.map(|value| (value.start(), value.end()))
    }

    pub fn set_preedit(&mut self, value: String) {
        self.preedit = value;
    }

    pub fn commit_preedit(&mut self, value: &str) {
        self.preedit.clear();
        self.insert_text(value);
    }

    pub fn insert_text(&mut self, value: &str) {
        if value.is_empty() {
            return;
        }
        let (start, end) = self.selection_range().unwrap_or((self.cursor, self.cursor));
        let start = clamp_char_boundary(&self.text, start);
        let end = clamp_char_boundary(&self.text, end);
        self.text.replace_range(start..end, value);
        self.cursor = start + value.len();
        self.selection = None;
    }

    pub fn backspace(&mut self) {
        if let Some((start, end)) = self.selection_range() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.selection = None;
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let start = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    pub fn delete_forward(&mut self) {
        if let Some((start, end)) = self.selection_range() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.selection = None;
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        let end = self.text[self.cursor..]
            .char_indices()
            .nth(1)
            .map(|(index, _)| self.cursor + index)
            .unwrap_or(self.text.len());
        self.text.replace_range(self.cursor..end, "");
    }

    pub fn move_cursor(&mut self, delta: isize) {
        self.selection = None;
        if delta >= 0 {
            for _ in 0..delta {
                if self.cursor >= self.text.len() {
                    break;
                }
                self.cursor += self.text[self.cursor..]
                    .chars()
                    .next()
                    .map(char::len_utf8)
                    .unwrap_or(1);
            }
        } else {
            for _ in 0..(-delta) {
                if self.cursor == 0 {
                    break;
                }
                self.cursor -= self.text[..self.cursor]
                    .chars()
                    .next_back()
                    .map(char::len_utf8)
                    .unwrap_or(1);
            }
        }
    }

    pub fn move_cursor_edge(&mut self, end: bool) {
        self.selection = None;
        self.cursor = if end { self.text.len() } else { 0 };
    }

    pub fn select_all(&mut self) {
        self.selection = Some(TextSelection {
            anchor: 0,
            head: self.text.len(),
        });
        self.cursor = self.text.len();
    }

    /// Place the caret at a byte offset, optionally keeping the current selection anchor.
    pub fn set_cursor(&mut self, offset: usize, extend: bool) {
        let offset = clamp_char_boundary(&self.text, offset);
        if extend {
            let anchor = self
                .selection
                .map(|value| value.anchor)
                .unwrap_or(self.cursor);
            self.selection = Some(TextSelection {
                anchor,
                head: offset,
            });
        } else {
            self.selection = None;
        }
        self.cursor = offset;
    }

    /// Select an ordered byte range and leave the caret at its end.
    pub fn select_range(&mut self, start: usize, end: usize) {
        let start = clamp_char_boundary(&self.text, start);
        let end = clamp_char_boundary(&self.text, end.max(start));
        self.selection = Some(TextSelection {
            anchor: start,
            head: end,
        });
        self.cursor = end;
    }

    /// Word boundaries around a byte offset, used by double-click selection.
    pub fn word_range_at(&self, offset: usize) -> (usize, usize) {
        super::word_range_in(&self.text, offset)
    }
}

/// Persisted settings values that can be applied to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsValues {
    /// 0 = Dark, 1 = Light.
    pub theme: usize,
    /// 0 = English, 1 = Chinese.
    pub language: usize,
    pub default_mode: usize,
    pub auto_save: bool,
    pub show_sidebar: bool,
    pub show_chat: bool,
    pub font_size: i32,
    pub preview_width: usize,
    pub show_line_numbers: bool,
    pub word_wrap: bool,
    pub search_case_sensitive: bool,
    pub show_remote_images: bool,
    pub recent_limit: usize,
    /// LLM connection configuration, persisted separately to `config/llm.json`.
    pub llm: LlmSettings,
}

impl Default for SettingsValues {
    fn default() -> Self {
        Self {
            theme: 0,
            language: 0,
            default_mode: 2,
            auto_save: true,
            show_sidebar: true,
            show_chat: true,
            font_size: 16,
            preview_width: 2,
            show_line_numbers: true,
            word_wrap: true,
            search_case_sensitive: false,
            show_remote_images: true,
            recent_limit: 7,
            llm: LlmSettings::default(),
        }
    }
}

impl SettingsValues {
    /// The view mode selected by the corresponding setting.
    pub fn view_mode(&self) -> ViewMode {
        match self.default_mode {
            0 => ViewMode::Source,
            1 => ViewMode::Split,
            _ => ViewMode::Wysiwyg,
        }
    }

    /// Current value of a boolean setting; non-toggle items return `false`.
    pub fn is_on(&self, id: SettingId) -> bool {
        match id {
            SettingId::AutoSave => self.auto_save,
            SettingId::ShowSidebar => self.show_sidebar,
            SettingId::ShowChat => self.show_chat,
            SettingId::ShowLineNumbers => self.show_line_numbers,
            SettingId::WordWrap => self.word_wrap,
            SettingId::SearchCaseSensitive => self.search_case_sensitive,
            SettingId::ShowRemoteImages => self.show_remote_images,
            _ => false,
        }
    }

    /// Toggle a boolean setting, returning the new value.
    pub fn toggle(&mut self, id: SettingId) -> bool {
        let next = !self.is_on(id);
        match id {
            SettingId::AutoSave => self.auto_save = next,
            SettingId::ShowSidebar => self.show_sidebar = next,
            SettingId::ShowChat => self.show_chat = next,
            SettingId::ShowLineNumbers => self.show_line_numbers = next,
            SettingId::WordWrap => self.word_wrap = next,
            SettingId::SearchCaseSensitive => self.search_case_sensitive = next,
            SettingId::ShowRemoteImages => self.show_remote_images = next,
            _ => return false,
        }
        next
    }

    /// Current index of a choice setting.
    pub fn choice_index(&self, id: SettingId) -> usize {
        match id {
            SettingId::Theme => self.theme,
            SettingId::Language => self.language,
            SettingId::DefaultMode => self.default_mode,
            SettingId::PreviewWidth => self.preview_width,
            SettingId::RecentLimit => match self.recent_limit {
                15 => 1,
                30 => 2,
                _ => 0,
            },
            _ => 0,
        }
    }

    /// Cycle to the next choice (wrapping at the end), returning the new index.
    pub fn cycle_choice(&mut self, id: SettingId) -> Option<usize> {
        let choices = choice_labels(id)?;
        let next = (self.choice_index(id) + 1) % choices.len();
        self.set_choice(id, next);
        Some(next)
    }

    /// Set a choice directly; out-of-range indices are clamped.
    pub fn set_choice(&mut self, id: SettingId, index: usize) {
        let count = match choice_labels(id) {
            Some(labels) => labels.len(),
            None => return,
        };
        let index = index.min(count.saturating_sub(1));
        match id {
            SettingId::Theme => self.theme = index,
            SettingId::Language => self.language = index,
            SettingId::DefaultMode => self.default_mode = index,
            SettingId::PreviewWidth => self.preview_width = index,
            SettingId::RecentLimit => {
                self.recent_limit = [7usize, 15, 30][index.min(2)];
            }
            _ => {}
        }
    }

    /// Increment or decrement a stepper; returns the clamped value.
    pub fn step(&mut self, id: SettingId, delta: i32) -> Option<i32> {
        let SettingControl::Stepper { min, max } = control(id).control else {
            return None;
        };
        match id {
            SettingId::FontSize => {
                self.font_size = (self.font_size + delta).clamp(min, max);
                Some(self.font_size)
            }
            _ => None,
        }
    }

    /// Current value shown in the UI; `Info` rows use app state to build their text.
    pub fn value_text(&self, state: &AppState, id: SettingId) -> String {
        match id {
            SettingId::FontSize => self.font_size.to_string(),
            SettingId::VaultPath => {
                let path = state.vault_root.to_string_lossy();
                if path.is_empty() {
                    pl_i18n::tr("Not set")
                } else {
                    path.into_owned()
                }
            }
            SettingId::LlmBaseUrl => {
                if self.llm.base_url.is_empty() {
                    pl_i18n::tr("Not set")
                } else {
                    self.llm.base_url.clone()
                }
            }
            SettingId::LlmApiKey => {
                if self.llm.api_key.is_empty() {
                    pl_i18n::tr("Not set")
                } else {
                    "•".repeat(self.llm.api_key.chars().count().clamp(4, 16))
                }
            }
            SettingId::LlmModel => self.llm.model.clone(),
            SettingId::OpenSettingsShortcut => "Ctrl + ,".to_owned(),
            SettingId::SearchShortcut => "Ctrl + P".to_owned(),
            SettingId::ModeShortcut => "Ctrl + M".to_owned(),
            SettingId::Version => "v0.1.0".to_owned(),
            _ => choice_labels(id)
                .map(|labels| pl_i18n::tr(labels[self.choice_index(id).min(labels.len() - 1)]))
                .unwrap_or_else(|| {
                    if self.is_on(id) {
                        pl_i18n::tr("On")
                    } else {
                        pl_i18n::tr("Off")
                    }
                }),
        }
    }

    /// All fields in the config file, in a fixed order for JSON writing.
    pub fn fields(&self) -> Vec<(&'static str, SettingValue)> {
        vec![
            ("theme", SettingValue::Int(self.theme as i64)),
            ("language", SettingValue::Int(self.language as i64)),
            ("default_mode", SettingValue::Int(self.default_mode as i64)),
            ("auto_save", SettingValue::Bool(self.auto_save)),
            ("show_sidebar", SettingValue::Bool(self.show_sidebar)),
            ("show_chat", SettingValue::Bool(self.show_chat)),
            ("font_size", SettingValue::Int(i64::from(self.font_size))),
            (
                "preview_width",
                SettingValue::Int(self.preview_width as i64),
            ),
            (
                "show_line_numbers",
                SettingValue::Bool(self.show_line_numbers),
            ),
            ("word_wrap", SettingValue::Bool(self.word_wrap)),
            (
                "search_case_sensitive",
                SettingValue::Bool(self.search_case_sensitive),
            ),
            (
                "show_remote_images",
                SettingValue::Bool(self.show_remote_images),
            ),
            ("recent_limit", SettingValue::Int(self.recent_limit as i64)),
        ]
    }

    /// Restore settings from config fields; unknown keys and mismatched types are ignored.
    pub fn apply_field(&mut self, key: &str, value: SettingValue) -> bool {
        match key {
            "theme" => {
                let Some(value) = value.as_int() else {
                    return false;
                };
                self.theme = value.clamp(0, 1) as usize;
            }
            "language" => {
                let Some(value) = value.as_int() else {
                    return false;
                };
                self.language = value.clamp(0, 1) as usize;
            }
            "default_mode" => {
                let Some(value) = value.as_int() else {
                    return false;
                };
                self.default_mode = value.clamp(0, 2) as usize;
            }
            "auto_save" => {
                let Some(value) = value.as_bool() else {
                    return false;
                };
                self.auto_save = value;
            }
            "show_sidebar" => {
                let Some(value) = value.as_bool() else {
                    return false;
                };
                self.show_sidebar = value;
            }
            "show_chat" => {
                let Some(value) = value.as_bool() else {
                    return false;
                };
                self.show_chat = value;
            }
            "font_size" => {
                let Some(value) = value.as_int() else {
                    return false;
                };
                self.font_size = value.clamp(12, 24) as i32;
            }
            "preview_width" => {
                let Some(value) = value.as_int() else {
                    return false;
                };
                self.preview_width = value.clamp(0, 2) as usize;
            }
            "show_line_numbers" => {
                let Some(value) = value.as_bool() else {
                    return false;
                };
                self.show_line_numbers = value;
            }
            "word_wrap" => {
                let Some(value) = value.as_bool() else {
                    return false;
                };
                self.word_wrap = value;
            }
            "search_case_sensitive" => {
                let Some(value) = value.as_bool() else {
                    return false;
                };
                self.search_case_sensitive = value;
            }
            "show_remote_images" => {
                let Some(value) = value.as_bool() else {
                    return false;
                };
                self.show_remote_images = value;
            }
            "recent_limit" => {
                let Some(value) = value.as_int() else {
                    return false;
                };
                self.recent_limit = match value {
                    15 => 15,
                    30 => 30,
                    _ => 7,
                };
            }
            _ => return false,
        }
        true
    }
}

/// Look up static metadata by ID.
pub fn control(id: SettingId) -> SettingRow {
    ROWS.iter()
        .copied()
        .find(|row| row.id == id)
        .unwrap_or(ROWS[0])
}

fn choice_labels(id: SettingId) -> Option<&'static [&'static str]> {
    match control(id).control {
        SettingControl::Choice(labels) => Some(labels),
        _ => None,
    }
}

/// Interaction state of the settings panel. Closing keeps the category and values for next time.
#[derive(Debug, Clone)]
pub struct SettingsState {
    pub open: bool,
    pub category: SettingsCategory,
    /// Committed text in the search box.
    pub query: String,
    pub cursor: usize,
    pub selection: Option<TextSelection>,
    /// IME pre-edit text.
    pub preedit: String,
    pub scroll_y: i32,
    pub values: SettingsValues,
    /// Three text inputs in the AI settings.
    pub llm_base_url: TextField,
    pub llm_api_key: TextField,
    pub llm_model: TextField,
    /// Currently focused AI text input; the search box focus is managed by the shell's FocusState.
    pub focused_input: Option<SettingId>,
    /// AI text input currently being drag-selected.
    pub dragging_input: Option<SettingId>,
    /// Number of value changes, used by the app layer for persistence.
    pub revision: u64,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            open: false,
            category: SettingsCategory::General,
            query: String::new(),
            cursor: 0,
            selection: None,
            preedit: String::new(),
            scroll_y: 0,
            values: SettingsValues::default(),
            llm_base_url: TextField::new(String::new()),
            llm_api_key: TextField::new(String::new()),
            llm_model: TextField::new("gpt-4o-mini".to_owned()),
            focused_input: None,
            dragging_input: None,
            revision: 0,
        }
    }
}

impl SettingsState {
    pub fn open(&mut self) {
        self.open = true;
        self.cursor = self.query.len();
        self.selection = Some(TextSelection {
            anchor: 0,
            head: self.query.len(),
        });
        self.scroll_y = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.preedit.clear();
        self.focused_input = None;
        self.dragging_input = None;
        self.llm_base_url.preedit.clear();
        self.llm_api_key.preedit.clear();
        self.llm_model.preedit.clear();
    }

    pub fn select_category(&mut self, category: SettingsCategory) {
        self.category = category;
        self.query.clear();
        self.cursor = 0;
        self.selection = None;
        self.preedit.clear();
        self.scroll_y = 0;
    }

    pub fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Refresh the three inputs from the loaded LLM config.
    pub fn sync_llm_fields(&mut self) {
        let llm = self.values.llm.clone();
        self.llm_base_url = TextField::new(llm.base_url);
        self.llm_api_key = TextField::new(llm.api_key);
        self.llm_model = TextField::new(llm.model);
    }

    /// Find the text input for a setting.
    pub fn text_field(&self, id: SettingId) -> Option<&TextField> {
        match id {
            SettingId::LlmBaseUrl => Some(&self.llm_base_url),
            SettingId::LlmApiKey => Some(&self.llm_api_key),
            SettingId::LlmModel => Some(&self.llm_model),
            _ => None,
        }
    }

    pub fn text_field_mut(&mut self, id: SettingId) -> Option<&mut TextField> {
        match id {
            SettingId::LlmBaseUrl => Some(&mut self.llm_base_url),
            SettingId::LlmApiKey => Some(&mut self.llm_api_key),
            SettingId::LlmModel => Some(&mut self.llm_model),
            _ => None,
        }
    }

    /// Write the input's committed text back to config and mark it for persistence.
    pub fn commit_text_field(&mut self, id: SettingId) -> bool {
        let Some(field) = self.text_field(id) else {
            return false;
        };
        let value = field.text.clone();
        match id {
            SettingId::LlmBaseUrl => self.values.llm.base_url = value,
            SettingId::LlmApiKey => self.values.llm.api_key = value,
            SettingId::LlmModel => self.values.llm.model = value,
            _ => return false,
        }
        self.bump_revision();
        true
    }

    /// Ordered selection range in the search box.
    pub fn query_selection_range(&self) -> Option<(usize, usize)> {
        self.selection
            .map(|selection| (selection.start(), selection.end()))
    }

    /// Text shown in the search box, including uncommitted pre-edit.
    pub fn displayed_query(&self) -> String {
        if self.preedit.is_empty() {
            return self.query.clone();
        }
        let cursor = self.cursor.min(self.query.len());
        let mut value = self.query.clone();
        value.insert_str(cursor, &self.preedit);
        value
    }

    pub fn set_preedit(&mut self, value: String) {
        self.preedit = value;
    }

    pub fn commit_preedit(&mut self, value: &str) {
        self.preedit.clear();
        self.insert_text(value);
    }

    pub fn insert_text(&mut self, value: &str) {
        if value.is_empty() {
            return;
        }
        let (start, end) = self
            .query_selection_range()
            .unwrap_or((self.cursor, self.cursor));
        let start = clamp_char_boundary(&self.query, start);
        let end = clamp_char_boundary(&self.query, end);
        self.query.replace_range(start..end, value);
        self.cursor = start + value.len();
        self.selection = None;
        self.scroll_y = 0;
    }

    pub fn backspace(&mut self) {
        if let Some((start, end)) = self.query_selection_range() {
            self.query.replace_range(start..end, "");
            self.cursor = start;
            self.selection = None;
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let start = self.query[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0);
        self.query.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    pub fn delete_forward(&mut self) {
        if let Some((start, end)) = self.query_selection_range() {
            self.query.replace_range(start..end, "");
            self.cursor = start;
            self.selection = None;
            return;
        }
        if self.cursor >= self.query.len() {
            return;
        }
        let end = self.query[self.cursor..]
            .char_indices()
            .nth(1)
            .map(|(index, _)| self.cursor + index)
            .unwrap_or(self.query.len());
        self.query.replace_range(self.cursor..end, "");
    }

    pub fn move_cursor(&mut self, delta: isize) {
        self.selection = None;
        if delta >= 0 {
            for _ in 0..delta {
                if self.cursor >= self.query.len() {
                    break;
                }
                self.cursor += self.query[self.cursor..]
                    .chars()
                    .next()
                    .map(char::len_utf8)
                    .unwrap_or(1);
            }
        } else {
            for _ in 0..(-delta) {
                if self.cursor == 0 {
                    break;
                }
                self.cursor -= self.query[..self.cursor]
                    .chars()
                    .next_back()
                    .map(char::len_utf8)
                    .unwrap_or(1);
            }
        }
    }

    pub fn move_cursor_edge(&mut self, end: bool) {
        self.selection = None;
        self.cursor = if end { self.query.len() } else { 0 };
    }

    pub fn select_all(&mut self) {
        self.selection = Some(TextSelection {
            anchor: 0,
            head: self.query.len(),
        });
        self.cursor = self.query.len();
    }
}

/// Short path of the current notes vault, shown in the file settings row.
pub fn vault_label(path: &Path) -> String {
    let text = path.to_string_lossy();
    if text.is_empty() {
        pl_i18n::tr("Not set")
    } else {
        text.into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_have_unique_ids_and_stable_order() {
        let mut ids = std::collections::HashSet::new();
        for row in ROWS {
            assert!(ids.insert(row.id), "duplicate setting: {:?}", row.id);
        }
        assert_eq!(ROWS.len(), ids.len());
        assert_eq!(SettingsCategory::ALL.len(), 8);
    }

    #[test]
    fn values_round_trip_through_config_fields() {
        let mut values = SettingsValues::default();
        values.theme = 1;
        values.default_mode = 1;
        values.font_size = 20;
        values.auto_save = false;
        values.recent_limit = 30;
        let fields = values.fields();
        let mut restored = SettingsValues::default();
        for (key, value) in fields {
            assert!(restored.apply_field(key, value));
        }
        assert_eq!(restored, values);
        assert!(!restored.apply_field("unknown", SettingValue::Int(1)));
        assert!(!restored.apply_field("font_size", SettingValue::Bool(true)));
    }

    #[test]
    fn choice_and_stepper_clamp_to_metadata() {
        let mut values = SettingsValues::default();
        assert_eq!(values.choice_index(SettingId::Theme), 0);
        assert_eq!(values.cycle_choice(SettingId::Theme), Some(1));
        assert_eq!(values.cycle_choice(SettingId::Theme), Some(0));
        assert_eq!(values.choice_index(SettingId::DefaultMode), 2);
        assert_eq!(values.cycle_choice(SettingId::DefaultMode), Some(0));
        assert_eq!(values.view_mode(), ViewMode::Source);
        values.set_choice(SettingId::RecentLimit, 2);
        assert_eq!(values.recent_limit, 30);
        assert_eq!(values.step(SettingId::FontSize, 100), Some(24));
        assert_eq!(values.step(SettingId::FontSize, -100), Some(12));
        assert_eq!(values.step(SettingId::AutoSave, 1), None);
    }

    #[test]
    fn llm_text_fields_sync_to_values() {
        let mut state = SettingsState::default();
        state.values.llm.base_url = "https://api.example.com/v1".to_owned();
        state.sync_llm_fields();
        assert_eq!(
            state.text_field(SettingId::LlmBaseUrl).unwrap().text,
            "https://api.example.com/v1"
        );
        let model = state.text_field_mut(SettingId::LlmModel).unwrap();
        model.select_all();
        model.insert_text("deepseek-chat");
        assert!(state.commit_text_field(SettingId::LlmModel));
        assert_eq!(state.values.llm.model, "deepseek-chat");
        assert!(!state.commit_text_field(SettingId::FontSize));
    }

    #[test]
    fn text_field_edits_respect_utf8_boundaries() {
        let mut field = TextField::new("é€".to_owned());
        field.move_cursor(-1);
        field.insert_text("A");
        assert_eq!(field.text, "éA€");
        field.backspace();
        assert_eq!(field.text, "é€");
        field.select_all();
        field.insert_text("x");
        assert_eq!(field.text, "x");
    }

    #[test]
    fn text_field_click_and_drag_update_cursor_and_selection() {
        let mut field = TextField::new("deepseek-chat".to_owned());
        field.set_cursor(6, false);
        assert_eq!(field.cursor, 6);
        assert_eq!(field.selection, None);

        field.set_cursor(2, true);
        assert_eq!(field.cursor, 2);
        assert_eq!(field.selection_range(), Some((2, 6)));
        field.set_cursor(9, true);
        assert_eq!(field.selection_range(), Some((6, 9)));
        field.set_cursor(4, false);
        assert_eq!(field.selection, None);

        field.select_range(1, 5);
        assert_eq!(field.selection_range(), Some((1, 5)));
        assert_eq!(field.cursor, 5);
        assert_eq!(field.word_range_at(6), (0, 8));
    }

    #[test]
    fn text_field_clamps_click_offsets_to_utf8_boundaries() {
        let mut field = TextField::new("é€".to_owned());
        field.set_cursor(2, false);
        assert_eq!(field.cursor, 2);
        field.set_cursor(3, false);
        assert_eq!(field.cursor, 2);
        field.select_range(1, 3);
        assert_eq!(field.selection_range(), Some((0, 2)));
    }

    #[test]
    fn search_filters_rows_and_categories() {
        let mut state = AppState::default();
        state.settings.select_category(SettingsCategory::Shortcuts);
        assert!(visible_rows(&state)
            .iter()
            .all(|row| row.category == SettingsCategory::Shortcuts));
        state.settings.insert_text("font");
        let rows = visible_rows(&state);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, SettingId::FontSize);
        assert_eq!(group_rows(&rows).len(), 1);
    }
}
