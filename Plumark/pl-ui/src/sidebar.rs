//! Left navigation, MEMORY group, and bottom status bar.

use pl_core::{ids, mock::SidebarIcon, scrollbar_geometry, AppState};
use rr_core::{Color, RectI, WidgetId};
use rr_frame::Frame;
use rr_text::TextMeasurer;
use rr_widget::{
    draw_scrollbar_with_hit, draw_text_input, ellipsize_text, ellipsize_text_measured,
    hit_text_input_or_measure, paint_hover_background, ScrollbarStyle, TextInputStyle,
};

use crate::icons::{self, Icon};
use crate::primitives::{
    approx_text_width, chevron, file_icon, folder_icon, input_style, outlined_panel, panel,
    sidebar_toggle_rect, text, tool_button, tree_file_icon, wrap_text, ROW_ICON_X,
    TREE_FILE_ICON_Y_OFFSET,
};

/// Offset of the MEMORY heading relative to the top of the sidebar.
const MEMORY_GROUP_Y: i32 = 150;
/// Horizontal baseline of the group heading chevron, aligned with the Journals/Calendar icons above.
const CHEVRON_X: i32 = ROW_ICON_X;
/// Gap between a group heading's chevron and its text, also used by directory rows in the file tree.
const GROUP_CHEVRON_TEXT_GAP: i32 = 14;
/// Width of the icon drawn by `chevron`.
const CHEVRON_SIZE: i32 = 11;
/// Transparent padding of the chevron SVG's visible stroke from the icon's left edge (9/24 × 11 ≈ 4px).
const CHEVRON_INK_INSET: i32 = 4;
/// Maximum number of characters shown for a vault name; longer names are replaced with an ellipsis.
const MAX_VAULT_LABEL_CHARS: usize = 18;
/// Action buttons on the right of a Vault row: hit size, icon size, and spacing between buttons.
const VAULT_ACTION_SIZE: i32 = 18;
const VAULT_ACTION_ICON: i32 = 14;
const VAULT_ACTION_GAP: i32 = 1;
/// Padding from the rightmost edge of the action strip to the right edge of the hovered row.
const VAULT_ACTION_RIGHT_PAD: i32 = 2;
/// Order of Vault row action buttons, matching `pl_core::ids::VAULT_ACTIONS`.
const VAULT_ACTION_ICONS: [Icon; 5] = [
    Icon::VaultNewFile,
    Icon::VaultNewFolder,
    Icon::VaultRefresh,
    Icon::VaultCollapse,
    Icon::VaultCloseFolder,
];
/// Height of the group heading's hover background and the offset of the text baseline from the background center (an 11px glyph has 8px of ink height).
const GROUP_TOGGLE_HEIGHT: i32 = 24;
const GROUP_LABEL_BASELINE_OFFSET: i32 = 4;
/// Gap between a 16px navigation icon and its text.
const ICON_TEXT_GAP: i32 = 24;
/// Offset of file tree file-row text from the left edge of the 14px icon, leaving about 4px of breathing room on the right.
const TREE_FILE_TEXT_GAP: i32 = 18;
/// Side length of sidebar row icons.
const ROW_ICON_SIZE: i32 = 16;
/// Offset of the text baseline from the icon center when 15px text is vertically centered with a 16px icon.
const ROW_TEXT_BASELINE_OFFSET: i32 = 5;
/// Gap between MEMORY and the file tree.
const MEMORY_TO_TREE_GAP: i32 = 6;
/// Horizontal padding of empty-state content relative to the tree viewport; shared by text and buttons, shrinking with the column width.
const NO_FOLDER_PADDING: i32 = 8;
/// Offset of the first hint line's baseline from the top of the viewport, and the line height.
const NO_FOLDER_TEXT_TOP: i32 = 16;
const NO_FOLDER_LINE_HEIGHT: i32 = 20;
/// Gap between the hint and button, button height, and maximum width; narrow columns follow the available width, wide columns keep the cap and center the button.
/// The height matches the selected Journals/Calendar row (30px), with the same visual weight of background.
const NO_FOLDER_BUTTON_GAP: i32 = 14;
const NO_FOLDER_BUTTON_HEIGHT: i32 = 30;
const NO_FOLDER_BUTTON_MAX_WIDTH: i32 = 240;

/// Text baseline y that is vertically centered with the icon in the same row.
fn row_text_baseline(icon_y: i32) -> i32 {
    icon_y + ROW_ICON_SIZE / 2 + ROW_TEXT_BASELINE_OFFSET
}

/// Text baseline for file tree rows: centered by row height, unaffected by the smaller file icon size.
fn tree_text_baseline(row_y: i32) -> i32 {
    row_y + pl_core::TREE_ROW_HEIGHT / 2 + ROW_TEXT_BASELINE_OFFSET
}

/// Relative offset of the top of the file tree's visible area.
fn tree_top_offset() -> i32 {
    MEMORY_GROUP_Y + MEMORY_TO_TREE_GAP
}

/// MEMORY group heading: show the empty-state title when no folder is open, otherwise show the current folder name.
pub fn memory_group_label(state: &AppState) -> String {
    if state.vault_root.as_os_str().is_empty() {
        return "No Folder Opened".to_owned();
    }
    let name = state
        .vault_root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| state.vault_root.to_string_lossy().into_owned());
    truncate_label(&name.to_uppercase(), MAX_VAULT_LABEL_CHARS)
}

/// Hover background and hit region of the group heading; left and right edges share the same width as other sidebar rows.
fn group_toggle_rect(rect: RectI, y: i32) -> RectI {
    sidebar_row_rect(rect, y - 18, GROUP_TOGGLE_HEIGHT)
}

/// Hit rectangles of the five Vault action buttons, laid out leftward from the right edge of the heading row.
fn vault_action_rects(toggle: RectI) -> [RectI; 5] {
    let step = VAULT_ACTION_SIZE + VAULT_ACTION_GAP;
    let total = step * VAULT_ACTION_ICONS.len() as i32 - VAULT_ACTION_GAP;
    let right = toggle.right() - VAULT_ACTION_RIGHT_PAD;
    let y = toggle.y + (toggle.height - VAULT_ACTION_SIZE) / 2;
    std::array::from_fn(|index| {
        RectI::new(
            right - total + index as i32 * step,
            y,
            VAULT_ACTION_SIZE,
            VAULT_ACTION_SIZE,
        )
    })
}

/// Buttons are only shown when hovering the Vault heading row (including its inline action buttons).
fn vault_row_hovered(state: &AppState) -> bool {
    state.is_hovered(ids::TREE_GROUP_TOGGLE)
        || ids::VAULT_ACTIONS.iter().any(|id| state.is_hovered(*id))
}

/// Width occupied by the action button strip, reserved when truncating a vault name so the name does not overlap the buttons.
fn vault_actions_reserve() -> i32 {
    let step = VAULT_ACTION_SIZE + VAULT_ACTION_GAP;
    step * VAULT_ACTION_ICONS.len() as i32 - VAULT_ACTION_GAP + VAULT_ACTION_RIGHT_PAD + 4
}

/// Action button icon color: matches the vault name by default, brightens when that button is hovered.
fn vault_action_icon_color(state: &AppState, id: WidgetId) -> Color {
    if state.is_hovered(id) {
        pl_theme::TEXT
    } else {
        pl_theme::TEXT_FAINT
    }
}

