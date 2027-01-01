//! pl-theme — Theme tokens: colors/fonts/spacing, integrated with rr-style
//!
//! See plumark.md for the layering plan.
//!
//! During the static-UI phase this centrally defines the dark color scheme and typography
//! constants needed for screenshots, so drawing modules no longer scatter hardcoded colors.

use rr_core::Color;
use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};

/// The application's color theme; dark is the existing default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    /// Fixed order in the settings panel, consistent with the label array.
    pub const ALL: [Self; 2] = [Self::Dark, Self::Light];

    /// Restores a theme from an index in configuration; out-of-range values map to dark.
    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Light,
            _ => Self::Dark,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Dark => 0,
            Self::Light => 1,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

static CURRENT_THEME: AtomicU8 = AtomicU8::new(0);

/// Switches the theme; the new colors are used on the very next draw, with no restart.
pub fn set_theme(theme: Theme) {
    CURRENT_THEME.store(theme.index() as u8, Ordering::Relaxed);
}

/// The current theme.
pub fn current_theme() -> Theme {
    Theme::from_index(CURRENT_THEME.load(Ordering::Relaxed) as usize)
}

/// Window background and the three-column panels.
pub const WINDOW: Color = Color::rgb(24, 26, 32);
pub const PANEL: Color = Color::rgb(28, 30, 36);
pub const ELEVATED: Color = Color::rgb(34, 37, 45);
pub const INPUT: Color = Color::rgb(38, 42, 52);

/// Borders, dividers, and the vertical line of quote blocks.
pub const BORDER: Color = Color::rgb(48, 52, 62);
pub const DIVIDER: Color = Color::rgb(55, 59, 70);
pub const QUOTE: Color = Color::rgb(74, 80, 96);

/// Text hierarchy.
pub const TEXT: Color = Color::rgb(245, 246, 248);
pub const TEXT_SECONDARY: Color = Color::rgb(205, 210, 222);
pub const TEXT_MUTED: Color = Color::rgb(135, 142, 158);
pub const TEXT_FAINT: Color = Color::rgb(105, 112, 128);

/// Icons and accent colors.
pub const ICON: Color = Color::rgb(170, 178, 196);
pub const ACCENT: Color = Color::rgb(123, 134, 232);
pub const SELECTION: Color = Color::rgb(92, 104, 214);
pub const SELECTION_DIM: Color = Color::rgb(62, 70, 122);
/// Selected background for the Journals/Calendar rows in the left navigation: more
/// restrained than a text selection, to avoid making the whole row too bright.
pub const SIDEBAR_SELECTION: Color = Color::rgb(58, 66, 106);
pub const SELECTION_TEXT: Color = Color::rgb(247, 248, 255);
/// Symmetric padding of the selection background above and below the glyph bounds.
pub const SELECTION_PADDING_Y: i32 = 2;
pub const CODE: Color = Color::rgb(224, 164, 108);
pub const LINK: Color = Color::rgb(112, 168, 220);
/// Task-list checkbox: the checked state uses the accent color, with the check mark
/// contrasting against the panel background; the unchecked state uses the secondary
/// text color for its outline.
pub const TASK_CHECKED: Color = ACCENT;
pub const TASK_CHECK: Color = WINDOW;
pub const TASK_BORDER: Color = TEXT_MUTED;

/// Search-hit backgrounds and the dialog scrim.
pub const SEARCH_HIGHLIGHT: Color = Color::rgba(240, 178, 72, 105);
pub const SEARCH_HIGHLIGHT_STRONG: Color = Color::rgba(255, 198, 96, 165);
pub const SCRIM: Color = Color::rgba(8, 10, 14, 135);

/// Interaction states and source-code tokens.
pub const CURSOR: Color = Color::rgb(186, 198, 232);
pub const HOVER: Color = Color::rgb(52, 58, 72);
/// Hover background of the window close button: uses the red of system window controls
/// to distinguish it from ordinary gray hovers.
pub const WINDOW_CLOSE_HOVER: Color = Color::rgb(196, 43, 28);
pub const ACTIVE: Color = Color::rgb(66, 74, 92);
pub const TOKEN_HEADING: Color = Color::rgb(123, 134, 232);
pub const TOKEN_BOLD: Color = Color::rgb(245, 246, 248);
pub const TOKEN_QUOTE: Color = Color::rgb(150, 158, 176);
pub const MESSAGE_USER: Color = Color::rgb(62, 70, 122);
pub const MESSAGE_ASSISTANT: Color = Color::rgb(38, 42, 52);
/// Chat composer background: follows the theme's input-panel color and changes
/// automatically with the light/dark theme.
pub const CHAT_COMPOSER_BG: Color = INPUT;
pub const SOURCE_GUTTER: Color = Color::rgb(20, 22, 28);

