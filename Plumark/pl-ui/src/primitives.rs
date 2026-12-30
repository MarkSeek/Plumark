//! Common drawing primitives: engine re-exports plus application-specific icon and style helpers.
//!
//! Generic drawing lives in `rr-widget::primitives`; icons come from SVGs in `assets/icons` and
//! are rasterized by the `icons` module before drawing. Shared application-level presets live
//! here so dialogs, menus, and inputs keep a consistent look.

use crate::icons::{self, Icon};
use pl_core::{AppState, PANEL_INSET, SIDEBAR_X};
use rr_core::{Color, RectI, WidgetId};
use rr_frame::Frame;
use rr_widget::{
    ButtonStyle, DialogStyle, MenuStyle, PopupPlacement, ScrollbarStyle, TextInputMode,
    TextInputStyle,
};

pub use rr_widget::{
    approx_text_width, approx_wrap_text as wrap_text, dot, ellipsize_text, ellipsize_text_measured,
    hline, ink_baseline, outlined_panel, panel, rich_text_measured, text, vline,
};

/// Standard scrollbar appearance shared by lists and editors.
pub const STANDARD_SCROLLBAR: ScrollbarStyle = ScrollbarStyle {
    track: pl_theme::SCROLL_TRACK,
    thumb: pl_theme::SCROLL_THUMB,
    thin: false,
};

/// Shared style of the application's standard popup menus, parameterized by row geometry.
pub fn menu_style(item_height: i32, separator_height: i32, baseline_offset: i32) -> MenuStyle {
    MenuStyle {
        padding: 4,
        item_height,
        separator_height,
        separator_inset: 6,
        item_inset: 4,
        item_radius: 4,
        panel_radius: 6,
        baseline_offset,
        label_x: 9,
        font_size: pl_theme::FONT_HINT,
        fill: pl_theme::ELEVATED,
        border: pl_theme::BORDER,
        hover_fill: pl_theme::ACTIVE,
        separator_color: pl_theme::BORDER,
        trailing_right_padding: 18,
        trailing_slack: 14,
        leading_x: 8,
        leading_y: (item_height - 14) / 2,
        leading_size: 14,
    }
}

/// Shared shell appearance of modal dialogs; callers pass their own body hit ID.
pub fn dialog_style(shell_hit: Option<WidgetId>) -> DialogStyle {
    DialogStyle {
        scrim: pl_theme::SCRIM,
        shadow: Color::rgba(0, 0, 0, 110),
        shadow_offset: (3, 4),
        radius: 10,
        fill: pl_theme::ELEVATED,
        border: pl_theme::BORDER,
        shell_hit,
    }
}

/// Logical-pixel canvas of the whole window, used for dialogs and popup placement.
pub fn canvas_rect(state: &AppState) -> RectI {
    RectI::new(0, 0, state.canvas_width(), state.canvas_height())
}

/// Place a popup near `anchor` inside the canvas, flipping left/up at the edges.
pub fn popup_rect(state: &AppState, anchor: (i32, i32), size: (i32, i32)) -> RectI {
    rr_widget::place_popup(canvas_rect(state), anchor, size, PopupPlacement::FlipXY)
}

/// Common single-line text input style; callers override geometry or colors with struct update syntax.
pub fn input_style(
    font_size: f32,
    line_height: i32,
    padding: i32,
    baseline_offset: Option<i32>,
    placeholder: Option<String>,
    left_inset: i32,
) -> TextInputStyle {
    TextInputStyle {
        font_size,
        line_height,
        padding,
        radius: 0,
        mode: TextInputMode::SingleLine,
        secret: false,
        placeholder,
        fill: None,
        border: None,
        text_color: pl_theme::TEXT,
        selection_color: pl_theme::SELECTION_DIM,
        selection_text_color: pl_theme::TEXT,
        caret_color: pl_theme::CURSOR,
        placeholder_color: pl_theme::TEXT_MUTED,
        baseline_offset,
        left_inset,
        right_inset: 6,
    }
}

/// Transparent toolbar button with an active hover/pressed highlight.
pub fn toolbar_button_style(font_size: f32) -> ButtonStyle {
    ButtonStyle {
        radius: 5,
        fill: Color::TRANSPARENT,
        hover_fill: pl_theme::ACTIVE,
        pressed_fill: pl_theme::ACTIVE,
        text_color: pl_theme::TEXT_SECONDARY,
        hover_text_color: pl_theme::TEXT,
        pressed_text_color: pl_theme::TEXT,
        font_size,
    }
}

/// Draw the standard `×` close button of a modal dialog and register its hit region.
pub fn draw_close_button(frame: &mut Frame, rect: RectI, id: WidgetId, font_size: f32) {
    frame.round_rect(rect, 5, pl_theme::HOVER);
    text(
        frame,
        rect.x + 8,
        rect.y + 18,
        "×",
        font_size,
        pl_theme::TEXT_SECONDARY,
    );
    frame.hit_rect(id, rect);
}

/// Top y coordinate for vertically centering an element within the unified top bar.
pub fn top_bar_y(panel_y: i32, element_height: i32) -> i32 {
    panel_y + pl_theme::TAB_BAR_CENTER - element_height / 2
}

/// Left edge of the icon shared by sidebar navigation rows and RECENT/MEMORY subitems; the collapse/expand button icon aligns to it.
pub const ROW_ICON_X: i32 = 22;

