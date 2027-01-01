//! Link interaction overlays: the floating toolbar and edit dialog shown when the cursor is inside link text.
//!
//! Both the toolbar and dialog are drawn in logical pixel coordinates, with hit regions registered last to ensure they sit above the editing area.

use pl_core::{ids, AppState, LinkEditField};
use rr_core::{Color, RectI, WidgetId};
use rr_frame::Frame;
use rr_text::TextMeasurer;
use rr_widget::{
    draw_button as widget_button, draw_dialog_shell, outlined_text_input, ButtonStyle,
    OutlinedInputStyle, TextInputStyle,
};

use crate::icons::{self, Icon};
use crate::primitives::{
    approx_text_width, canvas_rect, dialog_style, input_style, outlined_panel, text,
    toolbar_button_style, vline,
};

const DIALOG_WIDTH: i32 = 420;
const DIALOG_HEIGHT: i32 = 208;
const INPUT_HEIGHT: i32 = 34;
const BUTTON_HEIGHT: i32 = 30;
const FONT: f32 = pl_theme::FONT_HINT;
const META_FONT: f32 = pl_theme::FONT_META;

/// Link toolbar height.
pub const TOOLBAR_HEIGHT: i32 = 34;
const PANEL_RADIUS: i32 = 7;
const BAR_HEIGHT: i32 = 26;
const BUTTON_SIZE: i32 = 26;
const ICON_SIZE: i32 = 15;
const BUTTON_GAP: i32 = 2;
const OUTER_PADDING: i32 = 4;
const SEPARATOR_WIDTH: i32 = 5;
/// Button order corresponds one-to-one with `pl_core::ids::LINK_TOOLBAR_ITEMS`.
const ICONS: [Icon; 4] = [Icon::Link, Icon::Edit, Icon::Copy, Icon::TabClose];
/// Screen-reader/tooltip names for the buttons; only icons are drawn.
pub const LABELS: [&str; 4] = ["Open Link", "Edit Link", "Copy Address", "Remove Link"];

pub fn toolbar_width() -> i32 {
    OUTER_PADDING * 2
        + BUTTON_SIZE * ICONS.len() as i32
        + BUTTON_GAP * (ICONS.len() as i32 - 1)
        + SEPARATOR_WIDTH
}

/// Hit rectangles for each button in the toolbar.
pub fn button_rects(rect: RectI) -> [RectI; ICONS.len()] {
    let mut x = rect.x + OUTER_PADDING;
    std::array::from_fn(|index| {
        if index == 2 {
            x += SEPARATOR_WIDTH;
        }
        let button = RectI::new(
            x,
            rect.y + (TOOLBAR_HEIGHT - BAR_HEIGHT) / 2,
            BUTTON_SIZE,
            BUTTON_SIZE,
        );
        x += button.width + BUTTON_GAP;
        button
    })
}

/// Edit dialog rectangle: horizontally centered and slightly above center vertically, still fully visible in narrow windows.
pub fn dialog_rect(state: &AppState) -> RectI {
    let width = DIALOG_WIDTH.min((state.canvas_width() - 24).max(0));
    let height = DIALOG_HEIGHT.min((state.canvas_height() - 24).max(0));
    rr_widget::place_dialog(canvas_rect(state), (width, height), 3)
}

pub fn label_input_rect(dialog: RectI) -> RectI {
    RectI::new(
        dialog.x + 18,
        dialog.y + 58,
        dialog.width - 36,
        INPUT_HEIGHT,
    )
}

pub fn destination_input_rect(dialog: RectI) -> RectI {
    RectI::new(
        dialog.x + 18,
        dialog.y + 124,
        dialog.width - 36,
        INPUT_HEIGHT,
    )
}

pub fn cancel_button_rect(dialog: RectI) -> RectI {
    RectI::new(
        dialog.right() - 112,
        dialog.bottom() - 42,
        48,
        BUTTON_HEIGHT,
    )
}

pub fn save_button_rect(dialog: RectI) -> RectI {
    RectI::new(dialog.right() - 58, dialog.bottom() - 42, 48, BUTTON_HEIGHT)
}

/// Draw the link floating toolbar and register button hit regions.
pub fn draw_link_toolbar(frame: &mut Frame, state: &AppState, rect: RectI) {
    // Soft drop shadow so the toolbar reads as floating above the text, like the dialogs.
    frame.round_rect(
        RectI::new(rect.x + 2, rect.y + 3, rect.width, rect.height),
        PANEL_RADIUS,
        Color::rgba(0, 0, 0, 70),
    );
    outlined_panel(
        frame,
        rect,
        PANEL_RADIUS,
        pl_theme::ELEVATED,
        pl_theme::BORDER,
    );
    let buttons = button_rects(rect);
    let separator_x = buttons[1].right() + BUTTON_GAP / 2 + SEPARATOR_WIDTH / 2;
    vline(
        frame,
        separator_x,
        rect.y + 7,
        rect.height - 14,
        pl_theme::DIVIDER,
    );
    for (index, button) in buttons.into_iter().enumerate() {
        let id = ids::LINK_TOOLBAR_ITEMS[index];
        // "Open Link" is the primary action and keeps the theme's link color.
        let mut style = toolbar_button_style(FONT);
        if index == 0 {
            style.text_color = pl_theme::LINK;
            style.hover_text_color = pl_theme::LINK;
            style.pressed_text_color = pl_theme::LINK;
        }
        widget_button(
            frame,
            Some(id),
            button,
            state.is_hovered(id),
            false,
            &style,
            |frame, rect, color| {
                icons::draw_centered(frame, ICONS[index], rect, ICON_SIZE, color);
            },
        );
    }
}

