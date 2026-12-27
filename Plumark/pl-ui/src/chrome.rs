//! Top tab bar, mode toggle, and tool icons: static rendering plus hit registration.

use pl_core::{ids, AppState, TabTarget};
use rr_core::{Color, RectI};
use rr_frame::Frame;

use rr_widget::{
    centered_text_x, draw_button, draw_menu, ellipsize_text, ink_baseline,
    menu_height as widget_menu_height, paint_hover_background, place_popup, ButtonStyle, MenuItem,
    MenuItemTrailing, PopupPlacement,
};

use crate::icons::{self, Icon};
use crate::primitives::{
    approx_text_width, panel, sidebar_toggle_rect, text, tool_button, top_bar_y, vline,
    TOOL_BUTTON_SIZE, TOOL_ICON_SIZE,
};

/// The tab background pill and the top-bar mode button share a unified height, spacing, and minimum clickable width.
const TAB_HEIGHT: i32 = pl_theme::TAB_PILL_HEIGHT;
const TAB_GAP: i32 = 2;
const TAB_MIN_WIDTH: i32 = 72;
/// Fixed space reserved on both sides of the icon, close button, and title inside a tab pill.
const TAB_LABEL_LEFT: i32 = 27;
const TAB_CLOSE_WIDTH: i32 = 18;
const TAB_LABEL_TRAILING: i32 = 4;
/// Vertical alignment of the tab icon and title: both visible centers land at the center of the tab pill.
/// The icon height does not exceed the FONT_TAB size, so the icon never stands out more than the text.
const TAB_ICON_SIZE: i32 = 12;
const TAB_ICON_TOP: i32 = (TAB_HEIGHT - TAB_ICON_SIZE) / 2;
/// The visible center of FONT_TAB glyphs is about 5px above the baseline; the baseline is compensated accordingly.
const TAB_TEXT_CENTER_OFFSET: i32 = 5;
const TAB_TEXT_BASELINE: i32 = TAB_HEIGHT / 2 + TAB_TEXT_CENTER_OFFSET;
/// Text and icons of inactive tabs are uniformly dimmed to emphasize the active tab.
const TAB_INACTIVE_TEXT: Color = pl_theme::TEXT_MUTED;
const TAB_INACTIVE_ICON: Color = pl_theme::TEXT_MUTED;
/// Faint vertical separator between tabs: shown only when neither neighboring tab is active, with a color close to the panel background.
const TAB_SEPARATOR_HEIGHT: i32 = 14;
const TAB_SEPARATOR_COLOR: Color = pl_theme::BORDER;
/// Distance reserved between the end of the tab area and the button area on the right.
const TAB_RIGHT_GAP: i32 = 8;
/// The "more" icon is 16px wide, plus its spacing from the tabs.
const DOTS_WIDTH: i32 = 20;
const DOTS_GAP: i32 = 4;
/// Dimensions of the tab bar "more" menu.
const TAB_MENU_WIDTH: i32 = 188;
const TAB_MENU_ITEM_HEIGHT: i32 = 28;
#[cfg(test)]
const TAB_MENU_PADDING: i32 = 4;
/// Dimensions and items of the tab context menu; order matches `ids::TAB_CONTEXT_MENU_ITEMS`.
const TAB_CONTEXT_MENU_WIDTH: i32 = 168;
pub const TAB_CONTEXT_MENU_LABELS: [&str; 7] = [
    "Close",
    "Close All",
    "Close Others",
    "Close Right",
    "Close Left",
    "Copy Relative Path",
    "Copy Path",
];
const TAB_CONTEXT_SEPARATORS_BEFORE: [usize; 2] = [1, 5];
/// The visible center of FONT_HINT glyphs is about 5px above the baseline; the baseline is compensated so text aligns with the center of the menu item background.
const MENU_TEXT_BASELINE_OFFSET: i32 = 5;
/// Distance between the window buttons and the right edge of their panel, preventing the hover background from covering the panel border.
const WINDOW_CONTROL_MARGIN: i32 = 8;
/// Window button icons are slightly larger than half of the top-bar tool button icons, keeping a compact look.
const WINDOW_ICON_SIZE: i32 = TOOL_ICON_SIZE / 2 + 3;
/// Width reserved when the right panel is collapsed and the window buttons move to the middle column's top bar.
/// The button frame reuses the other top-bar tool buttons' dimensions to keep hit regions consistent.
pub const WINDOW_CONTROLS_WIDTH: i32 = TOOL_BUTTON_SIZE * 3 + WINDOW_CONTROL_MARGIN;

/// Available width for the tab area: besides the "more" button, reserve the fixed trailing gap after the last tab.
fn tabs_available_width(tabs_limit: i32, tab_start_x: i32) -> i32 {
    (tabs_limit - DOTS_WIDTH - DOTS_GAP - TAB_GAP - tab_start_x).max(0)
}

/// Range of visible tabs and the width of each tab.
struct TabLayout {
    start: usize,
    widths: Vec<i32>,
}