/// Vertical margin of the sidebar collapse/expand button relative to the top of the panel.
const SIDEBAR_TOGGLE_Y_MARGIN: i32 = 10;

/// Horizontal position of the collapse/expand button: the icon is centered inside the button, so the position is derived to align the icon's left edge with `ROW_ICON_X` in the sidebar.
const SIDEBAR_TOGGLE_X: i32 = SIDEBAR_X + ROW_ICON_X - (TOOL_BUTTON_SIZE - TOOL_ICON_SIZE) / 2;

/// Fixed logical-pixel coordinates of the sidebar collapse/expand button, shared before and after collapsing to prevent the icon from shifting after a click.
pub fn sidebar_toggle_rect() -> RectI {
    RectI::new(
        SIDEBAR_TOGGLE_X,
        PANEL_INSET + SIDEBAR_TOGGLE_Y_MARGIN,
        TOOL_BUTTON_SIZE,
        TOOL_BUTTON_SIZE,
    )
}

/// Magnifying glass icon.
pub fn search_icon(frame: &mut Frame, x: i32, y: i32, color: Color) {
    icons::draw(frame, Icon::Search, x, y, 17, color);
}

/// Side length of file icons in the file tree, one size smaller than navigation row icons; an even number keeps the icon center on a whole pixel.
pub const TREE_FILE_ICON_SIZE: i32 = 14;
/// Offset of the inline icon in a file tree row relative to the row top, aligning the icon center precisely with the row center and the text ink center.
pub const TREE_FILE_ICON_Y_OFFSET: i32 = (pl_core::TREE_ROW_HEIGHT - TREE_FILE_ICON_SIZE) / 2;

/// File outline icon.
pub fn file_icon(frame: &mut Frame, x: i32, y: i32, color: Color) {
    icons::draw(frame, Icon::File, x, y, 16, color);
}

/// File icon in the file tree, smaller than the navigation row icon.
pub fn tree_file_icon(frame: &mut Frame, x: i32, y: i32, color: Color) {
    icons::draw(frame, Icon::File, x, y, TREE_FILE_ICON_SIZE, color);
}

/// Folder outline icon.
pub fn folder_icon(frame: &mut Frame, x: i32, y: i32, color: Color) {
    icons::draw(frame, Icon::Folder, x, y, 16, color);
}

/// Chevron arrow; points down when `down` is true, otherwise points right.
pub fn chevron(frame: &mut Frame, x: i32, y: i32, color: Color, down: bool) {
    let icon = if down {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    icons::draw(frame, icon, x, y, 11, color);
}

/// Hit region and icon size of top-bar tool buttons.
pub const TOOL_BUTTON_SIZE: i32 = 26;
pub const TOOL_ICON_SIZE: i32 = 16;

/// Draw an icon without a background frame, centered in the button's hit region.
pub fn tool_button(frame: &mut Frame, rect: RectI, icon: Icon, color: Color) {
    icons::draw_centered(
        frame,
        icon,
        RectI::new(
            rect.x + (rect.width - TOOL_ICON_SIZE) / 2,
            rect.y + (rect.height - TOOL_ICON_SIZE) / 2,
            TOOL_ICON_SIZE,
            TOOL_ICON_SIZE,
        ),
        TOOL_ICON_SIZE,
        color,
    );
}

/// Send icon.
pub fn send_icon(frame: &mut Frame, x: i32, y: i32, color: Color) {
    icons::draw(frame, Icon::Send, x, y, 16, color);
}

/// Chat bubble icon.
pub fn chat_icon(frame: &mut Frame, x: i32, y: i32, color: Color) {
    icons::draw(frame, Icon::ChatBubble, x, y, 16, color);
}

/// Related/two-card icon.
pub fn related_icon(frame: &mut Frame, x: i32, y: i32, color: Color) {
    icons::draw(frame, Icon::Related, x, y, 18, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uppercase_label_width_matches_rendered_width_closely() {
        // Segoe UI 13px measures "OUTLINE" at about 51.4px, so the estimate must not be much smaller,
        // otherwise the count badge drawn right after the label will overlap the last letter.
        let width = approx_text_width("OUTLINE", pl_theme::FONT_META);
        assert!(
            (48.0..=56.0).contains(&width),
            "OUTLINE width estimate should be close to the actual rendered width, got {width}"
        );
    }

    #[test]
    fn input_style_defaults_match_single_line_inputs() {
        let style = input_style(13.0, 19, 10, Some(19), Some("Search".to_owned()), 25);
        assert_eq!(style.mode, TextInputMode::SingleLine);
        assert_eq!(style.radius, 0);
        assert_eq!(style.text_color, pl_theme::TEXT);
        assert_eq!(style.selection_color, pl_theme::SELECTION_DIM);
        assert_eq!(style.caret_color, pl_theme::CURSOR);
        assert_eq!(style.right_inset, 6);
        assert_eq!(style.placeholder.as_deref(), Some("Search"));
    }

    #[test]
    fn popup_and_dialog_helpers_stay_inside_canvas() {
        let mut state = AppState::default();
        state.resize(800, 600);
        let canvas = canvas_rect(&state);
        let popup = popup_rect(&state, (790, 590), (100, 40));
        assert!(popup.right() <= canvas.right() && popup.bottom() <= canvas.bottom());
        let dialog = rr_widget::place_dialog(canvas, (420, 208), 3);
        assert_eq!(dialog.x, (800 - 420) / 2);
        assert_eq!(dialog.y, (600 - 208) / 3);
    }
}
