//! Common drawing primitives: text, separators, icons, and scrollbars.
//!
//! Icons come from SVGs in `assets/icons` and are rasterized by the `icons` module before drawing.

use crate::icons::{self, Icon};
use pl_core::{AppState, PANEL_INSET, SIDEBAR_X};
use rr_core::{Color, RectI, WidgetId};
use rr_frame::Frame;

pub use pl_core::text_layout::{approx_text_width, wrap_text};

/// Draw a line of text at baseline_y.
pub fn text(
    frame: &mut Frame,
    x: i32,
    baseline_y: i32,
    value: impl Into<String>,
    font_size: f32,
    color: Color,
) {
    frame.text(x, baseline_y, value, font_size, color, None);
}

/// Color a line of text segment by segment, returning the cumulative width.
pub fn rich_text(
    frame: &mut Frame,
    x: i32,
    baseline_y: i32,
    segments: &[(&str, Color)],
    font_size: f32,
) -> i32 {
    let mut advance = 0.0;
    for (value, color) in segments {
        text(
            frame,
            x + advance as i32,
            baseline_y,
            *value,
            font_size,
            *color,
        );
        advance += approx_text_width(value, font_size);
    }
    advance as i32
}

pub fn hline(frame: &mut Frame, x: i32, y: i32, width: i32, color: Color) {
    if width > 0 {
        frame.line(x, y, x + width, y, 1, color);
    }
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

pub fn vline(frame: &mut Frame, x: i32, y: i32, height: i32, color: Color) {
    if height > 0 {
        frame.line(x, y, x, y + height, 1, color);
    }
}

pub fn panel(frame: &mut Frame, rect: RectI, color: Color, radius: i32) {
    frame.round_rect(rect, radius, color);
}

/// Rounded panel with a 1px stroke: draw the outer frame first, then fill the inset area.
pub fn outlined_panel(frame: &mut Frame, rect: RectI, radius: i32, fill: Color, stroke: Color) {
    if rect.width < 2 || rect.height < 2 {
        frame.round_rect(rect, radius, fill);
        return;
    }
    frame.round_rect(rect, radius, stroke);
    frame.round_rect(
        RectI::new(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2),
        (radius - 1).max(0),
        fill,
    );
}

pub fn dot(frame: &mut Frame, x: i32, y: i32, diameter: i32, color: Color) {
    frame.round_rect(RectI::new(x, y, diameter, diameter), diameter / 2, color);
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

/// AI/assistant icon.
pub fn spark_icon(frame: &mut Frame, x: i32, y: i32, color: Color) {
    icons::draw(frame, Icon::Spark, x, y, 16, color);
}

/// Three-dot "more" icon.
pub fn dots_icon(frame: &mut Frame, x: i32, y: i32, color: Color) {
    icons::draw(frame, Icon::More, x, y - 4, 16, color);
}

/// Plus icon.
pub fn plus_icon(frame: &mut Frame, x: i32, y: i32, color: Color) {
    icons::draw(frame, Icon::Plus, x, y, 16, color);
}

/// Hit region and icon size of top-bar tool buttons.
pub const TOOL_BUTTON_SIZE: i32 = 26;
pub const TOOL_ICON_SIZE: i32 = 16;

/// Draw the hover background when the mouse is over a button; call this before drawing the icon.
pub fn hover_background(frame: &mut Frame, rect: RectI, state: &AppState, id: WidgetId) {
    if state.is_hovered(id) {
        frame.round_rect(rect, pl_theme::RADIUS, pl_theme::HOVER);
    }
}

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

/// Static scrollbar: track and thumb at the top.
pub fn scrollbar(
    frame: &mut Frame,
    x: i32,
    y: i32,
    height: i32,
    thumb_y: i32,
    thumb_height: i32,
    track: Color,
    thumb: Color,
) {
    frame.rect(RectI::new(x, y, 4, height), track);
    frame.round_rect(RectI::new(x - 1, thumb_y, 6, thumb_height), 3, thumb);
}

/// Thin scrollbar for lists where the scrollbar should be visually subdued, such as the MEMORY file tree.
pub fn thin_scrollbar(
    frame: &mut Frame,
    x: i32,
    y: i32,
    height: i32,
    thumb_y: i32,
    thumb_height: i32,
    track: Color,
    thumb: Color,
) {
    frame.rect(RectI::new(x, y, 2, height), track);
    frame.round_rect(RectI::new(x - 1, thumb_y, 3, thumb_height), 1, thumb);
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

/// Text insertion caret.
pub fn caret(frame: &mut Frame, x: i32, top: i32, bottom: i32, color: Color) {
    frame.line(x, top, x, bottom, 1, color);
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
}