/// Tab title; the Journals and Calendar virtual pages use fixed titles, and a placeholder is used when a document does not exist.
fn tab_title(state: &AppState, index: usize) -> &str {
    match state.tabs.get(index) {
        Some(TabTarget::Journals) => "Journals",
        Some(TabTarget::Calendar) => "Calendar",
        Some(TabTarget::Doc(id)) => state
            .doc_by_id(*id)
            .map(|doc| doc.title.as_str())
            .unwrap_or("Untitled"),
        None => "Untitled",
    }
}

/// Draw the window buttons in the top bar of the right panel and register their hit regions.
pub fn draw_window_controls(frame: &mut Frame, rect: RectI, state: &AppState, maximized: bool) {
    let button_y = rect.y + pl_theme::TAB_BAR_CENTER - TOOL_BUTTON_SIZE / 2;
    let controls_right = rect.right() - WINDOW_CONTROL_MARGIN;
    let close = RectI::new(
        controls_right - TOOL_BUTTON_SIZE,
        button_y,
        TOOL_BUTTON_SIZE,
        TOOL_BUTTON_SIZE,
    );
    let maximize = RectI::new(
        close.x - TOOL_BUTTON_SIZE,
        button_y,
        TOOL_BUTTON_SIZE,
        TOOL_BUTTON_SIZE,
    );
    let minimize = RectI::new(
        maximize.x - TOOL_BUTTON_SIZE,
        button_y,
        TOOL_BUTTON_SIZE,
        TOOL_BUTTON_SIZE,
    );
    let controls = [
        (ids::WINDOW_MINIMIZE, minimize, Icon::WindowMinimize),
        (
            ids::WINDOW_MAXIMIZE,
            maximize,
            if maximized {
                Icon::WindowRestore
            } else {
                Icon::WindowMaximize
            },
        ),
        (ids::WINDOW_CLOSE, close, Icon::WindowClose),
    ];
    for (id, button_rect, icon) in controls {
        let hovered = state.is_hovered(id);
        // Window buttons use the square hover frame of the system title bar, not the generic rounded button style.
        let background = if id == ids::WINDOW_CLOSE {
            pl_theme::WINDOW_CLOSE_HOVER
        } else {
            pl_theme::HOVER
        };
        let style = ButtonStyle {
            radius: 0,
            fill: Color::TRANSPARENT,
            hover_fill: background,
            pressed_fill: background,
            text_color: pl_theme::ICON,
            hover_text_color: pl_theme::TEXT,
            pressed_text_color: pl_theme::TEXT,
            font_size: pl_theme::FONT_META,
        };
        draw_button(
            frame,
            Some(id),
            button_rect,
            hovered,
            false,
            &style,
            |frame, rect, color| {
                icons::draw_centered(frame, icon, rect, WINDOW_ICON_SIZE, color);
            },
        );
    }
}

/// Natural width a tab needs when its title is shown in full.
fn natural_tab_width(state: &AppState, index: usize) -> i32 {
    let title_width = approx_text_width(tab_title(state, index), pl_theme::FONT_TAB).ceil() as i32;
    TAB_LABEL_LEFT + title_width + TAB_CLOSE_WIDTH + TAB_LABEL_TRAILING
}

/// Use the natural width when space allows; compress it when space is tight, and if it still does not fit, keep the visible range containing the active tab.
fn tab_layout(state: &AppState, available_width: i32) -> TabLayout {
    let count = state.tabs.len();
    if count == 0 {
        return TabLayout {
            start: 0,
            widths: Vec::new(),
        };
    }

    let natural: Vec<i32> = (0..count)
        .map(|index| natural_tab_width(state, index))
        .collect();
    let natural_total: i32 = natural.iter().sum::<i32>() + TAB_GAP * (count as i32 - 1);
    if natural_total <= available_width {
        return TabLayout {
            start: 0,
            widths: natural,
        };
    }

    let uniform = (available_width - TAB_GAP * (count as i32 - 1)) / count as i32;
    if uniform >= TAB_MIN_WIDTH {
        return TabLayout {
            start: 0,
            widths: vec![uniform; count],
        };
    }

    let max_visible =
        ((available_width + TAB_GAP) / (TAB_MIN_WIDTH + TAB_GAP)).clamp(1, count as i32) as usize;
    let width =
        ((available_width - TAB_GAP * (max_visible as i32 - 1)) / max_visible as i32).max(1);
    let start = state.active_tab.min(count - max_visible);
    TabLayout {
        start,
        widths: vec![width; max_visible],
    }
}

/// Geometry shared by tab bar drawing and drag-drop targeting.
struct TabBarMetrics {
    tab_y: i32,
    tab_start_x: i32,
    tabs_limit: i32,
    layout: TabLayout,
}

