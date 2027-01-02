//! pl-i18n — UI localization: language selection and runtime string translation.
//!
//! English is the source language used throughout the codebase. When the user
//! selects Chinese, [`tr`] maps those English source strings to their Chinese
//! equivalents. The active language is stored in a thread-local cell so it can
//! be set once per frame without threading a parameter through every draw call.
//!
//! See plumark.md for the layering plan.

use std::cell::Cell;

/// Interface language. English is the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    #[default]
    English,
    Chinese,
}

impl Language {
    /// Language index used by the settings choice control (0 = English, 1 = Chinese).
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Chinese,
            _ => Self::English,
        }
    }

    /// The index persisted in the settings file.
    pub fn index(self) -> usize {
        match self {
            Self::English => 0,
            Self::Chinese => 1,
        }
    }

    /// Native display name of the language.
    pub fn label(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Chinese => "中文",
        }
    }
}

thread_local! {
    static ACTIVE: Cell<Language> = const { Cell::new(Language::English) };
}

/// Set the language used for the current thread (typically once per frame).
pub fn set_language(language: Language) {
    ACTIVE.with(|cell| cell.set(language));
}

/// Return the language used for the current thread.
pub fn language() -> Language {
    ACTIVE.with(|cell| cell.get())
}

/// Translate an English source string into the active language.
///
/// Unknown strings are returned unchanged, so identifiers and user content
/// never get corrupted by a missing translation.
pub fn tr(source: &str) -> String {
    if language() == Language::Chinese {
        lookup(source)
            .map(str::to_owned)
            .unwrap_or_else(|| source.to_owned())
    } else {
        source.to_owned()
    }
}

/// Translate a template containing a single `{}` placeholder and fill it.
pub fn tr1(source: &'static str, arg: impl std::fmt::Display) -> String {
    tr(source).replacen("{}", &arg.to_string(), 1)
}

/// Translate a template containing two `{}` placeholders and fill them.
pub fn tr2(
    source: &'static str,
    first: impl std::fmt::Display,
    second: impl std::fmt::Display,
) -> String {
    let translated = tr(source);
    translated
        .replacen("{}", &first.to_string(), 1)
        .replacen("{}", &second.to_string(), 1)
}