/// Visual style of a link dialog input field.
fn field_style(rect: RectI) -> TextInputStyle {
    input_style(FONT, rect.height - 16, 8, Some(15), None, 2)
}

/// Shared text-input binding of a link dialog field, used by drawing and hit testing.
pub(crate) fn field_binding(
    state: &AppState,
    field: LinkEditField,
) -> Option<(&rr_core::text::TextInput, TextInputStyle, RectI)> {
    let edit = state.link_edit()?;
    let dialog = dialog_rect(state);
    let (input, rect) = match field {
        LinkEditField::Label => (&edit.label, label_input_rect(dialog)),
        LinkEditField::Destination => (&edit.destination, destination_input_rect(dialog)),
    };
    Some((input, field_style(rect), rect))
}

/// Draw the edit link dialog; the caller should ensure it sits above other overlays.
pub fn draw_link_dialog(
    frame: &mut Frame,
    state: &AppState,
    focused: Option<LinkEditField>,
    measurer: &mut dyn TextMeasurer,
) {
    let Some(edit) = state.link_edit() else {
        return;
    };
    let dialog = dialog_rect(state);
    draw_dialog_shell(
        frame,
        canvas_rect(state),
        dialog,
        &dialog_style(Some(ids::LINK_DIALOG)),
    );

    text(
        frame,
        dialog.x + 18,
        dialog.y + 32,
        pl_i18n::tr("Edit Link"),
        pl_theme::FONT_SUBTITLE,
        pl_theme::TEXT,
    );
    text(
        frame,
        label_input_rect(dialog).x,
        label_input_rect(dialog).y - 8,
        pl_i18n::tr("Display Text"),
        META_FONT,
        pl_theme::TEXT_MUTED,
    );
    text(
        frame,
        destination_input_rect(dialog).x,
        destination_input_rect(dialog).y - 8,
        pl_i18n::tr("Link Address"),
        META_FONT,
        pl_theme::TEXT_MUTED,
    );

    draw_field(
        frame,
        label_input_rect(dialog),
        ids::LINK_DIALOG_LABEL_INPUT,
        &edit.label,
        focused == Some(LinkEditField::Label),
        measurer,
    );
    draw_field(
        frame,
        destination_input_rect(dialog),
        ids::LINK_DIALOG_DESTINATION_INPUT,
        &edit.destination,
        focused == Some(LinkEditField::Destination),
        measurer,
    );

    draw_button(
        frame,
        state,
        cancel_button_rect(dialog),
        ids::LINK_DIALOG_CANCEL,
        &pl_i18n::tr("Cancel"),
    );
    draw_button(
        frame,
        state,
        save_button_rect(dialog),
        ids::LINK_DIALOG_SAVE,
        &pl_i18n::tr("Save"),
    );
}

fn draw_field(
    frame: &mut Frame,
    rect: RectI,
    id: WidgetId,
    field: &pl_core::LinkTextField,
    focused: bool,
    measurer: &mut dyn TextMeasurer,
) {
    outlined_text_input(
        frame,
        field,
        id,
        rect,
        &field_style(rect),
        focused,
        measurer,
        Some(&OutlinedInputStyle {
            radius: 6,
            fill: pl_theme::INPUT,
            border: Some(pl_theme::BORDER),
            leading_offset: (0, 0),
            leading_color: pl_theme::ICON,
        }),
        None,
    );
}

fn draw_button(
    frame: &mut Frame,
    state: &AppState,
    rect: RectI,
    id: rr_core::WidgetId,
    label: &str,
) {
    let style = ButtonStyle {
        radius: 5,
        fill: pl_theme::HOVER,
        hover_fill: pl_theme::ACTIVE,
        pressed_fill: pl_theme::ACTIVE,
        text_color: pl_theme::TEXT,
        hover_text_color: pl_theme::TEXT,
        pressed_text_color: pl_theme::TEXT,
        font_size: FONT,
    };
    widget_button(
        frame,
        Some(id),
        rect,
        state.is_hovered(id),
        false,
        &style,
        |frame, rect, color| {
            let width = approx_text_width(label, FONT) as i32;
            text(
                frame,
                rect.x + (rect.width - width) / 2,
                rect.y + 20,
                label,
                FONT,
                color,
            );
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_layout_covers_all_buttons() {
        let rect = RectI::new(10, 20, toolbar_width(), TOOLBAR_HEIGHT);
        let buttons = button_rects(rect);
        assert_eq!(buttons.len(), LABELS.len());
        assert_eq!(buttons[0].x, rect.x + OUTER_PADDING);
        assert_eq!(buttons[3].right(), rect.right() - OUTER_PADDING);
        assert!(buttons.iter().all(|button| {
            button.x >= rect.x
                && button.right() <= rect.right()
                && button.y >= rect.y
                && button.bottom() <= rect.bottom()
        }));
    }

    #[test]
    fn icons_cover_all_toolbar_buttons() {
        assert_eq!(ICONS.len(), ids::LINK_TOOLBAR_ITEMS.len());
        assert_eq!(LABELS.len(), ICONS.len());
        assert!(
            button_rects(RectI::new(0, 0, toolbar_width(), TOOLBAR_HEIGHT))
                .iter()
                .all(|button| button.width == BUTTON_SIZE && button.height == BUTTON_SIZE)
        );
    }

    #[test]
    fn dialog_stays_inside_canvas() {
        let mut state = AppState::default();
        state.resize(500, 360);
        let rect = dialog_rect(&state);
        assert!(rect.x >= 0 && rect.y >= 0);
        assert!(rect.right() <= state.canvas_width());
        assert!(rect.bottom() <= state.canvas_height());
    }
}