fn tab_bar_metrics(state: &AppState, rect: RectI, window_controls: bool) -> TabBarMetrics {
    let tab_y = top_bar_y(rect.y, TAB_HEIGHT);
    let tab_margin = tab_y - rect.y;
    let tab_start_x = if state.sidebar_collapsed {
        sidebar_toggle_rect().right() + 6
    } else {
        rect.x + tab_margin
    };
    let right = rect.right()
        - if window_controls {
            WINDOW_CONTROLS_WIDTH
        } else {
            0
        };
    let chat_toggle_rect = RectI::new(
        right - 32,
        top_bar_y(rect.y, TOOL_BUTTON_SIZE),
        TOOL_BUTTON_SIZE,
        TOOL_BUTTON_SIZE,
    );
    let mode_toggle_rect = RectI::new(chat_toggle_rect.x - 6 - 52, tab_y, 52, TAB_HEIGHT);
    let tabs_limit = mode_toggle_rect.x - TAB_RIGHT_GAP;
    let available_width = tabs_available_width(tabs_limit, tab_start_x);
    TabBarMetrics {
        tab_y,
        tab_start_x,
        tabs_limit,
        layout: tab_layout(state, available_width),
    }
}

/// Convert a pointer position within the tab bar into an insertion index; returns None when outside the tab bar.
pub fn tab_drop_index(
    state: &AppState,
    rect: RectI,
    point: (i32, i32),
    window_controls: bool,
) -> Option<usize> {
    let metrics = tab_bar_metrics(state, rect, window_controls);
    if point.1 < metrics.tab_y || point.1 >= metrics.tab_y + TAB_HEIGHT {
        return None;
    }
    let mut tab_x = metrics.tab_start_x;
    for (offset, &width) in metrics.layout.widths.iter().enumerate() {
        if point.0 < tab_x + width / 2 {
            return Some(metrics.layout.start + offset);
        }
        tab_x += width + TAB_GAP;
    }
    Some(metrics.layout.start + metrics.layout.widths.len())
}

/// x coordinate of the insertion indicator for an insertion index: at a visible tab's left edge or the trailing right edge.
fn tab_insert_x(metrics: &TabBarMetrics, insert_at: usize) -> Option<i32> {
    let mut tab_x = metrics.tab_start_x;
    for (offset, &width) in metrics.layout.widths.iter().enumerate() {
        if metrics.layout.start + offset == insert_at {
            return Some(tab_x - TAB_GAP / 2);
        }
        tab_x += width + TAB_GAP;
    }
    (!metrics.layout.widths.is_empty()).then_some(tab_x - TAB_GAP / 2)
}

/// Truncate a tab title to the available width when it is too long.
fn fit_tab_label(value: &str, max_width: f32) -> String {
    ellipsize_text(value, max_width, pl_theme::FONT_TAB)
}

fn menu_style() -> rr_widget::MenuStyle {
    let mut style = crate::primitives::menu_style(
        TAB_MENU_ITEM_HEIGHT,
        7,
        TAB_MENU_ITEM_HEIGHT / 2 + MENU_TEXT_BASELINE_OFFSET,
    );
    style.label_x = 10;
    style
}

/// Overall height of the tab bar "more" menu.
pub fn tab_menu_height(state: &AppState) -> i32 {
    widget_menu_height(&menu_style(), state.tabs.len(), 0)
}

/// Flip the popup menu left/up and clamp it within the canvas when it overflows the canvas edges.
fn popup_rect(state: &AppState, anchor: (i32, i32), width: i32, height: i32) -> RectI {
    place_popup(
        RectI::new(0, 0, state.canvas_width(), state.canvas_height()),
        anchor,
        (width, height),
        PopupPlacement::FlipXY,
    )
}

/// Flip the tab bar "more" menu left/up and clamp it within the canvas when it overflows the canvas edges.
pub fn tab_menu_rect(state: &AppState, anchor: (i32, i32)) -> RectI {
    popup_rect(state, anchor, TAB_MENU_WIDTH, tab_menu_height(state))
}

/// Overall height of the tab context menu.
pub fn tab_context_menu_height() -> i32 {
    widget_menu_height(
        &menu_style(),
        TAB_CONTEXT_MENU_LABELS.len(),
        TAB_CONTEXT_SEPARATORS_BEFORE.len(),
    )
}

/// Flip the tab context menu left/up and clamp it within the canvas when it overflows the canvas edges.
pub fn tab_context_menu_rect(state: &AppState, anchor: (i32, i32)) -> RectI {
    popup_rect(
        state,
        anchor,
        TAB_CONTEXT_MENU_WIDTH,
        tab_context_menu_height(),
    )
}

/// Whether a tab context menu item is enabled; copy items require the target tab to have a real disk path.
pub fn tab_context_menu_is_enabled(state: &AppState, index: usize) -> bool {
    let Some(menu) = state.tab_context_menu() else {
        return false;
    };
    let count = state.tabs.len();
    if menu.tab_index >= count {
        return false;
    }
    match index {
        0 => count > 1,
        1 => !state.tabs.is_empty(),
        2 => count > 1,
        3 => menu.tab_index + 1 < count,
        4 => menu.tab_index > 0,
        5 | 6 => state.tab_doc_path(menu.tab_index).is_some(),
        _ => false,
    }
}