/// Draw Vault row action buttons, showing them and registering hit regions only when the heading row is hovered.
/// Icons use the vault name's `TEXT_FAINT` by default; hovering a button brightens that button's icon.
fn draw_vault_actions(frame: &mut Frame, toggle: RectI, state: &AppState) {
    if !vault_row_hovered(state) {
        return;
    }
    for (index, rect) in vault_action_rects(toggle).iter().enumerate() {
        let id = ids::VAULT_ACTIONS[index];
        let hovered = state.is_hovered(id);
        if hovered {
            frame.round_rect(*rect, pl_theme::RADIUS, pl_theme::HOVER);
        }
        icons::draw_centered(
            frame,
            VAULT_ACTION_ICONS[index],
            *rect,
            VAULT_ACTION_ICON,
            vault_action_icon_color(state, id),
        );
        frame.hit_rect(id, *rect);
    }
}

/// Left padding of sidebar row backgrounds: add 3px to the real 8px margin to offset the 4px column gap of the middle panel.
/// The sidebar starts at `SIDEBAR_X=1`, so the distance from the window's left edge to the background is 12px, matching the 12px to the middle panel on the right.
const ROW_LEFT_PAD: i32 = 11;
/// Right padding of sidebar row backgrounds: matches the real right boundary of the sidebar and accommodates the scrollbar hit region.
const ROW_RIGHT_PAD: i32 = 8;

/// Unified hover, selection, and hit rectangles for sidebar list rows (Journals/Calendar and file tree rows).
/// Geometrically the left padding is 3px more than the right, but visually the distances from the window's left edge to the middle panel's left edge are equal on both sides.
fn sidebar_row_rect(rect: RectI, y: i32, height: i32) -> RectI {
    RectI::new(
        rect.x + ROW_LEFT_PAD,
        y,
        (rect.width - ROW_LEFT_PAD - ROW_RIGHT_PAD).max(1),
        height,
    )
}

/// Visible area of the file tree, with space reserved on the right for the scrollbar.
pub fn tree_viewport(rect: RectI, _state: &AppState) -> RectI {
    let top = rect.y + tree_top_offset();
    let bottom = rect.y + rect.height;
    sidebar_row_rect(rect, top, (bottom - top).max(1))
}

/// Text start position of the rename input box (in design coordinates), shared by drawing and click positioning.
fn tree_edit_text_x(state: &AppState, viewport: RectI) -> Option<i32> {
    let edit = state.tree_edit.as_ref()?;
    let rows = state.visible_tree_rows();
    let row = rows.get(state.tree_row_index(&edit.target)?)?;
    let indent = (row.depth as i32 * 14).min(viewport.width / 3);
    let gap = if row.is_dir {
        GROUP_CHEVRON_TEXT_GAP
    } else {
        TREE_FILE_TEXT_GAP
    };
    Some(viewport.x + ROW_ICON_X - ROW_LEFT_PAD + indent + gap)
}

/// Visual style of the in-place file-tree rename box.
fn tree_edit_style(editor: RectI, text_x: i32) -> TextInputStyle {
    TextInputStyle {
        selection_color: pl_theme::SELECTION,
        right_inset: 4,
        ..input_style(
            pl_theme::FONT_NAV,
            editor.height - 8,
            4,
            Some(tree_text_baseline(editor.y) - (editor.y + 4)),
            None,
            (text_x - editor.x - 4).max(0),
        )
    }
}

/// Convert an x coordinate inside the rename input box into a text byte index.
pub fn tree_edit_cursor_at(
    state: &AppState,
    viewport: RectI,
    measurer: &mut dyn TextMeasurer,
    x: i32,
) -> Option<usize> {
    let edit = state.tree_edit.as_ref()?;
    let text_x = tree_edit_text_x(state, viewport)?;
    let row = state.tree_row_index(&edit.target)?;
    let y = viewport.y - state.tree_scroll_y + row as i32 * pl_core::TREE_ROW_HEIGHT;
    let editor = RectI::new(viewport.x, y, viewport.width, pl_core::TREE_ROW_HEIGHT);
    Some(hit_text_input_or_measure(
        &edit.input,
        &tree_edit_style(editor, text_x),
        editor,
        (x, editor.y + editor.height / 2),
        measurer,
    ))
}

/// Truncate a filename to the available width so long names do not overlap the scrollbar.
fn fit_label(value: &str, max_width: f32, font_size: f32) -> String {
    ellipsize_text(value, max_width, font_size)
}

/// Leave one English character of space between the vault name and the chevron (the advance of `0`, i.e. 1ch).
fn trailing_chevron_gap(measurer: &mut dyn TextMeasurer) -> i32 {
    measurer.measure("0", pl_theme::FONT_META, None) as i32
}

/// Truncate a label by character count, ending with an ellipsis when it exceeds the limit.
fn truncate_label(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_owned();
    }
    let mut fitted: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    fitted.push('…');
    fitted
}

/// Truncate a label by real text width, ending with an ellipsis when it is too wide.
fn truncate_to_width(
    value: &str,
    max_width: f32,
    font_size: f32,
    measurer: &mut dyn TextMeasurer,
) -> String {
    ellipsize_text_measured(value, max_width, font_size, measurer)
}

/// Draw one file-tree row (hover/selection background, chevron, icon, label) at the given y
/// and register its hit region; shared by the scrolling rows and the pinned sticky rows.
/// The drop-target outline is only drawn for real rows, not for their pinned copies.
fn draw_tree_row(
    frame: &mut Frame,
    rect: RectI,
    viewport: RectI,
    state: &AppState,
    row: &pl_core::vault::TreeRow,
    id: WidgetId,
    y: i32,
    show_drop_target: bool,
) {
    let row_rect = sidebar_row_rect(rect, y, pl_core::TREE_ROW_HEIGHT);
    let selected = !row.is_dir
        && state
            .active_doc_path()
            .is_some_and(|active| active == row.path.as_path());
    let icon_color = if selected {
        pl_theme::SELECTION_TEXT
    } else {
        pl_theme::ICON
    };
    let label_color = if selected {
        pl_theme::SELECTION_TEXT
    } else {
        pl_theme::TEXT_SECONDARY
    };

    paint_hover_background(
        frame,
        row_rect,
        state.is_hovered(id),
        pl_theme::RADIUS,
        pl_theme::HOVER,
    );
    if selected {
        panel(frame, row_rect, pl_theme::SELECTION, pl_theme::RADIUS);
    }
    if show_drop_target && state.tree_drop_target() == Some(row.path.as_path()) {
        outlined_panel(
            frame,
            row_rect,
            4,
            pl_theme::SELECTION_DIM,
            pl_theme::ACCENT,
        );
    }
    frame.hit_rect(id, row_rect);

    let indent = (row.depth as i32 * 14).min(viewport.width / 3);
    let chevron_x = rect.x + ROW_ICON_X + indent;
    if row.is_dir {
        chevron(
            frame,
            chevron_x,
            y + 9,
            pl_theme::ICON,
            state.is_dir_expanded(&row.path),
        );
    }
    let icon_x = chevron_x;
    if !row.is_dir {
        tree_file_icon(frame, icon_x, y + TREE_FILE_ICON_Y_OFFSET, icon_color);
    }
    let text_x = icon_x
        + if row.is_dir {
            GROUP_CHEVRON_TEXT_GAP
        } else {
            TREE_FILE_TEXT_GAP
        };
    let available = (viewport.right() - text_x - 4).max(0) as f32;
    text(
        frame,
        text_x,
        tree_text_baseline(y),
        fit_label(&row.name, available, pl_theme::FONT_NAV),
        pl_theme::FONT_NAV,
        label_color,
    );
}