/// Scrollbars.
pub const SCROLL_TRACK: Color = Color::rgb(40, 43, 52);
pub const SCROLL_THUMB: Color = Color::rgb(102, 108, 122);
/// Scrollbar of the MEMORY file tree: close to the panel background to make it
/// less prominent.
pub const TREE_SCROLL_TRACK: Color = Color::rgb(30, 32, 39);
pub const TREE_SCROLL_THUMB: Color = Color::rgb(48, 52, 63);

/// Font sizes (the `Frame::text` baseline coordinates are maintained by the drawing side).
pub const FONT_TITLE: f32 = 30.0;
pub const FONT_SECTION: f32 = 26.0;
pub const FONT_SUBTITLE: f32 = 18.0;
pub const FONT_BODY: f32 = 16.0;
pub const FONT_NAV: f32 = 15.0;
pub const FONT_TAB: f32 = 14.0;
pub const FONT_META: f32 = 13.0;
pub const FONT_HINT: f32 = 14.0;

/// Body font size modified from the settings panel; 0 means not yet modified, so the
/// compile-time default is used.
static BODY_FONT_SIZE: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// Local font-size scaling: read-only Markdown in chat uses a smaller size, while
    /// the editing area is unaffected.
    static FONT_SCALE: Cell<f32> = const { Cell::new(1.0) };
}

/// Runs a drawing operation at the given font scale, restoring the previous scale afterward.
pub fn with_font_scale<R>(scale: f32, f: impl FnOnce() -> R) -> R {
    FONT_SCALE.with(|cell| {
        let previous = cell.replace(scale.max(0.1));
        let result = f();
        cell.set(previous);
        result
    })
}

/// The current font-size scale factor.
pub fn font_scale() -> f32 {
    FONT_SCALE.with(Cell::get)
}

/// Sets the body font size, shared by the editing area and the preview.
pub fn set_body_font_size(size: i32) {
    BODY_FONT_SIZE.store(size.clamp(12, 24) as u32, Ordering::Relaxed);
}

/// The current body font size; drawing and text measurement must always use the same result.
pub fn body_font_size() -> f32 {
    let base = {
        let size = BODY_FONT_SIZE.load(Ordering::Relaxed);
        if size == 0 {
            FONT_BODY
        } else {
            size as f32
        }
    };
    base * font_scale()
}

/// The current WYSIWYG line height, adjusted together with the local font scale.
pub fn wysiwyg_line_height() -> i32 {
    (WYSIWYG_LINE_HEIGHT as f32 * font_scale()).round().max(1.0) as i32
}

/// The current line height between wrapped or hard-broken lines inside one paragraph,
/// tighter than the block grid so separate paragraphs remain visually distinct.
pub fn wysiwyg_paragraph_line_height() -> i32 {
    (WYSIWYG_PARAGRAPH_LINE_HEIGHT as f32 * font_scale())
        .round()
        .max(1.0) as i32
}