/// Draw the tab context menu and register a hit region for each item.
pub fn draw_tab_context_menu(frame: &mut Frame, state: &AppState, rect: RectI) {
    let items: Vec<MenuItem<'_>> = (0..TAB_CONTEXT_MENU_LABELS.len())
        .map(|index| {
            let id = ids::TAB_CONTEXT_MENU_ITEMS[index];
            let enabled = tab_context_menu_is_enabled(state, index);
            let mut item = MenuItem::plain(
                id,
                pl_i18n::tr(TAB_CONTEXT_MENU_LABELS[index]),
                if enabled {
                    pl_theme::TEXT
                } else {
                    pl_theme::TEXT_MUTED
                },
            );
            item.row_highlight = enabled && state.is_hovered(id);
            item.separator_before = TAB_CONTEXT_SEPARATORS_BEFORE.contains(&index);
            item
        })
        .collect();
    draw_menu(frame, rect, &items, &menu_style());
}

/// Draw the tab bar "more" menu: list all open tabs, including those squeezed out, and switch to a tab on click.
pub fn draw_tab_menu(frame: &mut Frame, state: &AppState, rect: RectI) {
    let mut style = menu_style();
    style.baseline_offset = TAB_MENU_ITEM_HEIGHT - 7;
    let current = pl_i18n::tr("Current");
    let current_width = approx_text_width(&current, pl_theme::FONT_META) as i32;
    let items: Vec<MenuItem<'_>> = (0..state.tabs.len())
        .map(|index| {
            let id = ids::tab_menu(index);
            let active = index == state.active_tab;
            let item_width = rect.width - 8;
            let label_width = (item_width - 18 - current_width - 8).max(0) as f32;
            MenuItem {
                id,
                label: fit_tab_label(tab_title(state, index), label_width),
                label_color: if active {
                    pl_theme::ACCENT
                } else {
                    pl_theme::TEXT
                },
                row_highlight: active || state.is_hovered(id),
                separator_before: false,
                trailing: active.then_some(MenuItemTrailing {
                    text: &current,
                    font_size: pl_theme::FONT_META,
                    color: pl_theme::TEXT_MUTED,
                    right_offset: Some(10 + current_width),
                }),
                leading: None,
            }
        })
        .collect();
    draw_menu(frame, rect, &items, &style);
}