/// Pinned ancestor rows at the top of the viewport ("sticky scroll", as in common file
/// explorers): an opaque band is drawn first so rows scrolling underneath are hidden, then
/// each pinned row is drawn in its stacking slot with its own hit region, so clicking it
/// collapses that folder.
fn draw_sticky_tree_rows(frame: &mut Frame, rect: RectI, viewport: RectI, state: &AppState) {
    let sticky = state.sticky_tree_rows(viewport.height);
    if sticky.is_empty() {
        return;
    }
    let band = sidebar_row_rect(
        rect,
        viewport.y,
        sticky.len() as i32 * pl_core::TREE_ROW_HEIGHT,
    );
    frame.rect(band, pl_theme::WINDOW);
    for (slot, row) in sticky.iter().enumerate() {
        let y = viewport.y + slot as i32 * pl_core::TREE_ROW_HEIGHT;
        draw_tree_row(
            frame,
            rect,
            viewport,
            state,
            row,
            ids::tree_sticky(slot),
            y,
            false,
        );
    }
}

/// Draw the notes directory tree: the root row plus child rows expanded according to state, registering hit regions only within the viewport.
fn draw_file_tree(
    frame: &mut Frame,
    rect: RectI,
    state: &AppState,
    measurer: &mut dyn TextMeasurer,
) {
    let viewport = tree_viewport(rect, state);
    let rows = state.visible_tree_rows();
    let content_height = rows.len() as i32 * pl_core::TREE_ROW_HEIGHT;
    let max_scroll = (content_height - viewport.height).max(0);
    let scroll = state.tree_scroll_y.clamp(0, max_scroll);

    frame.push_clip(viewport);
    for (index, row) in rows.iter().enumerate() {
        let y = viewport.y - scroll + index as i32 * pl_core::TREE_ROW_HEIGHT;
        if y + pl_core::TREE_ROW_HEIGHT <= viewport.y || y >= viewport.bottom() {
            continue;
        }
        if state
            .tree_edit
            .as_ref()
            .is_some_and(|edit| edit.target == row.path)
        {
            continue;
        }
        draw_tree_row(
            frame,
            rect,
            viewport,
            state,
            row,
            ids::tree_node(index),
            y,
            true,
        );
    }
    draw_sticky_tree_rows(frame, rect, viewport, state);
    if state.file_tree.is_empty() {
        text(
            frame,
            viewport.x + 24,
            viewport.y + 16,
            pl_i18n::tr("Empty folder"),
            pl_theme::FONT_META,
            pl_theme::TEXT_FAINT,
        );
    }
    if let Some(edit) = &state.tree_edit {
        if let Some(index) = state.tree_row_index(&edit.target) {
            let row = rows.get(index);
            let y = viewport.y - scroll + index as i32 * pl_core::TREE_ROW_HEIGHT;
            if y >= viewport.y && y + pl_core::TREE_ROW_HEIGHT <= viewport.bottom() {
                let editor = RectI::new(viewport.x, y, viewport.width, pl_core::TREE_ROW_HEIGHT);
                outlined_panel(frame, editor, 4, pl_theme::INPUT, pl_theme::ACCENT);
                let is_dir = row.is_some_and(|row| row.is_dir);
                let indent = row
                    .map(|row| (row.depth as i32 * 14).min(viewport.width / 3))
                    .unwrap_or(0);
                let chevron_x = rect.x + ROW_ICON_X + indent;
                if is_dir {
                    chevron(
                        frame,
                        chevron_x,
                        y + 9,
                        pl_theme::ICON,
                        state.is_dir_expanded(&edit.target),
                    );
                }
                let icon_x = chevron_x;
                if !is_dir {
                    tree_file_icon(frame, icon_x, y + TREE_FILE_ICON_Y_OFFSET, pl_theme::ICON);
                }
                let text_x = tree_edit_text_x(state, viewport).unwrap_or(icon_x);
                draw_text_input(
                    frame,
                    &edit.input,
                    ids::TREE_EDIT,
                    editor,
                    &tree_edit_style(editor, text_x),
                    true,
                    measurer,
                );
            }
        }
    }
    frame.pop_clip();

    if max_scroll > 0 {
        let geometry = scrollbar_geometry(viewport.y, viewport.height, content_height, scroll);
        let hit_width = (rect.right() - viewport.right()).max(1);
        let hit = RectI::new(viewport.right(), viewport.y, hit_width, viewport.height);
        // The track hugs the right edge of the hit region, near the sidebar's right edge; the hit region occupies only the right padding of the background, without covering row backgrounds or entering the middle column.
        draw_scrollbar_with_hit(
            frame,
            hit.right() - 2,
            geometry,
            &ScrollbarStyle {
                track: pl_theme::TREE_SCROLL_TRACK,
                thumb: pl_theme::TREE_SCROLL_THUMB,
                thin: true,
            },
            ids::TREE_SCROLL,
            hit,
        );
    }
}

fn draw_item(
    frame: &mut Frame,
    rect: RectI,
    id: WidgetId,
    state: &AppState,
    y: i32,
    label: &str,
    icon: SidebarIcon,
    selected: bool,
    show_focus: bool,
) {
    let row = sidebar_row_rect(rect, y, 30);
    paint_hover_background(
        frame,
        row,
        state.is_hovered(id),
        pl_theme::RADIUS,
        pl_theme::HOVER,
    );
    if selected {
        panel(frame, row, pl_theme::SIDEBAR_SELECTION, pl_theme::RADIUS);
    }
    frame.hit_rect(id, row);

    let icon_color = if selected {
        pl_theme::SELECTION_TEXT
    } else {
        pl_theme::ICON
    };
    let icon_x = rect.x + ROW_ICON_X;
    let icon_y = y + 7;
    match icon {
        SidebarIcon::File => file_icon(frame, icon_x, icon_y, icon_color),
        SidebarIcon::Folder => folder_icon(frame, icon_x, icon_y, icon_color),
        SidebarIcon::Journals => icons::draw(frame, Icon::Journals, icon_x, icon_y, 16, icon_color),
        SidebarIcon::Calendar => icons::draw(frame, Icon::Calendar, icon_x, icon_y, 16, icon_color),
    }

    let label_color = if selected {
        pl_theme::SELECTION_TEXT
    } else {
        pl_theme::TEXT_SECONDARY
    };
    text(
        frame,
        icon_x + ICON_TEXT_GAP,
        row_text_baseline(icon_y),
        label,
        pl_theme::FONT_NAV,
        label_color,
    );

    if show_focus {
        text(
            frame,
            rect.right() - 42,
            icon_y + ROW_ICON_SIZE / 2 + GROUP_LABEL_BASELINE_OFFSET,
            "FOC",
            pl_theme::FONT_META,
            if selected {
                pl_theme::SELECTION_TEXT.with_alpha(170)
            } else {
                pl_theme::TEXT_FAINT
            },
        );
    }
}