/// Layout dimensions.
pub const SIDEBAR_WIDTH: i32 = 220;
pub const CHAT_WIDTH: i32 = 270;
/// Unified height of the top bar across the three columns; content is vertically
/// centered within it.
pub const TAB_BAR_HEIGHT: i32 = 46;
/// Offset of the top bar's vertical center relative to the top of the panel.
pub const TAB_BAR_CENTER: i32 = TAB_BAR_HEIGHT / 2;
/// Unified background-pill height for the top bar's tabs and mode-switch buttons.
pub const TAB_PILL_HEIGHT: i32 = 28;
pub const ROW_HEIGHT: i32 = 32;
pub const BODY_LINE_HEIGHT: i32 = 26;
pub const PADDING: i32 = 12;
pub const RADIUS: i32 = 6;
pub const TAB_RADIUS: i32 = 8;
pub const SOURCE_LINE_HEIGHT: i32 = 27;
pub const SOURCE_GUTTER_WIDTH: i32 = 34;
/// Distance from the first-line baseline in source mode to the top of the content area;
/// aligned with the Visual first-line baseline (28 + 30 - 6).
pub const SOURCE_TOP_PADDING: i32 = 52;
/// The editing area's left and right margins are fixed and do not change with the
/// window or column width.
pub const EDITOR_PADDING: i32 = 48;
/// Width occupied by the scrollbar, consistent with its hit-test area.
pub const SCROLLBAR_WIDTH: i32 = 14;
/// WYSIWYG body line height and the gap between the two columns.
pub const WYSIWYG_LINE_HEIGHT: i32 = 30;
/// Line height between consecutive lines of the same WYSIWYG paragraph.
pub const WYSIWYG_PARAGRAPH_LINE_HEIGHT: i32 = 24;
pub const SPLIT_DIVIDER_WIDTH: i32 = 10;
/// Rendered block backgrounds and grid lines.
pub const CODE_BLOCK_BG: Color = Color::rgb(24, 27, 34);
pub const TABLE_GRID: Color = Color::rgb(58, 63, 76);
pub const IMAGE_PLACEHOLDER: Color = Color::rgb(32, 36, 46);
pub const SPLIT_DIVIDER: Color = Color::rgb(62, 68, 84);
pub const FOCUS_PANE: Color = Color::rgb(72, 80, 104);

/// Calendar virtual-page colors: a neutral dark base, with the accent color used only
/// as a highlight for today and the selected state.
pub const CALENDAR_CELL: Color = ELEVATED;
pub const CALENDAR_OUTSIDE_CELL: Color = Color::rgb(31, 34, 43);
pub const CALENDAR_TODAY_CELL: Color = Color::rgb(49, 56, 88);
pub const CALENDAR_ACCENT: Color = ACCENT;
pub const CALENDAR_TEXT: Color = TEXT;
pub const CALENDAR_MUTED: Color = TEXT_MUTED;
pub const CALENDAR_SEGMENT: Color = INPUT;
pub const CALENDAR_SEGMENT_ACTIVE: Color = CALENDAR_TODAY_CELL;
pub const CALENDAR_HOVER: Color = Color::rgb(47, 53, 67);

/// Slash-command menu: translucent tints layered over `ELEVATED`, so badges and the
/// selected row match the accent palette in both dark and light themes.
pub const SLASH_BADGE_TEXT_BG: Color = Color::rgba(123, 134, 232, 42);
pub const SLASH_BADGE_LIST_BG: Color = Color::rgba(102, 196, 150, 40);
pub const SLASH_BADGE_LIST: Color = Color::rgb(116, 204, 164);
pub const SLASH_BADGE_ADVANCED_BG: Color = Color::rgba(224, 164, 108, 38);
pub const SLASH_SELECTED_BG: Color = Color::rgba(123, 134, 232, 48);

/// Light theme colors: correspond one-to-one with the Dark constants above, for
/// unified conversion in draw commands.
pub mod light {
    use rr_core::Color;