/// Draw the tab bar at the top of the middle document area; `window_controls` indicates that space for window buttons must be reserved here when the right panel is collapsed.
pub fn draw_tab_bar(frame: &mut Frame, rect: RectI, state: &AppState, window_controls: bool) {
    let metrics = tab_bar_metrics(state, rect, window_controls);
    let tab_y = metrics.tab_y;
    let tab_start_x = metrics.tab_start_x;
    let tabs_limit = metrics.tabs_limit;
    let layout = &metrics.layout;
    let sidebar_toggle = if state.sidebar_collapsed {
        Some(sidebar_toggle_rect())
    } else {
        None
    };
    if let Some(toggle_rect) = sidebar_toggle {
        paint_hover_background(
            frame,
            toggle_rect,
            state.is_hovered(ids::SIDEBAR_TOGGLE),
            pl_theme::RADIUS,
            pl_theme::HOVER,
        );
        tool_button(frame, toggle_rect, Icon::SidebarExpand, pl_theme::ICON);
        frame.hit_rect(ids::SIDEBAR_TOGGLE, toggle_rect);
    }

    let mode_toggle_rect = RectI::new(tabs_limit + TAB_RIGHT_GAP, tab_y, 52, TAB_HEIGHT);
    let chat_toggle_rect = RectI::new(
        mode_toggle_rect.right() + 6,
        top_bar_y(rect.y, TOOL_BUTTON_SIZE),
        TOOL_BUTTON_SIZE,
        TOOL_BUTTON_SIZE,
    );
    let mut tab_x = tab_start_x;

    for (offset, &width) in layout.widths.iter().enumerate() {
        let index = layout.start + offset;
        let tab_rect = RectI::new(tab_x, tab_y, width, TAB_HEIGHT);
        let active = index == state.active_tab;
        if offset + 1 < layout.widths.len() {
            let next_active = layout.start + offset + 1 == state.active_tab;
            if !active && !next_active {
                vline(
                    frame,
                    tab_rect.right() + TAB_GAP / 2,
                    tab_y + (TAB_HEIGHT - TAB_SEPARATOR_HEIGHT) / 2,
                    TAB_SEPARATOR_HEIGHT,
                    TAB_SEPARATOR_COLOR,
                );
            }
        }
        paint_hover_background(
            frame,
            tab_rect,
            state.is_hovered(ids::tab(index)),
            pl_theme::RADIUS,
            pl_theme::HOVER,
        );
        if active {
            panel(
                frame,
                tab_rect,
                pl_theme::SELECTION_DIM,
                pl_theme::TAB_RADIUS,
            );
        }
        let icon_color = if active {
            pl_theme::ICON
        } else {
            TAB_INACTIVE_ICON
        };
        match state.tabs.get(index) {
            Some(TabTarget::Journals) => icons::draw(
                frame,
                Icon::Journals,
                tab_rect.x + 9,
                tab_y + TAB_ICON_TOP,
                TAB_ICON_SIZE,
                icon_color,
            ),
            Some(TabTarget::Calendar) => icons::draw(
                frame,
                Icon::Calendar,
                tab_rect.x + 9,
                tab_y + TAB_ICON_TOP,
                TAB_ICON_SIZE,
                icon_color,
            ),
            _ => icons::draw(
                frame,
                Icon::File,
                tab_rect.x + 9,
                tab_y + TAB_ICON_TOP,
                TAB_ICON_SIZE,
                icon_color,
            ),
        }
        frame.hit_rect(ids::tab(index), tab_rect);

        let title = tab_title(state, index);
        let label_x = tab_rect.x + TAB_LABEL_LEFT;
        let label_width =
            (width - TAB_LABEL_LEFT - TAB_CLOSE_WIDTH - TAB_LABEL_TRAILING).max(0) as f32;
        let label = fit_tab_label(title, label_width);
        text(
            frame,
            label_x,
            tab_y + TAB_TEXT_BASELINE,
            &label,
            pl_theme::FONT_TAB,
            if active {
                pl_theme::SELECTION_TEXT
            } else {
                TAB_INACTIVE_TEXT
            },
        );

        if state.is_hovered(ids::tab(index)) || state.is_hovered(ids::tab_close(index)) {
            let close_rect = RectI::new(
                tab_rect.right() - TAB_CLOSE_WIDTH,
                tab_y + (TAB_HEIGHT - 18) / 2,
                16,
                18,
            );
            paint_hover_background(
                frame,
                close_rect,
                state.is_hovered(ids::tab_close(index)),
                pl_theme::RADIUS,
                pl_theme::HOVER,
            );
            icons::draw_centered(
                frame,
                Icon::TabClose,
                close_rect,
                12,
                if active {
                    pl_theme::TEXT_SECONDARY
                } else {
                    pl_theme::ICON
                },
            );
            frame.hit_rect(ids::tab_close(index), close_rect);
        }
        tab_x += width + TAB_GAP;
    }

    if let Some(insert_at) = state.tab_drop_index() {
        if let Some(x) = tab_insert_x(&metrics, insert_at) {
            frame.rect(
                RectI::new(x - 1, tab_y + 2, 2, TAB_HEIGHT - 4),
                pl_theme::ACCENT,
            );
        }
    }

    let dots_x = tab_x + DOTS_GAP;
    if dots_x + DOTS_WIDTH <= tabs_limit {
        let more_rect = RectI::new(dots_x - 4, tab_y + (TAB_HEIGHT - 20) / 2, DOTS_WIDTH, 20);
        paint_hover_background(
            frame,
            more_rect,
            state.is_hovered(ids::TAB_MORE),
            pl_theme::RADIUS,
            pl_theme::HOVER,
        );
        icons::draw_centered(frame, Icon::More, more_rect, 16, pl_theme::ICON);
        frame.hit_rect(ids::TAB_MORE, more_rect);
    }

    panel(
        frame,
        mode_toggle_rect,
        pl_theme::ELEVATED,
        pl_theme::RADIUS,
    );
    paint_hover_background(
        frame,
        mode_toggle_rect,
        state.is_hovered(ids::MODE_TOGGLE),
        pl_theme::RADIUS,
        pl_theme::HOVER,
    );
    let mode_label = state.mode.label();
    text(
        frame,
        centered_text_x(
            mode_toggle_rect.x,
            mode_toggle_rect.width,
            mode_label,
            pl_theme::FONT_META,
        ),
        ink_baseline(
            mode_toggle_rect.y + mode_toggle_rect.height / 2,
            pl_theme::FONT_META,
        ),
        mode_label,
        pl_theme::FONT_META,
        pl_theme::ACCENT,
    );
    frame.hit_rect(ids::MODE_TOGGLE, mode_toggle_rect);

    let chat_toggle_icon = if state.chat_collapsed {
        Icon::RightSidebarExpand
    } else {
        Icon::RightSidebarCollapse
    };
    paint_hover_background(
        frame,
        chat_toggle_rect,
        state.is_hovered(ids::CHAT_TOGGLE),
        pl_theme::RADIUS,
        pl_theme::HOVER,
    );
    tool_button(frame, chat_toggle_rect, chat_toggle_icon, pl_theme::ICON);
    frame.hit_rect(ids::CHAT_TOGGLE, chat_toggle_rect);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rr_frame::DrawCommand;

    fn state_with_mock_docs() -> AppState {
        let mut state = AppState::new(1112, 647);
        state.docs = pl_core::mock::docs();
        state.tabs = pl_core::mock::initial_tabs();
        state
    }

    #[test]
    fn few_tabs_keep_full_title_widths() {
        let state = AppState::new(1112, 647);
        let layout = tab_layout(&state, 500);
        assert_eq!(layout.start, 0);
        assert_eq!(layout.widths.len(), state.tabs.len());
        for index in 0..state.tabs.len() {
            assert_eq!(layout.widths[index], natural_tab_width(&state, index));
        }
    }

    #[test]
    fn active_tab_stays_visible_when_tabs_overflow() {
        let mut state = state_with_mock_docs();
        let docs_len = state.docs.len();
        state.tabs = (0..12)
            .map(|index| TabTarget::Doc(pl_core::DocId((index % docs_len) as u64)))
            .collect();
        state.active_tab = 9;

        let available = 300;
        let layout = tab_layout(&state, available);
        assert!(layout.start <= state.active_tab);
        assert!(state.active_tab < layout.start + layout.widths.len());
        let total: i32 =
            layout.widths.iter().sum::<i32>() + TAB_GAP * (layout.widths.len() as i32 - 1);
        assert!(total <= available);
    }

    #[test]
    fn compressed_tabs_leave_room_for_more_button() {
        let mut state = state_with_mock_docs();
        for doc in &mut state.docs {
            doc.title = "Long document title".to_owned();
        }
        state.tabs = (0..5)
            .map(|index| TabTarget::Doc(pl_core::DocId(index)))
            .collect();

        let tab_start_x = 9;
        let tabs_limit = 436;
        let layout = tab_layout(&state, tabs_available_width(tabs_limit, tab_start_x));
        let tab_x =
            tab_start_x + layout.widths.iter().sum::<i32>() + TAB_GAP * layout.widths.len() as i32;
        let dots_x = tab_x + DOTS_GAP;
        assert!(dots_x + DOTS_WIDTH <= tabs_limit);
    }

    #[test]
    fn top_bar_pill_backgrounds_share_height() {
        let state = state_with_mock_docs();
        let mut middle = Frame::new();
        draw_tab_bar(
            &mut middle,
            RectI::new(0, 0, 700, pl_theme::TAB_BAR_HEIGHT),
            &state,
            false,
        );
        let mut right = Frame::new();
        crate::draw_chat_panel(
            &mut right,
            RectI::new(0, 0, pl_theme::CHAT_WIDTH, 647),
            &state,
            false,
        );

        let assert_height = |frame: &Frame, id: rr_core::WidgetId| {
            let region = frame
                .hits
                .regions()
                .iter()
                .find(|region| region.id == id)
                .unwrap_or_else(|| panic!("missing top-bar hit region {id:?}"));
            assert_eq!(region.rect.height, pl_theme::TAB_PILL_HEIGHT);
        };
        for id in [ids::tab(0), ids::MODE_TOGGLE] {
            assert_height(&middle, id);
        }
        for id in [ids::CHAT_TAB, ids::RELATED_TAB] {
            assert_height(&right, id);
        }
    }

    #[test]
    fn tab_icon_and_title_share_visible_center() {
        assert_eq!(
            TAB_ICON_TOP + TAB_ICON_SIZE / 2,
            TAB_TEXT_BASELINE - TAB_TEXT_CENTER_OFFSET
        );
        assert!(TAB_ICON_SIZE <= pl_theme::FONT_TAB as i32);
    }

    #[test]
    fn inactive_tab_text_and_icon_are_dimmed() {
        let brightness = |color: Color| color.r as u32 + color.g as u32 + color.b as u32;
        assert!(brightness(TAB_INACTIVE_TEXT) < brightness(pl_theme::SELECTION_TEXT));
        assert!(brightness(TAB_INACTIVE_ICON) < brightness(pl_theme::ICON));

        let mut state = state_with_mock_docs();
        state.active_tab = 1;
        let mut frame = Frame::new();
        draw_tab_bar(
            &mut frame,
            RectI::new(0, 0, 700, pl_theme::TAB_BAR_HEIGHT),
            &state,
            false,
        );
        let inactive_color = frame
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::Text { text, color, .. } if text == tab_title(&state, 0) => {
                    Some(*color)
                }
                _ => None,
            })
            .expect("inactive tab text not found");
        assert_eq!(inactive_color, TAB_INACTIVE_TEXT);
    }

    #[test]
    fn separators_hide_both_sides_of_active_tab() {
        let bar = RectI::new(0, 0, 700, pl_theme::TAB_BAR_HEIGHT);
        let line_positions = |state: &AppState| {
            let mut frame = Frame::new();
            draw_tab_bar(&mut frame, bar, state, false);
            frame
                .commands
                .iter()
                .filter_map(|command| match command {
                    DrawCommand::Line { x0, y0, y1, .. } => Some((*x0, *y0, *y1)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let tab_rect = |frame: &Frame, index: usize| {
            frame
                .hits
                .regions()
                .iter()
                .find(|region| region.id == ids::tab(index))
                .unwrap_or_else(|| panic!("missing tab hit region {index}"))
                .rect
        };

        let mut state = state_with_mock_docs();
        state.active_tab = 1;
        assert!(line_positions(&state).is_empty());

        state.active_tab = 0;
        let mut frame = Frame::new();
        draw_tab_bar(&mut frame, bar, &state, false);
        let lines = line_positions(&state);
        assert_eq!(lines.len(), 1);
        let second_rect = tab_rect(&frame, 1);
        assert_eq!(
            lines[0],
            (
                second_rect.right() + TAB_GAP / 2,
                bar.y + pl_theme::TAB_BAR_CENTER - TAB_SEPARATOR_HEIGHT / 2,
                bar.y + pl_theme::TAB_BAR_CENTER - TAB_SEPARATOR_HEIGHT / 2 + TAB_SEPARATOR_HEIGHT,
            )
        );
    }

    #[test]
    fn close_icon_only_registers_hit_when_tab_is_hovered() {
        let has_close_hit = |state: &AppState, index: usize| {
            let mut frame = Frame::new();
            draw_tab_bar(
                &mut frame,
                RectI::new(0, 0, 700, pl_theme::TAB_BAR_HEIGHT),
                state,
                false,
            );
            frame
                .hits
                .regions()
                .iter()
                .any(|region| region.id == ids::tab_close(index))
        };

        let state = state_with_mock_docs();
        assert!(!has_close_hit(&state, 0));
        assert!(!has_close_hit(&state, 1));

        let mut hovered_tab = state_with_mock_docs();
        hovered_tab.set_hovered(Some(ids::tab(1)));
        assert!(!has_close_hit(&hovered_tab, 0));
        assert!(has_close_hit(&hovered_tab, 1));

        let mut hovered_close = state_with_mock_docs();
        hovered_close.set_hovered(Some(ids::tab_close(1)));
        assert!(has_close_hit(&hovered_close, 1));
    }

    #[test]
    fn tab_context_menu_height_matches_item_layout() {
        assert_eq!(
            tab_context_menu_height(),
            TAB_MENU_PADDING * 2 + TAB_MENU_ITEM_HEIGHT * 7 + 7 * 2
        );
    }

    #[test]
    fn tab_context_menu_actions_follow_target_tab() {
        let mut state = state_with_mock_docs();
        state.tabs = (0..3)
            .map(|index| TabTarget::Doc(pl_core::DocId(index)))
            .collect();
        state.docs[1].path = Some(std::path::PathBuf::from("vault/note.md"));
        assert!(state.open_tab_context_menu((10, 20), 1));

        for index in 0..=2 {
            assert!(tab_context_menu_is_enabled(&state, index));
        }
        assert!(tab_context_menu_is_enabled(&state, 3));
        assert!(tab_context_menu_is_enabled(&state, 4));
        assert!(tab_context_menu_is_enabled(&state, 5));
        assert!(tab_context_menu_is_enabled(&state, 6));

        assert!(state.open_tab_context_menu((10, 20), 2));
        assert!(!tab_context_menu_is_enabled(&state, 3));
        assert!(tab_context_menu_is_enabled(&state, 4));
        assert!(!tab_context_menu_is_enabled(&state, 5));
    }

    #[test]
    fn window_control_icons_are_compact_and_centered_in_hover_rects() {
        use crate::primitives::TOOL_ICON_SIZE;

        let mut state = AppState::new(1112, 647);
        state.set_hovered(Some(ids::WINDOW_CLOSE));
        let mut frame = Frame::new();
        let panel = RectI::new(842, 4, 270, 639);
        draw_window_controls(&mut frame, panel, &state, false);

        let close_rect = frame
            .hits
            .regions()
            .iter()
            .find(|region| region.id == ids::WINDOW_CLOSE)
            .expect("close button hit region")
            .rect;
        let images: Vec<(i32, i32, i32, i32)> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Image {
                    x,
                    y,
                    width,
                    height,
                    ..
                } => Some((*x, *y, *width, *height)),
                _ => None,
            })
            .collect();
        assert_eq!(images.len(), 3);
        let (x, y, width, height) = images[2];
        assert_eq!(
            (width, height),
            (WINDOW_ICON_SIZE, WINDOW_ICON_SIZE),
            "window button icon should be slightly larger than half of the top-bar tool button icon"
        );
        assert!(WINDOW_ICON_SIZE > TOOL_ICON_SIZE / 2 && WINDOW_ICON_SIZE < TOOL_ICON_SIZE);
        assert_eq!(x, close_rect.x + (close_rect.width - width) / 2);
        assert_eq!(y, close_rect.y + (close_rect.height - height) / 2);
        assert_eq!(
            close_rect.right(),
            panel.right() - WINDOW_CONTROL_MARGIN,
            "close button background must not extend past the panel's right edge"
        );
        let close_background = frame
            .commands
            .iter()
            .find_map(|command| match command {
                DrawCommand::FillRect { rect, color } if *rect == close_rect => Some(*color),
                _ => None,
            })
            .expect("close button hover background");
        assert_eq!(close_background, pl_theme::WINDOW_CLOSE_HOVER);
        assert!(close_background.r > close_background.g && close_background.r > close_background.b);
    }

    #[test]
    fn window_control_hover_backgrounds_are_square() {
        let panel = RectI::new(842, 4, 270, 639);
        for id in [
            ids::WINDOW_MINIMIZE,
            ids::WINDOW_MAXIMIZE,
            ids::WINDOW_CLOSE,
        ] {
            let mut state = AppState::new(1112, 647);
            state.set_hovered(Some(id));
            let mut frame = Frame::new();
            draw_window_controls(&mut frame, panel, &state, false);

            let button_rect = frame
                .hits
                .regions()
                .iter()
                .find(|region| region.id == id)
                .expect("window button hit region")
                .rect;
            let background = frame
                .commands
                .iter()
                .find_map(|command| match command {
                    DrawCommand::FillRect { rect, color } if *rect == button_rect => Some(*color),
                    _ => None,
                })
                .expect("window button hover background");
            assert!(!frame.commands.iter().any(|command| matches!(
                command,
                DrawCommand::RoundRect { rect, .. } if *rect == button_rect
            )));
            let expected = if id == ids::WINDOW_CLOSE {
                pl_theme::WINDOW_CLOSE_HOVER
            } else {
                pl_theme::HOVER
            };
            assert_eq!(background, expected);
        }
    }

    #[test]
    fn tab_drop_index_follows_tab_midpoints() {
        let state = state_with_mock_docs();
        let bar = RectI::new(10, 0, 700, pl_theme::TAB_BAR_HEIGHT);
        let metrics = tab_bar_metrics(&state, bar, false);
        let mut tab_x = metrics.tab_start_x;
        let mut centers = Vec::new();
        for &width in &metrics.layout.widths {
            centers.push(tab_x + width / 2);
            tab_x += width + TAB_GAP;
        }
        let y = metrics.tab_y + TAB_HEIGHT / 2;
        for (index, &center) in centers.iter().enumerate() {
            assert_eq!(
                tab_drop_index(&state, bar, (center - 1, y), false),
                Some(index)
            );
            assert_eq!(
                tab_drop_index(&state, bar, (center + 1, y), false),
                Some(index + 1)
            );
        }
        assert_eq!(
            tab_drop_index(&state, bar, (tab_x, y), false),
            Some(centers.len())
        );
        assert_eq!(
            tab_drop_index(&state, bar, (centers[0], metrics.tab_y - 1), false),
            None
        );
    }

    #[test]
    fn tab_drag_draws_drop_indicator() {
        let mut state = state_with_mock_docs();
        state.begin_tab_drag(1, (0, 0));
        state.update_tab_drag((80, 0), Some(2));
        assert!(state.tab_drag_moved());

        let bar = RectI::new(0, 0, 700, pl_theme::TAB_BAR_HEIGHT);
        let insert_x = tab_insert_x(&tab_bar_metrics(&state, bar, false), 2).unwrap();
        let indicator = RectI::new(
            insert_x - 1,
            top_bar_y(bar.y, TAB_HEIGHT) + 2,
            2,
            TAB_HEIGHT - 4,
        );
        let mut frame = Frame::new();
        draw_tab_bar(&mut frame, bar, &state, false);
        assert!(frame.commands.iter().any(|command| matches!(
            command,
            DrawCommand::FillRect { rect, color } if *rect == indicator && *color == pl_theme::ACCENT
        )));
    }

    #[test]
    fn mode_toggle_label_is_centered_in_button() {
        let bar = RectI::new(0, 0, 700, pl_theme::TAB_BAR_HEIGHT);
        for mode in [
            pl_core::ViewMode::Source,
            pl_core::ViewMode::Split,
            pl_core::ViewMode::Wysiwyg,
        ] {
            let mut state = state_with_mock_docs();
            state.set_mode(mode);
            let mut frame = Frame::new();
            draw_tab_bar(&mut frame, bar, &state, false);
            let button = frame
                .hits
                .regions()
                .iter()
                .find(|region| region.id == ids::MODE_TOGGLE)
                .expect("mode toggle hit region")
                .rect;
            let label = state.mode.label();
            let (x, baseline_y) = frame
                .commands
                .iter()
                .find_map(|command| match command {
                    DrawCommand::Text {
                        x,
                        baseline_y,
                        text,
                        font_size,
                        ..
                    } if text == label && *font_size == pl_theme::FONT_META => {
                        Some((*x, *baseline_y))
                    }
                    _ => None,
                })
                .expect("mode toggle label");
            assert_eq!(
                x,
                centered_text_x(button.x, button.width, label, pl_theme::FONT_META)
            );
            assert_eq!(
                x + approx_text_width(label, pl_theme::FONT_META) as i32 / 2,
                button.x + button.width / 2
            );
            assert_eq!(
                baseline_y,
                ink_baseline(button.y + button.height / 2, pl_theme::FONT_META)
            );
        }
    }
}