/// Empty state when no folder is open: the hint wraps to the available width, the button shrinks with the column width and is centered, and colors follow the theme.
fn draw_no_folder_state(frame: &mut Frame, rect: RectI, state: &AppState) {
    let viewport = tree_viewport(rect, state);
    frame.push_clip(viewport);

    // Hint and button text is one size smaller than regular navigation text, matching the subdued hierarchy of the empty state.
    let font_size = pl_theme::FONT_HINT;
    let available = (viewport.width - NO_FOLDER_PADDING * 2).max(1) as f32;
    let lines = wrap_text("You have not yet opened a folder.", available, font_size);
    let text_top = viewport.y + NO_FOLDER_TEXT_TOP;
    for (index, line) in lines.iter().enumerate() {
        text(
            frame,
            viewport.x + NO_FOLDER_PADDING,
            text_top + 15 + index as i32 * NO_FOLDER_LINE_HEIGHT,
            line,
            font_size,
            pl_theme::TEXT_SECONDARY,
        );
    }

    let button_width = available.min(NO_FOLDER_BUTTON_MAX_WIDTH as f32) as i32;
    let button = RectI::new(
        viewport.x + (viewport.width - button_width) / 2,
        text_top + lines.len() as i32 * NO_FOLDER_LINE_HEIGHT + NO_FOLDER_BUTTON_GAP,
        button_width,
        NO_FOLDER_BUTTON_HEIGHT,
    );
    // Share the same background as the selected Journals/Calendar row; hovering only brightens it slightly within the same color family.
    let color = if state.is_hovered(ids::OPEN_FOLDER) {
        pl_theme::SELECTION_DIM
    } else {
        pl_theme::SIDEBAR_SELECTION
    };
    frame.round_rect(button, pl_theme::RADIUS, color);
    let label = "Open Folder";
    let label_width = approx_text_width(label, font_size) as i32;
    text(
        frame,
        button.x + (button.width - label_width) / 2,
        button.y + button.height / 2 + 5,
        label,
        font_size,
        pl_theme::SELECTION_TEXT,
    );
    frame.pop_clip();
    frame.hit_rect(ids::OPEN_FOLDER, button);
}

/// Once a vault is opened, the chevron is shown to the right of the name only on hover; otherwise the left chevron is always present.
fn draw_group(
    frame: &mut Frame,
    rect: RectI,
    y: i32,
    label: &str,
    expanded: bool,
    show_chevron: bool,
    show_trailing_chevron: bool,
    reserved_right: i32,
    measurer: &mut dyn TextMeasurer,
) {
    let toggle_rect = group_toggle_rect(rect, y);
    let center_y = toggle_rect.y + toggle_rect.height / 2;
    let chevron_x = rect.x + CHEVRON_X;
    if show_chevron {
        chevron(
            frame,
            chevron_x,
            center_y - CHEVRON_SIZE / 2,
            pl_theme::ICON,
            expanded,
        );
    }
    let label_x = chevron_x
        + if show_chevron {
            GROUP_CHEVRON_TEXT_GAP
        } else {
            0
        };
    let baseline = center_y + GROUP_LABEL_BASELINE_OFFSET;
    let label_color = pl_theme::TEXT_FAINT;
    let mut drawn = label.to_owned();
    let trailing_gap = if show_trailing_chevron {
        trailing_chevron_gap(measurer)
    } else {
        0
    };
    if reserved_right > 0 || show_trailing_chevron {
        // Reserve width for the right chevron and action buttons; in narrow columns truncate by real text width so the name does not overlap the buttons.
        // When a vault is open this reservation is permanent, so showing/hiding buttons on hover does not make the name width jump.
        let chevron_reserve = if show_trailing_chevron {
            (CHEVRON_SIZE - CHEVRON_INK_INSET + trailing_gap) as f32
        } else {
            0.0
        };
        let available =
            ((toggle_rect.right() - label_x) as f32 - reserved_right as f32 - chevron_reserve)
                .max(0.0);
        drawn = truncate_to_width(label, available, pl_theme::FONT_META, measurer);
    }
    frame.text_bold(
        label_x,
        baseline,
        drawn.as_str(),
        pl_theme::FONT_META,
        label_color,
        None,
        true,
    );
    if show_trailing_chevron {
        let label_width = measurer.measure(&drawn, pl_theme::FONT_META, None);
        chevron(
            frame,
            label_x + label_width as i32 + trailing_gap - CHEVRON_INK_INSET,
            center_y - CHEVRON_SIZE / 2,
            label_color,
            expanded,
        );
    }
}