    /// Dimmed-light scale: backgrounds sit below pure white on a cool neutral ramp,
    /// following the industry "light dimmed" practice (GitHub Light Dimmed, Slack),
    /// which reduces glare while keeping the same relative lightness order as before.
    pub const WINDOW: Color = Color::rgb(244, 245, 248);
    pub const PANEL: Color = Color::rgb(248, 249, 251);
    pub const ELEVATED: Color = Color::rgb(239, 241, 245);
    pub const INPUT: Color = Color::rgb(232, 234, 240);
    pub const BORDER: Color = Color::rgb(205, 209, 219);
    pub const DIVIDER: Color = Color::rgb(217, 220, 228);
    pub const QUOTE: Color = Color::rgb(150, 158, 176);
    pub const TEXT: Color = Color::rgb(28, 32, 42);
    /// Shares the value with syntax-highlight PLAIN, to avoid mapping one dark value
    /// to two different light values.
    pub const TEXT_SECONDARY: Color = Color::rgb(60, 68, 86);
    pub const TEXT_MUTED: Color = Color::rgb(106, 114, 132);
    pub const TEXT_FAINT: Color = Color::rgb(138, 145, 160);
    pub const ICON: Color = Color::rgb(84, 94, 116);
    pub const ACCENT: Color = Color::rgb(58, 78, 190);
    pub const SELECTION: Color = Color::rgb(168, 182, 246);
    pub const SELECTION_DIM: Color = Color::rgb(214, 222, 250);
    pub const SIDEBAR_SELECTION: Color = Color::rgb(224, 230, 250);
    pub const SELECTION_TEXT: Color = Color::rgb(24, 30, 52);
    pub const CODE: Color = Color::rgb(154, 88, 30);
    pub const LINK: Color = Color::rgb(32, 98, 172);
    pub const SEARCH_HIGHLIGHT: Color = Color::rgba(255, 205, 90, 110);
    pub const SEARCH_HIGHLIGHT_STRONG: Color = Color::rgba(255, 190, 70, 170);
    pub const CURSOR: Color = Color::rgb(48, 64, 140);
    pub const HOVER: Color = Color::rgb(228, 231, 238);
    pub const WINDOW_CLOSE_HOVER: Color = Color::rgb(204, 48, 36);
    pub const ACTIVE: Color = Color::rgb(216, 222, 236);
    pub const TOKEN_QUOTE: Color = Color::rgb(104, 112, 130);
    /// Shares its dark value with SELECTION_DIM, and the light value is kept the same
    /// too, so value-based conversion cannot produce two different results.
    pub const MESSAGE_USER: Color = SELECTION_DIM;
    pub const CHAT_COMPOSER_BG: Color = INPUT;
    pub const SOURCE_GUTTER: Color = Color::rgb(238, 240, 244);
    pub const SCROLL_TRACK: Color = Color::rgb(235, 237, 242);
    pub const SCROLL_THUMB: Color = Color::rgb(168, 176, 192);
    pub const TREE_SCROLL_TRACK: Color = Color::rgb(243, 244, 247);
    pub const TREE_SCROLL_THUMB: Color = Color::rgb(198, 204, 216);
    pub const CODE_BLOCK_BG: Color = Color::rgb(236, 238, 243);
    pub const TABLE_GRID: Color = Color::rgb(198, 204, 216);
    pub const IMAGE_PLACEHOLDER: Color = Color::rgb(228, 231, 238);
    pub const SPLIT_DIVIDER: Color = Color::rgb(206, 212, 224);
    pub const FOCUS_PANE: Color = Color::rgb(194, 206, 236);
    pub const CALENDAR_OUTSIDE_CELL: Color = Color::rgb(245, 246, 249);
    pub const CALENDAR_TODAY_CELL: Color = Color::rgb(216, 224, 248);
    pub const CALENDAR_HOVER: Color = Color::rgb(226, 230, 240);
    pub const SLASH_BADGE_TEXT_BG: Color = Color::rgba(58, 78, 190, 28);
    pub const SLASH_BADGE_LIST_BG: Color = Color::rgba(30, 136, 92, 26);
    pub const SLASH_BADGE_LIST: Color = Color::rgb(28, 128, 88);
    pub const SLASH_BADGE_ADVANCED_BG: Color = Color::rgba(180, 110, 40, 26);
    pub const SLASH_SELECTED_BG: Color = Color::rgba(58, 78, 190, 30);

    /// Light-theme colors for pl-highlight syntax tokens.
    pub mod syntax {
        use rr_core::Color;

        pub const PLAIN: Color = super::TEXT_SECONDARY;
        pub const KEYWORD: Color = Color::rgb(124, 58, 170);
        pub const TYPE: Color = Color::rgb(0, 116, 116);
        pub const CONSTANT: Color = Color::rgb(150, 80, 20);
        pub const NUMBER: Color = Color::rgb(170, 84, 20);
        pub const STRING: Color = Color::rgb(28, 120, 52);
        pub const ESCAPE: Color = Color::rgb(160, 90, 30);
        pub const COMMENT: Color = Color::rgb(128, 136, 152);
        pub const FUNC: Color = Color::rgb(30, 90, 180);
        pub const VARIABLE: Color = Color::rgb(40, 48, 68);
        pub const PROPERTY: Color = Color::rgb(50, 96, 170);
        pub const OPERATOR: Color = Color::rgb(70, 80, 102);
        pub const PUNCTUATION: Color = Color::rgb(110, 118, 136);
        pub const INSERTED: Color = Color::rgb(26, 130, 60);
        pub const DELETED: Color = Color::rgb(176, 44, 44);
        pub const ERROR: Color = Color::rgb(190, 36, 36);
    }
}