/// English source string to Chinese translation.
fn lookup(source: &str) -> Option<&'static str> {
    Some(match source {
        // Settings navigation
        "General" => "通用",
        "Appearance" => "外观",
        "Editor" => "编辑器",
        "Markdown" => "Markdown",
        "Files" => "文件",
        "Shortcuts" => "快捷键",
        "AI / Agent" => "AI / Agent",
        "About" => "关于",

        // Settings dialog chrome
        "Search settings" => "搜索设置",
        "Search Results" => "搜索结果",
        "Settings" => "设置",
        "No matching settings" => "没有匹配的设置项",

        // Settings sections
        "Theme" => "主题",
        "Startup & Layout" => "启动与布局",
        "Font" => "字体",
        "Preview" => "预览",
        "Source Editing" => "源码编辑",
        "Search" => "搜索",
        "Recent Files" => "最近文件",
        "Vault" => "笔记目录",
        "Panels" => "面板",
        "Editing" => "编辑",
        "Model API" => "模型接口",
        "Plumark" => "Plumark",

        // Settings titles
        "Color Theme" => "配色主题",
        "Default View" => "默认视图",
        "Auto Save" => "自动保存",
        "Show Sidebar" => "显示侧栏",
        "Show Right Panel" => "显示右栏",
        "Body Font Size" => "正文字号",
        "Body Width" => "正文宽度",
        "Line Numbers" => "行号",
        "Word Wrap" => "自动折行",
        "Case Sensitive" => "区分大小写",
        "Remote Images" => "网络图片",
        "Keep Count" => "保留数量",
        "Current Directory" => "当前目录",
        "Open Settings" => "打开设置",
        "Cross-Document Search" => "跨文档搜索",
        "Switch Editing Mode" => "切换编辑模式",
        "Base URL" => "接口地址",
        "API Key" => "API Key",
        "Model Name" => "模型名称",
        "Version" => "版本",
        "Interface Language" => "界面语言",

        // Settings descriptions
        "Switch between dark and light color schemes; applies to the whole UI immediately" => "切换深色与浅色配色，立即应用于整个界面",
        "Editing mode used when opening a note; can also be changed from the toolbar" => "打开笔记时使用的编辑模式，也可通过工具栏随时切换",
        "Write changes to disk when switching documents or tabs; when off, changes are kept only for this session" => "切换文档或标签时写回磁盘，关闭后仅在本次会话中保留修改",
        "Show the file tree, Journals and Calendar entries on the left" => "在左侧展示文件树、Journals 与 Calendar 入口",
        "Show the assistant chat and related notes panel on the right" => "在右侧展示助手聊天与关联笔记面板",
        "Markdown body font size in the editor and preview" => "编辑区与预览区的 Markdown 正文字号",
        "Maximum width of the WYSIWYG preview; body is centered on wide screens" => "所见即所得预览区域的最大宽度，宽屏下正文居中",
        "Show line numbers on the left of the source editor" => "在源码编辑区左侧显示行号",
        "Wrap source lines wider than the editor without changing the file content" => "源码超过编辑区宽度时折行显示，不影响文件实际内容",
        "Match case in Ctrl+P full-text search" => "Ctrl+P 全文搜索时区分英文大小写",
        "Render http/https images in Markdown; show alt text when off" => "渲染 Markdown 中的 http/https 图片，关闭后显示替代文字",
        "Number of recent files kept in the sidebar RECENT group and config file" => "侧栏 RECENT 分组与配置文件中保留的最近文件条数",
        "Plumark scans Markdown notes and saves journals in this directory" => "Plumark 从该目录扫描 Markdown 笔记并保存日志",
        "Open this settings panel from any editing state" => "在任何编辑状态下打开本设置面板",
        "Open the search dialog; enter a keyword to jump to matches" => "打开搜索对话框，输入关键词跳转命中位置",
        "Cycle in the order Source -> Split -> WYSIWYG" => "按 源码 → 双栏 → 所见即所得 的顺序循环切换",
        "Root URL of an OpenAI-compatible service, e.g. https://api.deepseek.com/v1" => "OpenAI 兼容服务的根地址，如 https://api.deepseek.com/v1",
        "Stored only in local config/llm.json; never share this file" => "仅保存在本地 config/llm.json，请勿分享该文件",
        "e.g. gpt-4o-mini or deepseek-chat; must support Function Calling" => "例如 gpt-4o-mini 或 deepseek-chat，需支持 Function Calling",
        "A local Markdown notes app built on the in-house RustRaster CPU rendering engine" => "基于 RustRaster 自研 CPU 渲染引擎的本地 Markdown 笔记应用",
        "Choose the UI language; takes effect immediately" => "选择界面语言，切换后立即生效",

        // Settings choice values
        "Dark" => "深色",
        "Light" => "浅色",
        "Source" => "源码",
        "Split" => "双栏",
        "Visual" => "所见即所得",
        "Standard" => "标准",
        "Wide" => "宽屏",
        "Full" => "全宽",
        "Chinese" => "中文",
        "On" => "开",
        "Off" => "关",
        "Not set" => "未设置",

        // Sidebar
        "Empty folder" => "空文件夹",

        // Tab context menu
        "Close" => "关闭",
        "Close All" => "关闭所有",
        "Close Others" => "关闭其他",
        "Close Right" => "关闭右侧",
        "Close Left" => "关闭左侧",
        "Copy Relative Path" => "复制相对路径",
        "Copy Path" => "复制路径",
        "Current" => "当前",

        // Block handle menu
        "Convert to" => "转化为",
        "Delete" => "删除",
        "Copy" => "复制",
        "Add Below" => "在下方添加",
        "Body" => "正文",
        "Heading 1" => "标题 1",
        "Heading 2" => "标题 2",
        "Heading 3" => "标题 3",
        "Bullet List" => "无序列表",
        "Ordered List" => "有序列表",
        "Task List" => "任务列表",
        "Quote" => "引用",
        "Code Block" => "代码块",

        // Context menu
        "Undo" => "撤销",
        "Redo" => "重做",
        "Cut" => "剪切",
        "Paste" => "粘贴",
        "Select All" => "全选",

        // Canvas context menu
        "Copy as PNG" => "复制为 PNG",
        "Copy as SVG" => "复制为 SVG",
        "Select all" => "全选",
        "Show grid" => "显示网格",
        "Snap to objects" => "吸附到对象",

        // Context menu table operations
        "Insert Row Above" => "上方插入行",
        "Insert Row Below" => "下方插入行",
        "Insert Column Left" => "左侧插入列",
        "Insert Column Right" => "右侧插入列",
        "Delete Row" => "删除行",
        "Delete Column" => "删除列",

        // Selection toolbar
        "Bold" => "加粗",
        "Italic" => "斜体",
        "Strikethrough" => "删除线",
        "Inline Code" => "行内代码",
        "Link" => "链接",

        // Tree menu
        "New File" => "新建文件",
        "New Folder" => "新建文件夹",
        "Rename" => "重命名",

        // Link dialog
        "Open Link" => "打开链接",
        "Edit Link" => "编辑链接",
        "Copy Address" => "复制地址",
        "Remove Link" => "移除链接",
        "Display Text" => "显示文字",
        "Link Address" => "链接地址",
        "Cancel" => "取消",
        "Save" => "保存",

        // Search dialog
        "Filename Match" => "文件名匹配",
        "Enter a keyword to search all documents…" => "输入关键词，搜索所有文档…",
        "No recently opened files" => "暂无最近打开的文件",
        "No matching filenames or document content" => "未找到匹配的文件名或文档内容",
        "Searching…" => "正在搜索…",
        "Filename" => "文件名",
        "↑↓ Select   Enter Open   Esc Close" => "↑↓ 选择   Enter 跳转   Esc 关闭",
        "{} recent files" => "{} 个最近文件",
        "{} results" => "{} 个结果",
        "Body · Line {}" => "正文 · 行 {}",

        // Emoji picker
        "↑↓ Select   ←→ Move cursor   Enter Insert   Esc Close" => "↑↓ 选择   ←→ 移动光标   Enter 插入   Esc 关闭",

        // Chat panel
        "Q&A mode only reads notes and never modifies files. Try: \"Summarize my recent notes\" or \"Which notes mention tasks?\"" => "问答模式只读取笔记， 不会修改文件。 试试： \"总结我最近的笔记\" 或 \"哪些笔记提到了待办？\"",
        "Agent mode can read and modify notes. Try: \"Create a to-do list for this week\" or \"Add meeting minutes to the weekly report\"" => "Agent 模式可以读取并修改笔记。 试试： \"创建一篇本周待办清单\" 或 \"把会议纪要补充到周报\"",
        "Reading notes and running the task…" => "正在读取笔记并执行任务…",
        "Request failed. Check the configuration or try again later" => "请求失败，请检查配置或稍后重试",
        "{} tool actions" => "{} 个工具操作",
        "Q&A mode: questions only read notes" => "问答模式：提问只会读取笔记",
        "Agent mode: questions may modify notes" => "Agent 模式：提问并允许修改笔记",
        "Q&A" => "问答",

        // Slash-command menu
        "Filter blocks..." => "筛选块...",
        "BASIC BLOCKS" => "基础块",
        "ADVANCED" => "高级",
        "Text" => "文本",
        "Plain paragraph" => "普通段落",
        "Large section heading" => "大节标题",
        "Medium section heading" => "中节标题",
        "Small section heading" => "小节标题",
        "Bulleted list" => "无序列表",
        "Simple bulleted list" => "简单的项目符号列表",
        "Numbered list" => "有序列表",
        "Ordered list with numbers" => "带数字的有序列表",
        "To-do" => "待办",
        "Task with a checkbox" => "带复选框的任务",
        "Capture a quotation" => "摘录一段引文",
        "Code" => "代码",
        "Code with syntax highlighting" => "带语法高亮的代码块",
        "Divider" => "分割线",
        "Visually separate sections" => "在视觉上分隔内容",
        "Table" => "表格",
        "Organize data in rows and columns" => "按行和列组织数据",
        "No matching blocks" => "没有匹配的块",
        "↑↓ to navigate · Enter to insert · Esc to dismiss" => "↑↓ 选择 · Enter 插入 · Esc 关闭",

        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_is_the_default_language() {
        set_language(Language::English);
        assert_eq!(language(), Language::English);
        assert_eq!(tr("General"), "General");
        assert_eq!(Language::from_index(0), Language::English);
        assert_eq!(Language::from_index(1), Language::Chinese);
        assert_eq!(Language::English.index(), 0);
        assert_eq!(Language::Chinese.index(), 1);
    }

    #[test]
    fn chinese_translates_known_strings_and_preserves_unknown() {
        set_language(Language::Chinese);
        assert_eq!(tr("General"), "通用");
        assert_eq!(tr("Save"), "保存");
        assert_eq!(tr("No matching settings"), "没有匹配的设置项");
        assert_eq!(tr("Some user content"), "Some user content");
        assert_eq!(tr1("{} results", 7), "7 个结果");
        // tr2 translates the template, not the arguments; an unknown template
        // is preserved and both placeholders are still filled.
        assert_eq!(tr2("{} · {}", "Body", 3), "Body · 3");
        set_language(Language::English);
    }
}