/// Draw the left sidebar with selection state and hit regions.
pub fn draw_sidebar(
    frame: &mut Frame,
    rect: RectI,
    state: &AppState,
    measurer: &mut dyn TextMeasurer,
) {
    if state.sidebar_collapsed {
        return;
    }
    frame.rect(rect, pl_theme::WINDOW);

    let toggle_rect = sidebar_toggle_rect();
    paint_hover_background(
        frame,
        toggle_rect,
        state.is_hovered(ids::SIDEBAR_TOGGLE),
        pl_theme::RADIUS,
        pl_theme::HOVER,
    );
    tool_button(frame, toggle_rect, Icon::SidebarCollapse, pl_theme::ICON);
    frame.hit_rect(ids::SIDEBAR_TOGGLE, toggle_rect);

    for (index, entry) in pl_core::mock::sidebar_entries().iter().enumerate() {
        if entry.in_memory {
            continue;
        }
        draw_item(
            frame,
            rect,
            ids::sidebar_doc(index),
            state,
            rect.y + entry.offset_y,
            entry.label,
            entry.icon,
            state.active_tab_target() == Some(entry.target),
            entry.show_focus,
        );
    }

    let memory_y = rect.y + MEMORY_GROUP_Y;
    let toggle_rect = group_toggle_rect(rect, memory_y);
    // When any action button in the Vault row is hovered, the whole row keeps its hover background.
    if vault_row_hovered(state) {
        frame.round_rect(toggle_rect, pl_theme::RADIUS, pl_theme::HOVER);
    }
    frame.hit_rect(ids::TREE_GROUP_TOGGLE, toggle_rect);
    let group_label = memory_group_label(state);
    // Once a vault is opened, the heading occupies the original chevron column; the chevron is instead shown to the right of the name on hover.
    let vault_opened = !state.vault_root.as_os_str().is_empty();
    let show_chevron = !vault_opened;
    let row_hovered = vault_row_hovered(state);
    let show_trailing_chevron = vault_opened && row_hovered;
    draw_group(
        frame,
        rect,
        memory_y,
        &group_label,
        state.is_tree_root_expanded(),
        show_chevron,
        show_trailing_chevron,
        if vault_opened {
            vault_actions_reserve()
        } else {
            0
        },
        measurer,
    );
    if vault_opened {
        // Action button hit regions are registered after the group, but must stay visible when hovered.
        draw_vault_actions(frame, toggle_rect, state);
    }
    if !vault_opened {
        // The empty state follows group collapse: hide the hint and button when the heading is collapsed.
        if state.is_tree_root_expanded() {
            draw_no_folder_state(frame, rect, state);
        }
    } else {
        draw_file_tree(frame, rect, state, measurer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::TREE_FILE_ICON_SIZE;

    fn draw(frame: &mut Frame, rect: RectI, state: &AppState) {
        let mut measurer = rr_text::ApproxMeasurer;
        draw_sidebar(frame, rect, state, &mut measurer);
    }

    #[test]
    fn group_label_and_chevron_are_centered_in_hover_background() {
        let rect = RectI::new(0, 0, 260, 647);
        let y = rect.y + MEMORY_GROUP_Y;
        let toggle = group_toggle_rect(rect, y);
        let center_y = toggle.y + toggle.height / 2;
        let mut frame = Frame::new();
        let mut measurer = rr_text::ApproxMeasurer;
        draw_group(
            &mut frame,
            rect,
            y,
            "MEMORY",
            true,
            true,
            false,
            0,
            &mut measurer,
        );

        let (label_x, baseline) = frame
            .commands
            .iter()
            .find_map(|command| match command {
                rr_frame::DrawCommand::Text {
                    x,
                    text,
                    baseline_y,
                    ..
                } if text == "MEMORY" => Some((*x, *baseline_y)),
                _ => None,
            })
            .expect("group heading should draw text");
        let (chevron_x, chevron_y) = frame
            .commands
            .iter()
            .find_map(|command| match command {
                rr_frame::DrawCommand::Image {
                    x,
                    y,
                    width,
                    height,
                    ..
                } if *width == CHEVRON_SIZE && *height == CHEVRON_SIZE => Some((*x, *y)),
                _ => None,
            })
            .expect("group heading should draw chevron icon");

        assert!((baseline - GROUP_LABEL_BASELINE_OFFSET - center_y).abs() <= 1);
        assert!((chevron_y + CHEVRON_SIZE / 2 - center_y).abs() <= 1);
        assert_eq!(chevron_x, rect.x + CHEVRON_X);
        assert_eq!(label_x, chevron_x + GROUP_CHEVRON_TEXT_GAP);
    }

    #[test]
    fn tree_file_icon_aligns_with_sibling_folder_chevron() {
        let mut state = AppState::default();
        state.set_file_tree(
            std::path::PathBuf::from("notes"),
            vec![
                pl_core::vault::FileNode {
                    name: "folder".to_owned(),
                    path: std::path::PathBuf::from("folder"),
                    is_dir: true,
                    children: Vec::new(),
                },
                pl_core::vault::FileNode {
                    name: "note.md".to_owned(),
                    path: std::path::PathBuf::from("note.md"),
                    is_dir: false,
                    children: Vec::new(),
                },
            ],
        );
        let rect = RectI::new(0, 0, 260, 647);
        let mut frame = Frame::new();
        let mut measurer = rr_text::ApproxMeasurer;
        draw_file_tree(&mut frame, rect, &state, &mut measurer);

        let chevron_xs: Vec<i32> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                rr_frame::DrawCommand::Image {
                    x, width, height, ..
                } if *width == CHEVRON_SIZE && *height == CHEVRON_SIZE => Some(*x),
                _ => None,
            })
            .collect();
        let icon_xs: Vec<i32> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                rr_frame::DrawCommand::Image {
                    x, width, height, ..
                } if *width == TREE_FILE_ICON_SIZE && *height == TREE_FILE_ICON_SIZE => Some(*x),
                _ => None,
            })
            .collect();
        assert_eq!(chevron_xs, vec![rect.x + ROW_ICON_X]);
        assert_eq!(icon_xs, vec![rect.x + ROW_ICON_X]);
    }

    #[test]
    fn tree_edit_click_maps_x_to_cursor() {
        let name = "New Folder (2)";
        let mut state = AppState::default();
        state.set_file_tree(
            std::path::PathBuf::from("notes"),
            vec![pl_core::vault::FileNode {
                name: name.to_owned(),
                path: std::path::PathBuf::from(name),
                is_dir: true,
                children: Vec::new(),
            }],
        );
        state.begin_tree_edit(std::path::PathBuf::from(name), name.to_owned());
        let viewport = tree_viewport(RectI::new(0, 0, 260, 647), &state);
        let text_x = tree_edit_text_x(&state, viewport).unwrap();
        let mut measurer = rr_text::ApproxMeasurer;

        assert_eq!(
            tree_edit_cursor_at(&state, viewport, &mut measurer, text_x - 10),
            Some(0)
        );
        assert_eq!(
            tree_edit_cursor_at(&state, viewport, &mut measurer, text_x + 1),
            Some(0)
        );
        let first_char_width = measurer.measure("N", pl_theme::FONT_NAV, None);
        assert_eq!(
            tree_edit_cursor_at(
                &state,
                viewport,
                &mut measurer,
                text_x + first_char_width as i32 + 1
            ),
            Some("N".len())
        );
        assert_eq!(
            tree_edit_cursor_at(&state, viewport, &mut measurer, text_x + 1000),
            Some(name.len())
        );
    }

    #[test]
    fn tree_edit_selection_highlight_follows_measured_width() {
        struct WideUpperMeasurer;
        impl TextMeasurer for WideUpperMeasurer {
            fn measure(
                &mut self,
                text: &str,
                font_size: f32,
                _font_id: Option<rr_core::FontId>,
            ) -> f32 {
                text.chars()
                    .map(|character| {
                        if character.is_ascii_uppercase() {
                            font_size
                        } else {
                            font_size * 0.5
                        }
                    })
                    .sum()
            }
        }

        let name = "MEMORY";
        let mut state = AppState::default();
        state.set_file_tree(
            std::path::PathBuf::from("notes"),
            vec![pl_core::vault::FileNode {
                name: name.to_owned(),
                path: std::path::PathBuf::from(name),
                is_dir: false,
                children: Vec::new(),
            }],
        );
        state.begin_tree_edit(std::path::PathBuf::from(name), name.to_owned());
        let rect = RectI::new(0, 0, 260, 647);
        let mut frame = Frame::new();
        let mut measurer = WideUpperMeasurer;
        draw_file_tree(&mut frame, rect, &state, &mut measurer);

        let highlight = frame
            .commands
            .iter()
            .find_map(|command| match command {
                rr_frame::DrawCommand::FillRect { rect, color }
                    if *color == pl_theme::SELECTION =>
                {
                    Some(*rect)
                }
                _ => None,
            })
            .expect("rename select-all should draw a highlight");
        let measured = measurer.measure(name, pl_theme::FONT_NAV, None) as i32;
        assert!(
            highlight.width >= measured,
            "highlight width should cover the measured glyph width"
        );
    }

    #[test]
    fn nav_and_tree_rows_share_icon_and_text_columns() {
        let root = std::env::temp_dir().join(format!("pl-ui-align-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("note.md"), "# note").unwrap();
        let mut state = AppState::default();
        state.set_file_tree(
            root.clone(),
            vec![pl_core::vault::FileNode {
                name: "note.md".to_owned(),
                path: std::path::PathBuf::from("note.md"),
                is_dir: false,
                children: Vec::new(),
            }],
        );
        state.resize(1112, 647);

        let rect = RectI::new(0, 0, 260, 647);
        let mut frame = Frame::new();
        draw(&mut frame, rect, &state);

        let text_x = |label: &str| {
            frame
                .commands
                .iter()
                .find_map(|command| match command {
                    rr_frame::DrawCommand::Text { x, text, .. } if text == label => Some(*x),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing text {label}"))
        };
        let nav_text_x = rect.x + ROW_ICON_X + ICON_TEXT_GAP;
        let tree_text_x = rect.x + ROW_ICON_X + TREE_FILE_TEXT_GAP;
        for label in ["Journals", "Calendar"] {
            assert_eq!(text_x(label), nav_text_x);
        }
        let note_xs: Vec<i32> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                rr_frame::DrawCommand::Text { x, text, .. } if text == "note.md" => Some(*x),
                _ => None,
            })
            .collect();
        assert_eq!(note_xs, vec![tree_text_x]);
        assert!(
            tree_text_x < nav_text_x,
            "file tree text should be closer to the icon than navigation row text"
        );

        let icons_at_column = |size: i32| {
            frame
                .commands
                .iter()
                .filter(|command| {
                    matches!(
                        command,
                        rr_frame::DrawCommand::Image {
                            x,
                            width,
                            height,
                            ..
                        } if *x == rect.x + ROW_ICON_X
                            && *width == size
                            && *height == size
                    )
                })
                .count()
        };
        assert_eq!(
            icons_at_column(ROW_ICON_SIZE),
            2,
            "navigation rows still use 16px icons"
        );
        assert_eq!(
            icons_at_column(TREE_FILE_ICON_SIZE),
            1,
            "file tree file icons should use the smaller size"
        );

        let nav_row = sidebar_row_rect(rect, rect.y + 56, 30);
        let tree_row = sidebar_row_rect(rect, rect.y + 150, pl_core::TREE_ROW_HEIGHT);
        let vault_row = group_toggle_rect(rect, rect.y + MEMORY_GROUP_Y);
        assert_eq!(
            (nav_row.x, nav_row.width),
            (tree_row.x, tree_row.width),
            "hover backgrounds of navigation rows and file tree rows should align left and right and have equal length"
        );
        assert_eq!(
            (nav_row.x, nav_row.width),
            (vault_row.x, vault_row.width),
            "hover background of the Vault group heading row should align left and right with other rows and have equal length"
        );
        assert_eq!(nav_row.x - rect.x, ROW_LEFT_PAD);
        assert_eq!(rect.right() - nav_row.right(), ROW_RIGHT_PAD);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tree_scrollbar_hit_stays_in_row_right_gap() {
        let rect = RectI::new(1, 4, 219, 639);
        let nodes: Vec<pl_core::vault::FileNode> = (0..40)
            .map(|index| pl_core::vault::FileNode {
                name: format!("note-{index}.md"),
                path: std::path::PathBuf::from(format!("notes/note-{index}.md")),
                is_dir: false,
                children: Vec::new(),
            })
            .collect();
        let mut state = AppState::default();
        state.set_file_tree(std::path::PathBuf::from("notes"), nodes);
        let mut frame = Frame::new();
        draw_file_tree(&mut frame, rect, &state, &mut rr_text::ApproxMeasurer);

        let row = sidebar_row_rect(rect, rect.y + 150, pl_core::TREE_ROW_HEIGHT);
        let scroll = frame
            .hits
            .regions()
            .iter()
            .find(|region| region.id == ids::TREE_SCROLL)
            .expect("scrollbar hit region should be registered");
        assert_eq!(scroll.rect.x, row.right());
        assert_eq!(scroll.rect.right(), rect.right());
        assert!(scroll.rect.width > 0);
    }

    #[test]
    fn sticky_ancestor_rows_draw_over_top_of_tree_viewport() {
        let node =
            |name: &str, path: &str, is_dir: bool, children: Vec<pl_core::vault::FileNode>| {
                pl_core::vault::FileNode {
                    name: name.to_owned(),
                    path: std::path::PathBuf::from(path),
                    is_dir,
                    children,
                }
            };
        let mut state = AppState::default();
        state.set_file_tree(
            std::path::PathBuf::from("vault"),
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
        state.expand_tree_dir(std::path::PathBuf::from("a"));
        state.expand_tree_dir(std::path::PathBuf::from("a/b"));
        // Scroll so the file inside b is the first visible row: a and b stay pinned.
        state.tree_scroll_y = 2 * pl_core::TREE_ROW_HEIGHT;

        let rect = RectI::new(0, 0, 260, 647);
        let viewport = tree_viewport(rect, &state);
        let mut frame = Frame::new();
        draw_file_tree(&mut frame, rect, &state, &mut rr_text::ApproxMeasurer);

        let sticky_rects: Vec<RectI> = frame
            .hits
            .regions()
            .iter()
            .filter(|region| ids::tree_sticky_slot(region.id).is_some())
            .map(|region| region.rect)
            .collect();
        assert_eq!(sticky_rects.len(), 2);
        assert_eq!(sticky_rects[0].y, viewport.y);
        assert_eq!(sticky_rects[1].y, viewport.y + pl_core::TREE_ROW_HEIGHT);
        // Pinned rows win hit testing over rows scrolled underneath them.
        assert_eq!(
            frame
                .hits
                .hit_test(sticky_rects[0].x + 4, sticky_rects[0].y + 4),
            Some(ids::tree_sticky(0))
        );
        // Each pinned folder row is drawn with its label inside its stacking slot.
        for (slot, name) in ["a", "b"].iter().enumerate() {
            let baseline = frame
                .commands
                .iter()
                .find_map(|command| match command {
                    rr_frame::DrawCommand::Text {
                        text, baseline_y, ..
                    } if text == name => Some(*baseline_y),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("pinned row {name} should be drawn"));
            let slot_y = viewport.y + slot as i32 * pl_core::TREE_ROW_HEIGHT;
            assert_eq!(baseline, tree_text_baseline(slot_y));
        }
    }

    #[test]
    fn row_background_visual_gaps_are_balanced() {
        // Match the real sidebar: starts at x=1, right edge 220, middle panel starts at 224.
        let rect = RectI::new(1, 4, 219, 639);
        let row = sidebar_row_rect(rect, rect.y + 56, 30);

        assert_eq!(row.x - rect.x, ROW_LEFT_PAD);
        assert_eq!(rect.right() - row.right(), ROW_RIGHT_PAD);
        // Window left edge at x=0; the right visible boundary is the middle panel's left edge, rect.right() + PANEL_INSET.
        assert_eq!(row.x, rect.right() + pl_core::PANEL_INSET - row.right());
    }

    #[test]
    fn row_labels_are_vertically_centered_with_icons() {
        let root = std::env::temp_dir().join(format!("pl-ui-center-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("note.md"), "# note").unwrap();
        let mut state = AppState::default();
        state.set_file_tree(
            root.clone(),
            vec![pl_core::vault::FileNode {
                name: "note.md".to_owned(),
                path: std::path::PathBuf::from("note.md"),
                is_dir: false,
                children: Vec::new(),
            }],
        );
        state.resize(1112, 647);
        let rect = RectI::new(0, 0, 260, 647);
        let mut frame = Frame::new();
        draw(&mut frame, rect, &state);

        let icons: Vec<(i32, i32)> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                rr_frame::DrawCommand::Image {
                    x,
                    y,
                    width,
                    height,
                    ..
                } if *x == rect.x + ROW_ICON_X
                    && ((*width == ROW_ICON_SIZE && *height == ROW_ICON_SIZE)
                        || (*width == TREE_FILE_ICON_SIZE && *height == TREE_FILE_ICON_SIZE)) =>
                {
                    Some((*y, *width))
                }
                _ => None,
            })
            .collect();
        assert_eq!(icons.len(), 3);

        for label in ["Journals", "Calendar", "note.md"] {
            let baseline = frame
                .commands
                .iter()
                .find_map(|command| match command {
                    rr_frame::DrawCommand::Text {
                        text, baseline_y, ..
                    } if text == label => Some(*baseline_y),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing text {label}"));
            assert!(
                icons
                    .iter()
                    .any(|&(icon_y, size)| baseline == icon_y + size / 2 + ROW_TEXT_BASELINE_OFFSET),
                "{label}'s text baseline should be vertically centered with the icon in the same row"
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn nav_selection_uses_muted_sidebar_color() {
        let brightness = |color: rr_core::Color| color.r as u32 + color.g as u32 + color.b as u32;
        assert!(
            brightness(pl_theme::SIDEBAR_SELECTION) < brightness(pl_theme::SELECTION),
            "left panel selection background should be darker than the text selection"
        );

        let mut state = AppState::default();
        state.tabs = pl_core::mock::initial_tabs();
        state.active_tab = 1;
        let rect = RectI::new(0, 0, 260, 647);
        let mut frame = Frame::new();
        draw(&mut frame, rect, &state);

        let journals_row = sidebar_row_rect(rect, rect.y + 56, 30);
        let selected_color = frame.commands.iter().find_map(|command| match command {
            rr_frame::DrawCommand::RoundRect { rect, color, .. } if *rect == journals_row => {
                Some(*color)
            }
            _ => None,
        });
        assert_eq!(selected_color, Some(pl_theme::SIDEBAR_SELECTION));
    }

    #[test]
    fn no_folder_state_shows_vscode_empty_state() {
        let mut state = AppState::default();
        state.set_tree_state(true, Vec::new());
        assert!(state.vault_root.as_os_str().is_empty());
        let rect = RectI::new(0, 0, 260, 647);
        let mut frame = Frame::new();
        draw(&mut frame, rect, &state);

        let texts: Vec<&str> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                rr_frame::DrawCommand::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&"No Folder Opened"));
        assert!(texts.contains(&"Open Folder"));
        let hint: Vec<&str> = texts
            .iter()
            .copied()
            .filter(|value| {
                *value != "No Folder Opened"
                    && *value != "Open Folder"
                    && *value != "Journals"
                    && *value != "Calendar"
            })
            .collect();
        assert_eq!(hint.join(" "), "You have not yet opened a folder.");
        assert!(!texts.contains(&"MEMORY"));
        assert!(!texts.contains(&"Empty folder"));
        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| region.id == ids::OPEN_FOLDER));
    }

    #[test]
    fn no_folder_state_adapts_to_sidebar_width() {
        let mut state = AppState::default();
        state.set_tree_state(true, Vec::new());
        let draw = |width: i32| {
            let rect = RectI::new(0, 0, width, 647);
            let mut frame = Frame::new();
            draw(&mut frame, rect, &state);
            let viewport = tree_viewport(rect, &state);
            let hint_lines = frame
                .commands
                .iter()
                .filter(|command| match command {
                    rr_frame::DrawCommand::Text {
                        text, baseline_y, ..
                    } => *baseline_y >= viewport.y && text != "Open Folder",
                    _ => false,
                })
                .count();
            let button = frame
                .commands
                .iter()
                .find_map(|command| match command {
                    rr_frame::DrawCommand::RoundRect { rect, color, .. }
                        if *color == pl_theme::SIDEBAR_SELECTION =>
                    {
                        Some(*rect)
                    }
                    _ => None,
                })
                .expect("button background should match the sidebar selected row");
            (hint_lines, button, viewport)
        };

        let (wide_lines, wide_button, wide_viewport) = draw(360);
        let (narrow_lines, narrow_button, narrow_viewport) = draw(160);
        assert!(
            narrow_lines > wide_lines,
            "a narrow column should wrap the hint into more lines, got {narrow_lines} vs {wide_lines}"
        );
        assert!(
            narrow_button.width < wide_button.width,
            "button width should shrink with the left column, got {} vs {}",
            narrow_button.width,
            wide_button.width
        );
        for (button, viewport) in [
            (wide_button, wide_viewport),
            (narrow_button, narrow_viewport),
        ] {
            assert!(button.x >= viewport.x && button.right() <= viewport.right());
        }
    }

    #[test]
    fn collapsing_group_hides_no_folder_state() {
        let mut state = AppState::default();
        state.set_tree_state(true, Vec::new());
        let rect = RectI::new(0, 0, 260, 647);
        let mut frame = Frame::new();
        draw(&mut frame, rect, &state);
        assert!(frame
            .hits
            .regions()
            .iter()
            .any(|region| region.id == ids::OPEN_FOLDER));

        state.toggle_tree_root();
        let mut frame = Frame::new();
        draw(&mut frame, rect, &state);
        assert!(!frame
            .hits
            .regions()
            .iter()
            .any(|region| region.id == ids::OPEN_FOLDER));
        let hint_drawn = frame.commands.iter().any(|command| {
            matches!(
                command,
                rr_frame::DrawCommand::Text { text, .. }
                    if text == "Open Folder" || text.contains("folder")
            )
        });
        assert!(
            !hint_drawn,
            "collapsing should hide the empty-state hint and button"
        );
    }

    #[test]
    fn memory_group_label_uses_opened_folder_name() {
        let mut state = AppState::default();
        state.set_file_tree(std::path::PathBuf::from("D:/notes/MyVault"), Vec::new());
        assert_eq!(memory_group_label(&state), "MYVAULT");

        let rect = RectI::new(0, 0, 260, 647);
        let mut frame = Frame::new();
        draw(&mut frame, rect, &state);
        let opened_folder_drawn = frame.commands.iter().any(|command| {
            matches!(
                command,
                rr_frame::DrawCommand::Text { text, .. } if text == "MYVAULT"
            )
        });
        assert!(opened_folder_drawn);
        let label_x = frame
            .commands
            .iter()
            .find_map(|command| match command {
                rr_frame::DrawCommand::Text { x, text, .. } if text == "MYVAULT" => Some(*x),
                _ => None,
            })
            .expect("vault name should be drawn");
        assert_eq!(label_x, rect.x + CHEVRON_X);
        let chevrons = frame
            .commands
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    rr_frame::DrawCommand::Image {
                        width, height, ..
                    } if *width == CHEVRON_SIZE && *height == CHEVRON_SIZE
                )
            })
            .count();
        assert_eq!(
            chevrons, 0,
            "no group chevron should be drawn when a vault is open"
        );
        assert!(!frame
            .hits
            .regions()
            .iter()
            .any(|region| region.id == ids::OPEN_FOLDER));
    }

    #[test]
    fn vault_group_trailing_chevron_appears_only_on_hover_right_of_label() {
        let mut state = AppState::default();
        state.set_file_tree(std::path::PathBuf::from("D:/notes/MyVault"), Vec::new());
        let rect = RectI::new(0, 0, 260, 647);

        let draw_frame = |state: &AppState| {
            let mut frame = Frame::new();
            draw(&mut frame, rect, state);
            frame
        };
        let chevrons = |frame: &Frame| {
            frame
                .commands
                .iter()
                .filter_map(|command| match command {
                    rr_frame::DrawCommand::Image {
                        x, width, height, ..
                    } if *width == CHEVRON_SIZE && *height == CHEVRON_SIZE => Some(*x),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };

        // No right chevron is shown when not hovered.
        assert!(chevrons(&draw_frame(&state)).is_empty());
        // When the group row is hovered, show a chevron to the right of the vault name.
        state.set_hovered(Some(ids::TREE_GROUP_TOGGLE));
        let frame = draw_frame(&state);
        let chevron_xs = chevrons(&frame);
        assert_eq!(chevron_xs.len(), 1);
        let label_x = frame
            .commands
            .iter()
            .find_map(|command| match command {
                rr_frame::DrawCommand::Text { x, text, .. } if text == "MYVAULT" => Some(*x),
                _ => None,
            })
            .expect("vault name should be drawn");
        assert!(
            chevron_xs[0] > label_x,
            "chevron should be to the right of the vault name"
        );

        // When collapsed, the chevron direction flips (via the expanded parameter), but it still appears only on hover.
        state.toggle_tree_root();
        assert!(!state.is_tree_root_expanded());
        assert_eq!(chevrons(&draw_frame(&state)).len(), 1);
        state.set_hovered(None);
        assert!(chevrons(&draw_frame(&state)).is_empty());
    }

    #[test]
    fn long_vault_label_is_capped_and_chevron_stays_clear() {
        let long_name = "AVeryLongVaultFolderNameForTesting";
        let mut state = AppState::default();
        state.set_file_tree(
            std::path::PathBuf::from(format!("D:/notes/{long_name}")),
            Vec::new(),
        );
        let capped = memory_group_label(&state);
        assert!(capped.chars().count() <= MAX_VAULT_LABEL_CHARS);
        assert!(
            capped.ends_with('…'),
            "an overlong name should end with an ellipsis"
        );

        let rect = RectI::new(0, 0, 260, 647);
        state.set_hovered(Some(ids::TREE_GROUP_TOGGLE));
        let mut frame = Frame::new();
        draw(&mut frame, rect, &state);

        let (label_x, label) = frame
            .commands
            .iter()
            .find_map(|command| match command {
                rr_frame::DrawCommand::Text { x, text, .. } if text.starts_with("AVERYLONG") => {
                    Some((*x, text.as_str()))
                }
                _ => None,
            })
            .expect("truncated vault name should be drawn");
        let chevron_x = frame
            .commands
            .iter()
            .find_map(|command| match command {
                rr_frame::DrawCommand::Image {
                    x, width, height, ..
                } if *width == CHEVRON_SIZE && *height == CHEVRON_SIZE => Some(*x),
                _ => None,
            })
            .expect("right chevron should be drawn on hover");
        let mut measurer = rr_text::ApproxMeasurer;
        let label_right = label_x + measurer.measure(label, pl_theme::FONT_META, None) as i32;
        let ink_left = chevron_x + CHEVRON_INK_INSET;
        assert!(
            ink_left > label_right,
            "chevron stroke should be to the right of the name without overlap (name right edge {label_right}, stroke {ink_left})"
        );
        assert_eq!(
            ink_left - label_right,
            trailing_chevron_gap(&mut measurer),
            "there should be one English character of space between the chevron and the name"
        );
        let toggle_right = group_toggle_rect(rect, rect.y + MEMORY_GROUP_Y).right();
        assert!(
            chevron_x + CHEVRON_SIZE <= toggle_right,
            "chevron should not extend beyond the group hover area"
        );
    }

    #[test]
    fn vault_actions_show_only_on_row_hover_with_label_color() {
        let mut state = AppState::default();
        state.set_file_tree(std::path::PathBuf::from("D:/notes/MyVault"), Vec::new());
        let rect = RectI::new(0, 0, 360, 647);

        let has_hit = |state: &AppState, id| {
            let mut frame = Frame::new();
            draw(&mut frame, rect, state);
            frame.hits.regions().iter().any(|region| region.id == id)
        };
        for id in ids::VAULT_ACTIONS {
            assert!(
                !has_hit(&state, id),
                "action button hit regions should not be registered when not hovered"
            );
        }

        state.set_hovered(Some(ids::TREE_GROUP_TOGGLE));
        let mut frame = Frame::new();
        draw(&mut frame, rect, &state);
        for id in ids::VAULT_ACTIONS {
            assert!(
                frame.hits.regions().iter().any(|region| region.id == id),
                "action button hit regions should be registered when the heading row is hovered"
            );
        }
        // The five icons are drawn in the vault name color (the vault name itself is drawn as a separate text command).
        let vault_icons = frame
            .commands
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    rr_frame::DrawCommand::Image {
                        width,
                        height,
                        ..
                    } if *width == VAULT_ACTION_ICON && *height == VAULT_ACTION_ICON
                )
            })
            .count();
        assert_eq!(vault_icons, VAULT_ACTION_ICONS.len());

        // Icons are rasterized from pl_theme::TEXT_FAINT; check that the color matches the vault name text.
        let label_color = frame.commands.iter().find_map(|command| match command {
            rr_frame::DrawCommand::Text { text, color, .. } if text == "MYVAULT" => Some(*color),
            _ => None,
        });
        assert_eq!(label_color, Some(pl_theme::TEXT_FAINT));
    }

    #[test]
    fn hovering_vault_action_keeps_row_hovered_and_highlights_that_icon() {
        let mut state = AppState::default();
        state.set_file_tree(std::path::PathBuf::from("D:/notes/MyVault"), Vec::new());
        let rect = RectI::new(0, 0, 360, 647);
        let toggle = group_toggle_rect(rect, rect.y + MEMORY_GROUP_Y);

        // Hovering an action button: the whole row is still considered hovered and the button hit region is still registered.
        state.set_hovered(Some(ids::VAULT_REFRESH));
        assert!(vault_row_hovered(&state));
        let mut frame = Frame::new();
        draw(&mut frame, rect, &state);
        assert!(frame.commands.iter().any(|command| matches!(
            command,
            rr_frame::DrawCommand::RoundRect { rect, color, .. }
                if *rect == toggle && *color == pl_theme::HOVER
        )));
        for id in ids::VAULT_ACTIONS {
            assert!(frame.hits.regions().iter().any(|region| region.id == id));
        }

        // Only the hovered button's icon is brightened; the rest stay dim, matching the name.
        assert_eq!(
            vault_action_icon_color(&state, ids::VAULT_REFRESH),
            pl_theme::TEXT
        );
        assert_eq!(
            vault_action_icon_color(&state, ids::VAULT_NEW_FILE),
            pl_theme::TEXT_FAINT
        );
    }

    #[test]
    fn vault_actions_layout_stays_inside_row_and_clears_name() {
        let mut state = AppState::default();
        let name = "AVeryLongVaultFolderNameForTesting";
        state.set_file_tree(
            std::path::PathBuf::from(format!("D:/notes/{name}")),
            Vec::new(),
        );
        state.set_hovered(Some(ids::TREE_GROUP_TOGGLE));
        let rect = RectI::new(0, 0, 260, 647);
        let mut frame = Frame::new();
        draw(&mut frame, rect, &state);

        let toggle = group_toggle_rect(rect, rect.y + MEMORY_GROUP_Y);
        let rects = vault_action_rects(toggle);
        assert_eq!(rects.len(), ids::VAULT_ACTIONS.len());
        let total = (VAULT_ACTION_SIZE + VAULT_ACTION_GAP) * VAULT_ACTION_ICONS.len() as i32
            - VAULT_ACTION_GAP;
        assert_eq!(rects[0].x, toggle.right() - VAULT_ACTION_RIGHT_PAD - total);
        assert!(rects.last().unwrap().right() <= toggle.right());
        for pair in rects.windows(2) {
            assert_eq!(pair[1].x - pair[0].right(), VAULT_ACTION_GAP);
        }

        let label_right = frame
            .commands
            .iter()
            .find_map(|command| match command {
                rr_frame::DrawCommand::Text { x, text, .. } if text.starts_with("AVERYLONG") => {
                    Some(x + super::approx_text_width(text, pl_theme::FONT_META) as i32)
                }
                _ => None,
            })
            .expect("truncated vault name should be drawn");
        assert!(
            label_right < rects[0].x,
            "vault name should not overlap the action buttons"
        );
    }

    #[test]
    fn close_vault_returns_to_empty_state() {
        let mut state = AppState::default();
        state.set_file_tree(std::path::PathBuf::from("D:/notes/MyVault"), Vec::new());
        state.close_vault();
        assert!(state.vault_root.as_os_str().is_empty());
        assert!(state.file_tree.is_empty());
        assert!(state.is_tree_root_expanded());
        assert_eq!(memory_group_label(&state), "No Folder Opened");
    }
}