/// Token values matching the pl-highlight dark palette, used as the source for
/// light-theme conversion.
mod dark_syntax {
    use rr_core::Color;

    pub const KEYWORD: Color = Color::rgb(187, 148, 233);
    pub const TYPE: Color = Color::rgb(94, 201, 199);
    pub const CONSTANT: Color = Color::rgb(229, 164, 108);
    pub const NUMBER: Color = Color::rgb(241, 170, 104);
    pub const STRING: Color = Color::rgb(163, 210, 130);
    pub const ESCAPE: Color = Color::rgb(226, 171, 124);
    pub const COMMENT: Color = Color::rgb(113, 122, 140);
    pub const FUNC: Color = Color::rgb(122, 172, 238);
    pub const VARIABLE: Color = Color::rgb(220, 224, 236);
    pub const PROPERTY: Color = Color::rgb(154, 182, 230);
    pub const OPERATOR: Color = Color::rgb(203, 210, 226);
    pub const PUNCTUATION: Color = Color::rgb(160, 168, 186);
    pub const INSERTED: Color = Color::rgb(126, 204, 140);
    pub const DELETED: Color = Color::rgb(226, 116, 116);
    pub const ERROR: Color = Color::rgb(240, 116, 116);
}

/// Applies the current theme to a color in a draw command; under the dark theme the
/// color is returned unchanged.
///
/// The UI still takes colors from the dark constants above everywhere; conversion is
/// applied uniformly just before rendering. This preserves the immediate-mode drawing
/// style while making a theme switch require only one atomic state change, taking
/// effect on the next frame.
pub fn resolve_color(color: Color) -> Color {
    resolve_color_for(current_theme(), color)
}

/// Color conversion for a specified theme, for tests and callers that do not depend
/// on global state.
pub fn resolve_color_for(theme: Theme, color: Color) -> Color {
    if theme == Theme::Dark {
        return color;
    }
    match color {
        WINDOW => light::WINDOW,
        PANEL => light::PANEL,
        ELEVATED => light::ELEVATED,
        INPUT => light::INPUT,
        BORDER => light::BORDER,
        DIVIDER => light::DIVIDER,
        QUOTE => light::QUOTE,
        TEXT => light::TEXT,
        TEXT_SECONDARY => light::TEXT_SECONDARY,
        TEXT_MUTED => light::TEXT_MUTED,
        TEXT_FAINT => light::TEXT_FAINT,
        ICON => light::ICON,
        ACCENT => light::ACCENT,
        SELECTION => light::SELECTION,
        // MESSAGE_USER and SELECTION_DIM share the same dark value, so they use this
        // single conversion.
        SELECTION_DIM => light::SELECTION_DIM,
        SIDEBAR_SELECTION => light::SIDEBAR_SELECTION,
        SELECTION_TEXT => light::SELECTION_TEXT,
        CODE => light::CODE,
        LINK => light::LINK,
        SEARCH_HIGHLIGHT => light::SEARCH_HIGHLIGHT,
        SEARCH_HIGHLIGHT_STRONG => light::SEARCH_HIGHLIGHT_STRONG,
        CURSOR => light::CURSOR,
        HOVER => light::HOVER,
        WINDOW_CLOSE_HOVER => light::WINDOW_CLOSE_HOVER,
        ACTIVE => light::ACTIVE,
        TOKEN_QUOTE => light::TOKEN_QUOTE,
        SOURCE_GUTTER => light::SOURCE_GUTTER,
        SCROLL_TRACK => light::SCROLL_TRACK,
        SCROLL_THUMB => light::SCROLL_THUMB,
        TREE_SCROLL_TRACK => light::TREE_SCROLL_TRACK,
        TREE_SCROLL_THUMB => light::TREE_SCROLL_THUMB,
        CODE_BLOCK_BG => light::CODE_BLOCK_BG,
        TABLE_GRID => light::TABLE_GRID,
        IMAGE_PLACEHOLDER => light::IMAGE_PLACEHOLDER,
        SPLIT_DIVIDER => light::SPLIT_DIVIDER,
        FOCUS_PANE => light::FOCUS_PANE,
        CALENDAR_OUTSIDE_CELL => light::CALENDAR_OUTSIDE_CELL,
        CALENDAR_TODAY_CELL => light::CALENDAR_TODAY_CELL,
        CALENDAR_HOVER => light::CALENDAR_HOVER,
        SLASH_BADGE_TEXT_BG => light::SLASH_BADGE_TEXT_BG,
        SLASH_BADGE_LIST_BG => light::SLASH_BADGE_LIST_BG,
        SLASH_BADGE_LIST => light::SLASH_BADGE_LIST,
        SLASH_BADGE_ADVANCED_BG => light::SLASH_BADGE_ADVANCED_BG,
        SLASH_SELECTED_BG => light::SLASH_SELECTED_BG,
        dark_syntax::KEYWORD => light::syntax::KEYWORD,
        dark_syntax::TYPE => light::syntax::TYPE,
        dark_syntax::CONSTANT => light::syntax::CONSTANT,
        dark_syntax::NUMBER => light::syntax::NUMBER,
        dark_syntax::STRING => light::syntax::STRING,
        dark_syntax::ESCAPE => light::syntax::ESCAPE,
        dark_syntax::COMMENT => light::syntax::COMMENT,
        dark_syntax::FUNC => light::syntax::FUNC,
        dark_syntax::VARIABLE => light::syntax::VARIABLE,
        dark_syntax::PROPERTY => light::syntax::PROPERTY,
        dark_syntax::OPERATOR => light::syntax::OPERATOR,
        dark_syntax::PUNCTUATION => light::syntax::PUNCTUATION,
        dark_syntax::INSERTED => light::syntax::INSERTED,
        dark_syntax::DELETED => light::syntax::DELETED,
        dark_syntax::ERROR => light::syntax::ERROR,
        _ => color,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_font_scale_only_affects_nested_draw() {
        let base = body_font_size();
        let base_line = wysiwyg_line_height();
        let base_paragraph_line = wysiwyg_paragraph_line_height();
        let scaled = with_font_scale(0.8, || {
            (
                body_font_size(),
                wysiwyg_line_height(),
                wysiwyg_paragraph_line_height(),
            )
        });
        assert!((scaled.0 - base * 0.8).abs() < 0.001);
        assert_eq!(scaled.1, (base_line as f32 * 0.8).round().max(1.0) as i32);
        assert_eq!(
            scaled.2,
            (base_paragraph_line as f32 * 0.8).round().max(1.0) as i32
        );
        assert!(base_paragraph_line < base_line);
        assert_eq!(body_font_size(), base);
        assert_eq!(wysiwyg_line_height(), base_line);
        assert_eq!(wysiwyg_paragraph_line_height(), base_paragraph_line);
    }

    #[test]
    fn dark_theme_keeps_original_palette() {
        assert_eq!(resolve_color_for(Theme::Dark, WINDOW), WINDOW);
        assert_eq!(resolve_color_for(Theme::Dark, TEXT), TEXT);
    }

    #[test]
    fn light_theme_maps_panel_and_text_colors() {
        assert_eq!(resolve_color_for(Theme::Light, WINDOW), light::WINDOW);
        assert_eq!(resolve_color_for(Theme::Light, PANEL), light::PANEL);
        assert_eq!(resolve_color_for(Theme::Light, TEXT), light::TEXT);
        assert_eq!(resolve_color_for(Theme::Light, ACCENT), light::ACCENT);
        assert_eq!(
            resolve_color_for(Theme::Light, CHAT_COMPOSER_BG),
            light::INPUT
        );
        assert_eq!(
            resolve_color_for(Theme::Light, Color::rgb(187, 148, 233)),
            light::syntax::KEYWORD
        );
        assert_eq!(
            resolve_color_for(Theme::Light, SLASH_SELECTED_BG),
            light::SLASH_SELECTED_BG
        );
        assert_eq!(
            resolve_color_for(Theme::Light, SLASH_BADGE_LIST),
            light::SLASH_BADGE_LIST
        );
    }

    #[test]
    fn light_theme_leaves_user_colors_untouched() {
        let user_color = Color::rgb(255, 0, 0);
        assert_eq!(resolve_color_for(Theme::Light, user_color), user_color);
        assert_eq!(resolve_color_for(Theme::Light, SCRIM), SCRIM);
    }

    #[test]
    fn theme_index_round_trips() {
        for theme in Theme::ALL {
            assert_eq!(Theme::from_index(theme.index()), theme);
        }
        assert_eq!(Theme::from_index(99), Theme::Dark);
    }
}
