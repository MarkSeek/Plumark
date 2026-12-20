//! Right panel: Chat/Related tabs, message list, related content, and the bottom input area.

use pl_core::{
    ids,
    mock::{ChatMessageState, ChatRole},
    text_layout::{chat_tool_lines, wrap_text},
    AppState, ChatMessageBody, ChatMode, SidePanelPage, CHAT_BUBBLE_PADDING, CHAT_INPUT_BOTTOM_GAP,
    CHAT_INPUT_LINE_HEIGHT, CHAT_INPUT_RESIZE_MARGIN, CHAT_LIST_BOTTOM_GAP,
    CHAT_LIST_HEADER_HEIGHT, CHAT_MESSAGE_GAP, CHAT_MESSAGE_LINE_HEIGHT, CHAT_STATUS_LINE_HEIGHT,
    CHAT_TEXT_FONT_SIZE, CHAT_TEXT_WIDTH_INSET, CHAT_TOOL_FONT_SIZE, CHAT_TOOL_LINE_HEIGHT,
    WYSIWYG_TOP_PADDING,
};
use rr_core::{RectI, WidgetId};
use rr_frame::Frame;

use crate::chrome::draw_window_controls;
use crate::icons::{self, Icon};
use crate::primitives::{
    approx_text_width, caret, chat_icon, hover_background, outlined_panel, panel, related_icon,
    scrollbar, send_icon, text, top_bar_y,
};

/// Icon sizes and baseline compensation for the top Chat/Related tabs: the visible center of the glyphs is about 5px above the baseline.
const CHAT_TAB_ICON_SIZE: i32 = 16;
const RELATED_TAB_ICON_SIZE: i32 = 18;
const TAB_LABEL_CENTER_OFFSET: i32 = 5;

/// Tab icons and text share the top bar center so their visible centers do not drift apart.
fn tab_icon_y(rect_y: i32, icon_size: i32) -> i32 {
    rect_y + pl_theme::TAB_BAR_CENTER - icon_size / 2
}

fn tab_label_baseline(rect_y: i32) -> i32 {
    rect_y + pl_theme::TAB_BAR_CENTER + TAB_LABEL_CENTER_OFFSET
}

/// Empty Chat hint text: wrap to the available width of the right panel, then center it as a whole.
const QA_EMPTY_HINT: &str =
    "Q&A mode only reads notes and never modifies files. Try: \"Summarize my recent notes\" or \"Which notes mention tasks?\"";
const AGENT_EMPTY_HINT: &str =
    "Agent mode can read and modify notes. Try: \"Create a to-do list for this week\" or \"Add meeting minutes to the weekly report\"";
const CHAT_EMPTY_HINT_LINE_HEIGHT: i32 = 20;
const CHAT_EMPTY_HINT_INSET: i32 = 16;
/// The visible center of the glyphs is about 5px above the baseline; when centering, shift the baseline down accordingly.
const CHAT_EMPTY_HINT_BASELINE_OFFSET: i32 = 5;

/// Wrap text to the width of the message area and return the x and baseline y for drawing each line.
fn centered_chat_hint(list_rect: RectI, mode: ChatMode) -> Vec<(i32, i32, String)> {
    let hint = match mode {
        ChatMode::Qa => QA_EMPTY_HINT,
        ChatMode::Agent => AGENT_EMPTY_HINT,
    };
    let hint = pl_i18n::tr(hint);
    let max_width = (list_rect.width - CHAT_EMPTY_HINT_INSET * 2).max(1) as f32;
    let lines = wrap_text(&hint, max_width, pl_theme::FONT_HINT);
    let first_baseline = list_rect.y + list_rect.height / 2
        - (lines.len() as i32 - 1) * CHAT_EMPTY_HINT_LINE_HEIGHT / 2
        + CHAT_EMPTY_HINT_BASELINE_OFFSET;
    lines
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let line_width = approx_text_width(&line, pl_theme::FONT_HINT).ceil() as i32;
            let x = list_rect.x + ((list_rect.width - line_width) / 2).max(0);
            let baseline_y = first_baseline + index as i32 * CHAT_EMPTY_HINT_LINE_HEIGHT;
            (x, baseline_y, line)
        })
        .collect()
}

/// Vertical padding of the user question bubble: just enough to wrap the glyphs, avoiding blank space at the bottom.
const CHAT_USER_BUBBLE_PADDING: i32 = 3;
/// The visible center of a 14px glyph is about 5px above the baseline; take the midpoint of the line height for the first baseline and shift it down by that distance,
/// so the text as a whole is vertically centered in the bubble background (also true for multiple lines).
const CHAT_USER_BASELINE_OFFSET: i32 = CHAT_MESSAGE_LINE_HEIGHT / 2 + 5;

/// Grab thickness and hit priority of the top-edge handle; it must override the hit regions of the input box and message list.
const CHAT_INPUT_RESIZE_GRIP: i32 = 6;
const CHAT_INPUT_RESIZE_LAYER: u32 = 900;

/// Visible area of the rounded input box: inset left and right, with space reserved at the bottom; shared by drawing and hit testing.
fn chat_composer_rect(rect: RectI, height: i32) -> RectI {
    RectI::new(
        rect.x + 12,
        rect.y + rect.height - CHAT_INPUT_BOTTOM_GAP - height - CHAT_INPUT_RESIZE_MARGIN,
        rect.width - 24,
        height.max(1),
    )
}

/// Single-line text hit region of the Chat input box, retained for legacy layout calculations.
pub fn chat_input_rect(rect: RectI, height: i32) -> RectI {
    let composer = chat_composer_rect(rect, height);
    RectI::new(composer.x + 10, composer.y + 6, composer.width - 58, 24)
}

/// Wrappable text area of the Chat input box, shared by drawing, hit testing, and caret positioning.
/// The bottom action row sits below the text area, so only 10px of padding is needed on each side here, using as much of the input box width as possible.
pub fn chat_input_text_rect(rect: RectI, height: i32) -> RectI {
    let composer = chat_composer_rect(rect, height);
    RectI::new(
        composer.x + 10,
        composer.y + 6,
        (composer.width - 20).max(1),
        (composer.height - 46).max(CHAT_INPUT_LINE_HEIGHT),
    )
}

/// Maximum number of wrapped lines that can be fully displayed in the input text area.
pub fn chat_input_visible_lines(rect: RectI, height: i32) -> i32 {
    (chat_input_text_rect(rect, height).height / CHAT_INPUT_LINE_HEIGHT).max(1)
}

/// Hidden drag region along the top edge of the Chat input box, with its lower edge flush against the top of the input box.
pub fn chat_input_resize_rect(rect: RectI, height: i32) -> RectI {
    RectI::new(
        rect.x + 12,
        chat_composer_rect(rect, height).y - CHAT_INPUT_RESIZE_GRIP,
        rect.width - 24,
        CHAT_INPUT_RESIZE_GRIP,
    )
}

/// Chat mode selection menu: two items of equal height and width, opening near the button and flipping at canvas edges.
const CHAT_MODE_MENU_WIDTH: i32 = 112;
const CHAT_MODE_MENU_ITEM_HEIGHT: i32 = 30;
const CHAT_MODE_MENU_PADDING: i32 = 4;

pub fn chat_mode_menu_height() -> i32 {
    CHAT_MODE_MENU_PADDING * 2 + CHAT_MODE_MENU_ITEM_HEIGHT * 2
}

/// Logical-pixel rectangle of the chat mode selection menu; flips left/up and clamps within the canvas when near the right/bottom edge.
pub fn chat_mode_menu_rect(state: &AppState, anchor: (i32, i32)) -> RectI {
    let width = CHAT_MODE_MENU_WIDTH.min(state.canvas_width());
    let height = chat_mode_menu_height().min(state.canvas_height());
    let x = if anchor.0 + width <= state.canvas_width() {
        anchor.0
    } else {
        anchor.0 - width
    };
    let y = if anchor.1 + height <= state.canvas_height() {
        anchor.1
    } else {
        anchor.1 - height
    };
    RectI::new(
        x.clamp(0, (state.canvas_width() - width).max(0)),
        y.clamp(0, (state.canvas_height() - height).max(0)),
        width,
        height,
    )
}

/// Draw the chat mode selection menu and register the hit region of each of the two items.
pub fn draw_chat_mode_menu(frame: &mut Frame, state: &AppState, rect: RectI) {
    outlined_panel(frame, rect, 6, pl_theme::ELEVATED, pl_theme::BORDER);
    for (index, mode) in [ChatMode::Qa, ChatMode::Agent].into_iter().enumerate() {
        let id = ids::chat_mode_menu(index);
        let item_rect = RectI::new(
            rect.x + 4,
            rect.y + CHAT_MODE_MENU_PADDING + index as i32 * CHAT_MODE_MENU_ITEM_HEIGHT,
            rect.width - 8,
            CHAT_MODE_MENU_ITEM_HEIGHT,
        );
        let active = state.chat_mode == mode;
        if active || state.is_hovered(id) {
            frame.round_rect(item_rect, 4, pl_theme::ACTIVE);
        }
        let icon = match mode {
            ChatMode::Qa => Icon::Spark,
            ChatMode::Agent => Icon::Agent,
        };
        let icon_rect = RectI::new(
            item_rect.x + 8,
            item_rect.y + (CHAT_MODE_MENU_ITEM_HEIGHT - 14) / 2,
            14,
            14,
        );
        icons::draw_centered(
            frame,
            icon,
            icon_rect,
            14,
            if active {
                pl_theme::ACCENT
            } else {
                pl_theme::ICON
            },
        );
        text(
            frame,
            item_rect.x + 30,
            item_rect.y + CHAT_MODE_MENU_ITEM_HEIGHT - 9,
            mode.label(),
            pl_theme::FONT_HINT,
            if active {
                pl_theme::ACCENT
            } else {
                pl_theme::TEXT
            },
        );
        frame.hit_rect(id, item_rect);
    }
}

/// Scrollable area of the Chat message list, shared by drawing and hit testing.
pub fn chat_list_rect(rect: RectI, input_height: i32) -> RectI {
    let list_top = rect.y + CHAT_LIST_HEADER_HEIGHT;
    let list_bottom = rect.y + rect.height
        - input_height
        - CHAT_INPUT_BOTTOM_GAP
        - CHAT_INPUT_RESIZE_MARGIN
        - CHAT_LIST_BOTTOM_GAP;
    RectI::new(
        rect.x + 10,
        list_top,
        rect.width - 20,
        (list_bottom - list_top).max(0),
    )
}

/// Travel range of the Chat scrollbar thumb, shared by drag mapping and drawing.
pub fn chat_scroll_travel(rect: RectI, input_height: i32) -> i32 {
    (chat_list_rect(rect, input_height).height - 42).max(1)
}

/// Hit strip of the Chat scrollbar: the thumb is drawn just inside the panel's right edge and must be registered separately to be clickable.
pub fn chat_scrollbar_rect(rect: RectI, input_height: i32) -> RectI {
    let list = chat_list_rect(rect, input_height);
    RectI::new(rect.right() - 12, list.y, 12, list.height)
}

/// Lay out an assistant reply's Markdown as read-only content; when `draw=false`, only measure the height.
pub type ChatMarkdownRenderer<'a> = dyn FnMut(&mut Frame, RectI, &str, usize, bool) -> i32 + 'a;

/// Drawing entry point when no Markdown layout capability is available, used by tests.
pub fn draw_chat_panel(frame: &mut Frame, rect: RectI, state: &AppState, input_focused: bool) {
    let mut renderer = |_: &mut Frame, _: RectI, _: &str, _: usize, _: bool| 0;
    let mut content_height = 0;
    draw_chat_panel_with_markdown(
        frame,
        rect,
        state,
        input_focused,
        &mut renderer,
        &mut content_height,
    );
}

/// Draw the right panel: the top tabs are shared, and content is routed by the current page.
pub fn draw_chat_panel_with_markdown(
    frame: &mut Frame,
    rect: RectI,
    state: &AppState,
    input_focused: bool,
    markdown: &mut ChatMarkdownRenderer<'_>,
    content_height: &mut i32,
) {
    outlined_panel(
        frame,
        rect,
        pl_theme::RADIUS,
        pl_theme::PANEL,
        pl_theme::BORDER,
    );

    let label_baseline = tab_label_baseline(rect.y);
    let tab_height = pl_theme::TAB_PILL_HEIGHT;
    let tab_gap = 6;
    let tab_padding = 10;
    let chat_text_width = approx_text_width("Chat", pl_theme::FONT_TAB).ceil() as i32;
    let related_text_width = approx_text_width("Related", pl_theme::FONT_TAB).ceil() as i32;
    let chat_width = tab_padding * 2 + CHAT_TAB_ICON_SIZE + tab_gap + chat_text_width;
    let related_width = tab_padding * 2 + RELATED_TAB_ICON_SIZE + tab_gap + related_text_width;
    let tabs_rect = RectI::new(
        rect.x + 9,
        top_bar_y(rect.y, tab_height),
        chat_width + related_width,
        tab_height,
    );
    frame.round_rect(tabs_rect, pl_theme::TAB_RADIUS, pl_theme::INPUT);

    let chat_active = state.side_panel_page == SidePanelPage::Chat;
    let chat_rect = RectI::new(tabs_rect.x, tabs_rect.y, chat_width, tab_height);
    if chat_active {
        outlined_panel(
            frame,
            chat_rect,
            pl_theme::TAB_RADIUS,
            pl_theme::HOVER,
            pl_theme::BORDER,
        );
    }
    let chat_color = if chat_active {
        pl_theme::TEXT
    } else {
        pl_theme::TEXT_MUTED
    };
    let chat_content_x =
        chat_rect.x + (chat_width - CHAT_TAB_ICON_SIZE - tab_gap - chat_text_width) / 2;
    chat_icon(
        frame,
        chat_content_x,
        tab_icon_y(rect.y, CHAT_TAB_ICON_SIZE),
        chat_color,
    );
    text(
        frame,
        chat_content_x + CHAT_TAB_ICON_SIZE + tab_gap,
        label_baseline,
        "Chat",
        pl_theme::FONT_TAB,
        chat_color,
    );

    let related_active = state.side_panel_page == SidePanelPage::Related;
    let related_rect = RectI::new(chat_rect.right(), tabs_rect.y, related_width, tab_height);
    if related_active {
        outlined_panel(
            frame,
            related_rect,
            pl_theme::TAB_RADIUS,
            pl_theme::HOVER,
            pl_theme::BORDER,
        );
    }
    let related_color = if related_active {
        pl_theme::TEXT
    } else {
        pl_theme::TEXT_MUTED
    };
    let related_content_x =
        related_rect.x + (related_width - RELATED_TAB_ICON_SIZE - tab_gap - related_text_width) / 2;
    related_icon(
        frame,
        related_content_x,
        tab_icon_y(rect.y, RELATED_TAB_ICON_SIZE),
        related_color,
    );
    text(
        frame,
        related_content_x + RELATED_TAB_ICON_SIZE + tab_gap,
        label_baseline,
        "Related",
        pl_theme::FONT_TAB,
        related_color,
    );
    frame.hit_rect(ids::CHAT_TAB, chat_rect);
    frame.hit_rect(ids::RELATED_TAB, related_rect);
    draw_window_controls(frame, rect, state, state.window_maximized);

    match state.side_panel_page {
        SidePanelPage::Chat => {
            draw_chat_content(frame, rect, state, input_focused, markdown, content_height)
        }
        SidePanelPage::Related => draw_related_content(frame, rect, state),
    }
}

/// Draw selection highlighting for plain-text replies using byte ranges after wrapping.
fn draw_plain_message_selection(
    frame: &mut Frame,
    line_x: impl Fn(&str) -> i32,
    first_baseline: i32,
    lines: &[String],
    text: &str,
    selection: (usize, usize),
) {
    let (start, end) = selection;
    if start >= end {
        return;
    }
    let mut offset = 0usize;
    for (index, line) in lines.iter().enumerate() {
        let line_start = offset;
        let line_end = line_start + line.len();
        let from = start.max(line_start).min(line_end);
        let to = end.min(line_end).max(from);
        if to > from {
            let left = line_x(&text[line_start..line_end])
                + approx_text_width(&text[line_start..from], CHAT_TEXT_FONT_SIZE) as i32;
            let width = approx_text_width(&text[from..to], CHAT_TEXT_FONT_SIZE).max(1.0) as i32;
            frame.rect(
                RectI::new(
                    left,
                    first_baseline + index as i32 * CHAT_MESSAGE_LINE_HEIGHT - 13,
                    width,
                    CHAT_MESSAGE_LINE_HEIGHT - 2,
                ),
                pl_theme::SELECTION_DIM,
            );
        }
        offset = line_end + 1;
    }
}

/// Draw the message list and input area of the Chat page.
fn draw_chat_content(
    frame: &mut Frame,
    rect: RectI,
    state: &AppState,
    input_focused: bool,
    markdown: &mut ChatMarkdownRenderer<'_>,
    content_height: &mut i32,
) {
    let section_y = rect.y + pl_theme::TAB_BAR_HEIGHT;
    let heading = if state.chat_history.open {
        "Chat History"
    } else {
        "New Chat"
    };
    text(
        frame,
        rect.x + 12,
        section_y + 25,
        heading,
        pl_theme::FONT_META,
        pl_theme::TEXT_MUTED,
    );
    let new_chat = RectI::new(rect.right() - 60, section_y + 3, 22, 22);
    hover_background(frame, new_chat, state, ids::CHAT_NEW);
    icons::draw_centered(frame, Icon::NewChat, new_chat, 13, pl_theme::ICON);
    frame.hit_rect(ids::CHAT_NEW, new_chat);
    let chat_history = RectI::new(rect.right() - 32, section_y + 3, 22, 22);
    hover_background(frame, chat_history, state, ids::CHAT_HISTORY);
    icons::draw_centered(frame, Icon::History, chat_history, 13, pl_theme::ICON);
    frame.hit_rect(ids::CHAT_HISTORY, chat_history);

    if state.chat_history.open {
        crate::chat_history::draw(frame, state, rect);
        return;
    }

    let input_height = state.chat_input_height;
    let composer = chat_composer_rect(rect, input_height);
    let input_bottom = composer.bottom();
    let list_rect = chat_list_rect(rect, input_height);
    let list_top = list_rect.y;
    state.chat_message_bodies.borrow_mut().clear();
    if state.max_chat_scroll() > 0 {
        frame.hit_rect(ids::CHAT_SCROLL, list_rect);
        frame.hit_rect(ids::CHAT_SCROLL, chat_scrollbar_rect(rect, input_height));
    }

    if state.chat_messages.is_empty() {
        *content_height = 0;
        for (x, baseline_y, line) in centered_chat_hint(list_rect, state.chat_mode) {
            text(
                frame,
                x,
                baseline_y,
                line,
                pl_theme::FONT_HINT,
                pl_theme::TEXT_MUTED,
            );
        }
    } else {
        frame.push_clip(list_rect);
        let mut y = list_top + 8 - state.chat_scroll_y;
        for (index, message) in state.chat_messages.iter().enumerate() {
            let text_width = (rect.width - CHAT_TEXT_WIDTH_INSET).max(1) as f32;
            let use_markdown =
                message.role == ChatRole::Assistant && !message.text.trim().is_empty();
            let plain_lines: Vec<String> = if use_markdown {
                Vec::new()
            } else if message.text.trim().is_empty() {
                if message.state == ChatMessageState::Pending {
                    vec![pl_i18n::tr("Reading notes and running the task…")]
                } else {
                    Vec::new()
                }
            } else {
                wrap_text(&message.text, text_width, CHAT_TEXT_FONT_SIZE)
            };
            let tool_lines = chat_tool_lines(&message.tool_log, text_width);
            let tool_rows = if tool_lines.is_empty() {
                0
            } else if state.chat_tools_expanded {
                tool_lines.len() + 1
            } else {
                1
            };
            let tools_height = tool_rows as i32 * CHAT_TOOL_LINE_HEIGHT;
            let status_line = if message.state == ChatMessageState::Failed {
                Some(pl_i18n::tr(
                    "Request failed. Check the configuration or try again later",
                ))
            } else {
                None
            };
            // User bubbles size to the longest line after wrapping, align right, and center vertically.
            let max_bubble_width = rect.width - 48;
            let (bubble_width, bubble_x) = match message.role {
                ChatRole::User => {
                    let widest = plain_lines
                        .iter()
                        .map(|line| approx_text_width(line, CHAT_TEXT_FONT_SIZE).ceil() as i32)
                        .max()
                        .unwrap_or(0);
                    let width = (widest + 16).clamp(48, max_bubble_width);
                    (width, rect.right() - 20 - width)
                }
                ChatRole::Assistant => (max_bubble_width, rect.x + 18),
            };
            let content_top = y + 8 + tools_height;
            let text_rect = RectI::new(
                bubble_x + 8,
                content_top,
                (bubble_width - 16).max(1),
                1_000_000,
            );
            // WYSIWYG layout includes top padding; shift the chat body's layout rect up so the first line sits right under the tool collapse header.
            let layout_rect = if use_markdown {
                RectI::new(
                    text_rect.x,
                    text_rect.y - WYSIWYG_TOP_PADDING,
                    text_rect.width,
                    text_rect.height,
                )
            } else {
                text_rect
            };
            let body_height = if use_markdown {
                markdown(frame, layout_rect, &message.text, index, false)
            } else {
                plain_lines.len() as i32 * CHAT_MESSAGE_LINE_HEIGHT
            };
            let bubble_height = if message.role == ChatRole::User {
                // Question bubbles pad evenly above and below by line height, and with the first-line baseline offset the text is centered in the background.
                body_height + CHAT_USER_BUBBLE_PADDING * 2
            } else {
                tools_height
                    + body_height
                    + if status_line.is_some() {
                        CHAT_STATUS_LINE_HEIGHT
                    } else {
                        0
                    }
                    + CHAT_BUBBLE_PADDING
            };
            let mut content_top = content_top;
            let mut text_rect = text_rect;
            let mut layout_rect = layout_rect;
            if message.role == ChatRole::User {
                content_top = y + CHAT_USER_BUBBLE_PADDING;
                text_rect.y = content_top;
                layout_rect.y = content_top;
            }
            let body_rect = RectI::new(
                text_rect.x,
                text_rect.y,
                text_rect.width,
                body_height.max(1),
            )
            .intersection(list_rect);
            let registered = body_rect.map(|body_rect| {
                let display_text = if use_markdown {
                    message.text.clone()
                } else {
                    plain_lines.join("\n")
                };
                // The body hit region is registered after CHAT_SCROLL, so clicking text starts text selection rather than a scroll drag.
                frame.hit_rect(ids::chat_message(index), body_rect);
                ChatMessageBody {
                    rect: body_rect,
                    layout_rect,
                    markdown: use_markdown,
                    text: display_text,
                    lines: if use_markdown {
                        Vec::new()
                    } else {
                        plain_lines.clone()
                    },
                }
            });
            state.chat_message_bodies.borrow_mut().push(registered);
            let bubble = RectI::new(bubble_x, y, bubble_width, bubble_height);
            if message.role == ChatRole::User {
                panel(frame, bubble, pl_theme::MESSAGE_USER, pl_theme::RADIUS);
            }
            if !tool_lines.is_empty() {
                let header = RectI::new(
                    bubble.x + 8,
                    bubble.y + 8,
                    bubble_width - 16,
                    CHAT_TOOL_LINE_HEIGHT,
                );
                hover_background(frame, header, state, ids::CHAT_TOOLS_TOGGLE);
                icons::draw_centered(
                    frame,
                    if state.chat_tools_expanded {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    RectI::new(header.x + 2, header.y + 3, 10, 10),
                    8,
                    pl_theme::TEXT_MUTED,
                );
                text(
                    frame,
                    header.x + 18,
                    header.y + 12,
                    pl_i18n::tr1("{} tool actions", message.tool_log.len()),
                    CHAT_TOOL_FONT_SIZE,
                    pl_theme::TEXT_MUTED,
                );
                frame.hit_rect(ids::CHAT_TOOLS_TOGGLE, header);
                if state.chat_tools_expanded {
                    let mut tool_baseline = header.bottom() + 12;
                    for line in &tool_lines {
                        text(
                            frame,
                            bubble.x + 22,
                            tool_baseline,
                            line,
                            CHAT_TOOL_FONT_SIZE,
                            pl_theme::TEXT_MUTED,
                        );
                        tool_baseline += CHAT_TOOL_LINE_HEIGHT;
                    }
                }
            }
            let mut baseline;
            if use_markdown {
                frame.push_clip(bubble);
                markdown(frame, layout_rect, &message.text, index, true);
                frame.pop_clip();
                baseline = content_top + body_height + 6;
            } else {
                baseline = content_top
                    + if message.role == ChatRole::User {
                        CHAT_USER_BASELINE_OFFSET
                    } else {
                        11
                    };
                // Single-line questions are right-aligned; once wrapped into multiple lines, they use normal left alignment for reading.
                let right_align = message.role == ChatRole::User && plain_lines.len() == 1;
                let line_x = move |line: &str| {
                    if right_align {
                        bubble.right() - 8 - approx_text_width(line, CHAT_TEXT_FONT_SIZE) as i32
                    } else {
                        bubble.x + 8
                    }
                };
                if let Some(selection) = state
                    .chat_message_selection
                    .filter(|selection| selection.message == index)
                {
                    draw_plain_message_selection(
                        frame,
                        &line_x,
                        baseline,
                        &plain_lines,
                        &plain_lines.join("\n"),
                        selection.range(),
                    );
                }
                for line in &plain_lines {
                    text(
                        frame,
                        line_x(line),
                        baseline,
                        line,
                        CHAT_TEXT_FONT_SIZE,
                        pl_theme::TEXT_SECONDARY,
                    );
                    baseline += CHAT_MESSAGE_LINE_HEIGHT;
                }
            }
            if let Some(line) = status_line {
                text(
                    frame,
                    bubble.x + 8,
                    baseline,
                    line,
                    pl_theme::FONT_META,
                    pl_theme::TEXT_MUTED,
                );
            }
            y += bubble_height + CHAT_MESSAGE_GAP;
        }
        // y has already been reduced by chat_scroll_y; when writing back the content height this must be undone, otherwise the maximum scroll shrinks as scrolling progresses.
        *content_height = (y - list_top + 8 + state.chat_scroll_y).max(0);
        frame.pop_clip();

        let max_scroll = state.max_chat_scroll();
        if max_scroll > 0 {
            let ratio = (state.chat_scroll_y as f32 / max_scroll as f32).clamp(0.0, 1.0);
            let thumb_height = 42;
            let thumb_y =
                list_top + ((list_rect.height - thumb_height) as f32 * ratio).max(0.0) as i32;
            scrollbar(
                frame,
                chat_scrollbar_rect(rect, input_height).right() - 8,
                list_top,
                list_rect.height,
                thumb_y,
                thumb_height,
                pl_theme::SCROLL_TRACK,
                pl_theme::SCROLL_THUMB,
            );
        }
    }

    // Rounded input panel: leave space at the bottom, and keep the stroke consistent with the overall right-panel style.
    outlined_panel(
        frame,
        composer,
        18,
        pl_theme::CHAT_COMPOSER_BG,
        pl_theme::BORDER,
    );
    let text_rect = chat_input_text_rect(rect, input_height);
    frame.hit_rect(ids::CHAT_INPUT, text_rect);
    state.chat_input_wrap_width.set(text_rect.width as f32);

    let display = state.chat_display_text();
    let lines = state.chat_input_line_ranges();
    let content_height = lines.len() as i32 * CHAT_INPUT_LINE_HEIGHT;
    let max_scroll = (content_height - text_rect.height).max(0);
    let display_cursor = state.chat_input_to_display_offset(state.chat_cursor);
    let caret_line = lines
        .iter()
        .position(|&(start, end)| display_cursor >= start && display_cursor <= end)
        .unwrap_or(0);
    let mut scroll = state.chat_input_scroll_y.get().clamp(0, max_scroll);
    let caret_top = caret_line as i32 * CHAT_INPUT_LINE_HEIGHT;
    if caret_top < scroll {
        scroll = caret_top;
    } else if caret_top + CHAT_INPUT_LINE_HEIGHT > scroll + text_rect.height {
        scroll = caret_top + CHAT_INPUT_LINE_HEIGHT - text_rect.height;
    }
    scroll = scroll.clamp(0, max_scroll);
    state.chat_input_scroll_y.set(scroll);

    let selection = state.chat_selection_range().map(|(start, end)| {
        (
            state.chat_input_to_display_offset(start),
            state.chat_input_to_display_offset(end),
        )
    });

    frame.push_clip(text_rect);
    if display.is_empty() {
        let placeholder = match state.chat_mode {
            ChatMode::Qa => pl_i18n::tr("Q&A mode: questions only read notes"),
            ChatMode::Agent => pl_i18n::tr("Agent mode: questions may modify notes"),
        };
        text(
            frame,
            text_rect.x,
            text_rect.y + 17,
            placeholder,
            pl_theme::FONT_HINT,
            pl_theme::TEXT_MUTED,
        );
    } else {
        for (index, &(start, end)) in lines.iter().enumerate() {
            let line_top = text_rect.y + index as i32 * CHAT_INPUT_LINE_HEIGHT - scroll;
            if line_top + CHAT_INPUT_LINE_HEIGHT < text_rect.y || line_top > text_rect.bottom() {
                continue;
            }
            let line_base = state.chat_input_prefix_width(start);
            if let Some((sel_start, sel_end)) = selection {
                let from = start.max(sel_start).min(end);
                let to = sel_end.min(end).max(from);
                if to > from {
                    let left =
                        text_rect.x + (state.chat_input_prefix_width(from) - line_base) as i32;
                    let width = (state.chat_input_prefix_width(to)
                        - state.chat_input_prefix_width(from))
                    .max(1.0) as i32;
                    frame.rect(
                        RectI::new(left, line_top, width, CHAT_INPUT_LINE_HEIGHT - 2),
                        pl_theme::SELECTION_DIM,
                    );
                }
            }
            text(
                frame,
                text_rect.x,
                line_top + 17,
                &display[start..end],
                pl_theme::FONT_HINT,
                pl_theme::TEXT,
            );
            if let Some((sel_start, sel_end)) = selection {
                let from = start.max(sel_start).min(end);
                let to = sel_end.min(end).max(from);
                if to > from {
                    let left =
                        text_rect.x + (state.chat_input_prefix_width(from) - line_base) as i32;
                    text(
                        frame,
                        left,
                        line_top + 17,
                        &display[from..to],
                        pl_theme::FONT_HINT,
                        pl_theme::SELECTION_TEXT,
                    );
                }
            }
        }
    }
    if input_focused {
        let caret_line_start = lines
            .get(caret_line.min(lines.len().saturating_sub(1)))
            .map(|&(start, _)| start)
            .unwrap_or(0);
        let caret_x = text_rect.x
            + (state.chat_input_prefix_width(display_cursor.min(display.len()))
                - state.chat_input_prefix_width(caret_line_start)) as i32;
        let caret_top = text_rect.y + caret_line as i32 * CHAT_INPUT_LINE_HEIGHT - scroll;
        caret(
            frame,
            caret_x,
            caret_top,
            caret_top + CHAT_INPUT_LINE_HEIGHT,
            pl_theme::CURSOR,
        );
        frame.set_ime_cursor(RectI::new(caret_x, caret_top, 1, CHAT_INPUT_LINE_HEIGHT));
    }
    frame.pop_clip();

    // Bottom action row: the mode toggle is to the right of "+", and the send button is at the far right.
    let action_y = input_bottom - 34;
    let plus_rect = RectI::new(composer.x + 7, action_y, 22, 22);
    icons::draw_centered(frame, Icon::Plus, plus_rect, 16, pl_theme::TEXT_MUTED);

    let mode_id = ids::CHAT_MODE_TOGGLE;
    let is_agent = state.chat_mode == ChatMode::Agent;
    let menu_open = state.chat_mode_menu().is_some();
    let mode_rect = RectI::new(plus_rect.right() + 4, action_y, 22, 22);
    frame.round_rect(
        mode_rect,
        6,
        if menu_open {
            pl_theme::ACTIVE
        } else if is_agent {
            pl_theme::ACCENT
        } else if state.is_hovered(mode_id) {
            pl_theme::HOVER
        } else {
            pl_theme::INPUT
        },
    );
    let mode_icon = if is_agent { Icon::Agent } else { Icon::Spark };
    icons::draw_centered(
        frame,
        mode_icon,
        mode_rect,
        14,
        if is_agent || menu_open {
            pl_theme::TEXT
        } else {
            pl_theme::TEXT_MUTED
        },
    );
    frame.hit_rect(mode_id, mode_rect);

    let send_diameter = 26;
    let send_rect = RectI::new(
        composer.right() - 14 - send_diameter,
        input_bottom - 11 - send_diameter,
        send_diameter,
        send_diameter,
    );
    panel(frame, send_rect, pl_theme::HOVER, send_diameter / 2);
    frame.hit_rect(ids::CHAT_SEND, send_rect);
    send_icon(frame, send_rect.x + 5, send_rect.y + 5, pl_theme::ICON);

    // The hidden drag region sits flush against the top of the input box, does not overlap the bottom action row, and has higher hit priority than normal controls.
    frame.hit_rect_at(
        ids::CHAT_INPUT_RESIZER,
        chat_input_resize_rect(rect, input_height),
        CHAT_INPUT_RESIZE_LAYER,
    );
}

/// Draw the Related page: show backlinks, outlinks, outline, and tasks for the current document.
fn draw_related_content(frame: &mut Frame, rect: RectI, state: &AppState) {
    let section_y = rect.y + pl_theme::TAB_BAR_HEIGHT;
    text(
        frame,
        rect.x + 12,
        section_y + 25,
        format!("Related to {}", state.active_title()),
        pl_theme::FONT_META,
        pl_theme::TEXT_MUTED,
    );

    let info = state.current_doc_info();
    let list_rect = chat_list_rect(rect, state.chat_input_height);
    frame.push_clip(list_rect);
    let mut y = list_rect.y + 8 - state.related_scroll_y;
    y = draw_related_group(
        frame,
        list_rect,
        y,
        "BACKLINKS",
        info.backlinks.len(),
        state.related_backlinks_expanded,
        ids::RELATED_BACKLINKS_TOGGLE,
        pl_core::RELATED_DETAIL_ROW_HEIGHT,
        state,
        |frame, card, row_y, index| {
            related_link_row(frame, card, row_y, &info.backlinks[index], Icon::File);
        },
    );
    y = draw_related_group(
        frame,
        list_rect,
        y,
        "OUTLINKS",
        info.outlinks.len(),
        state.related_outlinks_expanded,
        ids::RELATED_OUTLINKS_TOGGLE,
        pl_core::RELATED_DETAIL_ROW_HEIGHT,
        state,
        |frame, card, row_y, index| {
            related_link_row(frame, card, row_y, &info.outlinks[index], Icon::Related);
        },
    );
    y = draw_related_group(
        frame,
        list_rect,
        y,
        "OUTLINE",
        info.outline.len(),
        state.related_outline_expanded,
        ids::RELATED_OUTLINE_TOGGLE,
        pl_core::RELATED_OUTLINE_ROW_HEIGHT,
        state,
        |frame, card, row_y, index| {
            let hit = RectI::new(
                card.x + 8,
                row_y,
                card.width - 16,
                pl_core::RELATED_OUTLINE_ROW_HEIGHT,
            );
            let id = ids::related_detail_row(index);
            hover_background(frame, hit, state, id);
            related_outline_row(frame, card, row_y, &info.outline[index], index == 0);
            frame.hit_rect(id, hit);
        },
    );
    draw_related_group(
        frame,
        list_rect,
        y,
        "TASKS",
        info.tasks.len(),
        state.related_tasks_expanded,
        ids::RELATED_TASKS_TOGGLE,
        pl_core::RELATED_OUTLINE_ROW_HEIGHT,
        state,
        |frame, card, row_y, index| {
            let hit = RectI::new(
                card.x + 8,
                row_y,
                card.width - 16,
                pl_core::RELATED_OUTLINE_ROW_HEIGHT,
            );
            let id = ids::related_detail_row(info.outline.len() + index);
            hover_background(frame, hit, state, id);
            related_task_row(frame, card, row_y, &info.tasks[index]);
            frame.hit_rect(id, hit);
        },
    );
    frame.pop_clip();
}

/// Draw one grouped card of information about the current document and return the y for the next card.
fn draw_related_group(
    frame: &mut Frame,
    list_rect: RectI,
    y: i32,
    label: &str,
    count: usize,
    expanded: bool,
    toggle: WidgetId,
    row_height: i32,
    state: &AppState,
    draw_row: impl Fn(&mut Frame, RectI, i32, usize),
) -> i32 {
    let card = RectI::new(
        list_rect.x,
        y,
        list_rect.width,
        pl_core::related_group_card_height_with_row(count, expanded, row_height),
    );
    if card.bottom() < list_rect.y || card.y > list_rect.bottom() {
        return y + card.height + 8;
    }
    outlined_panel(
        frame,
        card,
        pl_theme::RADIUS,
        pl_theme::ELEVATED,
        pl_theme::BORDER,
    );
    let rows_y = related_section_header(
        frame,
        card,
        card.y + 4,
        label,
        count,
        expanded,
        toggle,
        state,
    );
    if expanded {
        let mut row_y = rows_y;
        for index in 0..count {
            draw_row(frame, card, row_y, index);
            row_y += row_height;
        }
    }
    y + card.height + 8
}

/// Draw a single link entry.
fn related_link_row(frame: &mut Frame, card: RectI, y: i32, label: &str, icon: Icon) {
    let x = card.x + 24;
    icons::draw(frame, icon, x, y + 4, 13, pl_theme::TEXT_MUTED);
    let text_x = x + 22;
    text(
        frame,
        text_x,
        y + 15,
        fit_single_line(label, (card.right() - text_x - 14) as f32),
        pl_theme::FONT_HINT,
        pl_theme::TEXT_SECONDARY,
    );
}

/// Draw a group header in a card: collapse chevron, uppercase label, and count badge; return the lower edge of the header.
fn related_section_header(
    frame: &mut Frame,
    card: RectI,
    y: i32,
    label: &str,
    count: usize,
    expanded: bool,
    toggle: WidgetId,
    state: &AppState,
) -> i32 {
    let header = RectI::new(
        card.x + 10,
        y,
        card.width - 20,
        pl_core::RELATED_SECTION_HEADER_HEIGHT,
    );
    hover_background(frame, header, state, toggle);
    icons::draw_centered(
        frame,
        if expanded {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        RectI::new(header.x + 3, header.y + 7, 12, 12),
        10,
        pl_theme::TEXT_MUTED,
    );
    let label_x = header.x + 22;
    text(
        frame,
        label_x,
        header.y + 17,
        label,
        pl_theme::FONT_META,
        pl_theme::TEXT_SECONDARY,
    );
    let badge_x = label_x + approx_text_width(label, pl_theme::FONT_META).ceil() as i32 + 8;
    panel(
        frame,
        RectI::new(badge_x, header.y + 4, 20, 16),
        pl_theme::INPUT,
        8,
    );
    text(
        frame,
        badge_x + 6,
        header.y + 17,
        count.to_string(),
        pl_theme::FONT_META,
        pl_theme::TEXT_MUTED,
    );
    frame.hit_rect(toggle, header);
    header.bottom()
}

/// Draw an outline entry: indent by level, add an accent-colored vertical bar on the first line, and label the H level on the right.
/// In the date outline of the Journals page, today's entry gets a Today badge at the end of the line.
fn related_outline_row(
    frame: &mut Frame,
    card: RectI,
    y: i32,
    entry: &pl_core::RelatedOutlineItem,
    first: bool,
) {
    let indent = entry.level.saturating_sub(1).min(3) as i32 * 9;
    let x = card.x + 24 + indent;
    if first {
        frame.round_rect(RectI::new(x, y + 3, 3, 14), 1, pl_theme::ACCENT);
    }
    let text_x = x + 11;
    let show_level = entry.level > 1;
    let level_label = format!("H{}", entry.level);
    let level_width = if show_level {
        approx_text_width(&level_label, pl_theme::FONT_META).ceil() as i32
    } else {
        0
    };
    let show_today = entry.date.is_some_and(|date| date.is_today());
    let badge_width = if show_today { today_badge_width() } else { 0 };
    let suffix_gap = if show_level && show_today { 6 } else { 0 };
    let suffix_width = level_width + badge_width + suffix_gap;
    // Truncate the title to the width left of the trailing markers, with a 10px gap to avoid overlapping the H level / Today badge.
    let suffix_x = card.right() - 12 - suffix_width;
    let available = (suffix_x - 10 - text_x).max(0) as f32;
    text(
        frame,
        text_x,
        y + 15,
        fit_single_line(&entry.title, available),
        pl_theme::FONT_HINT,
        pl_theme::TEXT_SECONDARY,
    );
    if show_level {
        text(
            frame,
            card.right() - 12 - level_width,
            y + 15,
            level_label,
            pl_theme::FONT_META,
            pl_theme::TEXT_MUTED,
        );
    }
    if show_today {
        let badge_x = suffix_x + level_width + suffix_gap;
        panel(
            frame,
            RectI::new(badge_x, y + 2, badge_width, 16),
            pl_theme::SELECTION,
            8,
        );
        text(
            frame,
            badge_x + 8,
            y + 15,
            "Today",
            pl_theme::FONT_META,
            pl_theme::SELECTION_TEXT,
        );
    }
}

/// Width of the Today badge in Related OUTLINE, including rounded-corner padding.
fn today_badge_width() -> i32 {
    (approx_text_width("Today", pl_theme::FONT_META) + 16.0).ceil() as i32
}

/// Draw a task entry: reuse the task icon colored according to the checked state in the source document.
fn related_task_row(frame: &mut Frame, card: RectI, y: i32, task: &pl_core::RelatedTaskItem) {
    let x = card.x + 24;
    icons::draw(
        frame,
        if task.checked {
            Icon::TaskChecked
        } else {
            Icon::TaskUnchecked
        },
        x,
        y + 3,
        14,
        if task.checked {
            pl_theme::TASK_CHECKED
        } else {
            pl_theme::TASK_BORDER
        },
    );
    let text_x = x + 22;
    let date_label = task.date.map(|date| date.short_label());
    let date_width = date_label
        .as_deref()
        .map(|label| approx_text_width(label, pl_theme::FONT_META).ceil() as i32)
        .unwrap_or(0);
    let right_gap = if date_label.is_some() {
        date_width + 10
    } else {
        14
    };
    let available = (card.right() - text_x - right_gap).max(0) as f32;
    text(
        frame,
        text_x,
        y + 15,
        fit_single_line(&task.text, available),
        pl_theme::FONT_HINT,
        if task.checked {
            pl_theme::TEXT_MUTED
        } else {
            pl_theme::TEXT_SECONDARY
        },
    );
    if let Some(label) = date_label.as_deref() {
        text(
            frame,
            card.right() - 12 - date_width,
            y + 15,
            label,
            pl_theme::FONT_META,
            pl_theme::TEXT_MUTED,
        );
    }
}

/// Truncate a single line of text by estimated width to avoid overflowing the right panel.
fn fit_single_line(value: &str, max_width: f32) -> String {
    if approx_text_width(value, pl_theme::FONT_META) <= max_width {
        return value.to_owned();
    }
    let mut result = String::new();
    for character in value.chars() {
        result.push(character);
        if approx_text_width(&result, pl_theme::FONT_META) > max_width - 10.0 {
            result.pop();
            break;
        }
    }
    result.push('…');
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use pl_core::DEFAULT_CHAT_INPUT_HEIGHT;
    use rr_frame::DrawCommand;

    #[test]
    fn chat_mode_button_uses_icon_and_menu_registers_choices() {
        let state = AppState::default();
        let rect = RectI::new(0, 0, 420, 600);
        let mut frame = Frame::new();
        draw_chat_panel(&mut frame, rect, &state, false);

        let mode_hit = frame
            .hits
            .regions()
            .iter()
            .find(|region| region.id == ids::CHAT_MODE_TOGGLE)
            .expect("mode button should register a hit region");
        assert_eq!(mode_hit.rect.width, 22);
        assert_eq!(mode_hit.rect.height, 22);
        let has_mode_icon = frame.commands.iter().any(|command| match command {
            DrawCommand::Image {
                x,
                y,
                width,
                height,
                ..
            } => {
                *x >= mode_hit.rect.x
                    && *y >= mode_hit.rect.y
                    && *x + *width <= mode_hit.rect.right()
                    && *y + *height <= mode_hit.rect.bottom()
            }
            _ => false,
        });
        assert!(
            has_mode_icon,
            "mode button should draw an icon rather than a text label"
        );
        assert!(
            !frame.commands.iter().any(|command| matches!(
                command,
                DrawCommand::Text { text, .. } if text == "Q&A" || text == "Agent"
            )),
            "mode button should no longer draw a text label"
        );

        let menu_rect = chat_mode_menu_rect(&state, (400, 590));
        assert!(menu_rect.right() <= state.canvas_width());
        assert!(menu_rect.bottom() <= state.canvas_height());
        let mut menu_frame = Frame::new();
        draw_chat_mode_menu(&mut menu_frame, &state, menu_rect);
        let menu_ids: Vec<_> = menu_frame
            .hits
            .regions()
            .iter()
            .map(|region| region.id)
            .collect();
        assert!(menu_ids.contains(&ids::chat_mode_menu(0)));
        assert!(menu_ids.contains(&ids::chat_mode_menu(1)));
    }

    #[test]
    fn long_chat_input_draws_wrapped_lines_within_composer() {
        let mut state = AppState::default();
        state.chat_input =
            "Based on the vault contents I listed, the top-level folders include Journals, MEMORY, and Projects; the detailed list is below"
                .to_owned();
        state.chat_cursor = state.chat_input.len();
        let rect = RectI::new(0, 0, 270, 600);
        let mut frame = Frame::new();
        draw_chat_panel(&mut frame, rect, &state, false);

        let input = chat_input_text_rect(rect, state.chat_input_height);
        let lines = state.chat_input_line_ranges();
        assert!(
            lines.len() > 1,
            "long input should wrap into multiple lines"
        );
        let drawn: Vec<String> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Text {
                    x,
                    baseline_y,
                    text,
                    font_size,
                    color,
                    ..
                } if *x == input.x
                    && *color == pl_theme::TEXT
                    && *font_size == pl_theme::FONT_HINT
                    && *baseline_y >= input.y
                    && *baseline_y <= input.bottom() =>
                {
                    Some(text.clone())
                }
                _ => None,
            })
            .collect();
        assert!(
            drawn.len() >= 2,
            "with the caret at the end, at least the last two lines should be drawn, got {} lines",
            drawn.len()
        );
        let visible = &lines[lines.len() - drawn.len()..];
        assert_eq!(
            drawn,
            visible
                .iter()
                .map(|&(start, end)| state.chat_input[start..end].to_owned())
                .collect::<Vec<_>>()
        );
        for (line, command) in visible.iter().zip(drawn.iter()) {
            assert!(
                approx_text_width(command, pl_theme::FONT_HINT) <= input.width as f32 + 1.0,
                "wrapped line exceeds input width: {command}, range {line:?}"
            );
        }
    }

    #[test]
    fn chat_input_text_rect_uses_composer_width() {
        let rect = RectI::new(0, 0, 270, 600);
        let composer = chat_composer_rect(rect, DEFAULT_CHAT_INPUT_HEIGHT);
        let input = chat_input_text_rect(rect, DEFAULT_CHAT_INPUT_HEIGHT);
        assert_eq!(input.x, composer.x + 10);
        assert_eq!(input.right(), composer.right() - 10);
        let send = RectI::new(composer.right() - 40, composer.bottom() - 37, 26, 26);
        assert!(
            input.bottom() <= send.y,
            "text area should not overlap the send button"
        );
    }

    #[test]
    fn chat_and_related_icons_align_with_tab_labels() {
        for icon_size in [CHAT_TAB_ICON_SIZE, RELATED_TAB_ICON_SIZE] {
            assert_eq!(
                tab_icon_y(0, icon_size) + icon_size / 2,
                tab_label_baseline(0) - TAB_LABEL_CENTER_OFFSET
            );
        }
    }

    #[test]
    fn empty_chat_hint_centers_and_wraps_with_panel_width() {
        let state = AppState::default();
        let layout_for = |width| {
            let rect = RectI::new(0, 0, width, 600);
            let list = chat_list_rect(rect, state.chat_input_height);
            (list, centered_chat_hint(list, state.chat_mode))
        };
        let (wide_list, wide) = layout_for(420);
        let (narrow_list, narrow) = layout_for(220);
        assert!(
            narrow.len() > wide.len(),
            "a narrower right panel should wrap into more lines: wide {} lines, narrow {} lines",
            wide.len(),
            narrow.len()
        );

        for (list, lines) in [(wide_list, &wide), (narrow_list, &narrow)] {
            let center_x = list.x + list.width / 2;
            let center_y = list.y + list.height / 2;
            for (x, _baseline_y, line) in lines {
                let line_width = approx_text_width(line, pl_theme::FONT_HINT).ceil() as i32;
                assert!(
                    ((x + line_width / 2) - center_x).abs() <= 1,
                    "hint line is not horizontally centered: {line}"
                );
                assert!(
                    *x >= list.x && *x + line_width <= list.right(),
                    "hint line extends beyond the message area: {line}"
                );
            }
            let first_center = lines[0].1 - CHAT_EMPTY_HINT_BASELINE_OFFSET;
            let last_center = lines.last().unwrap().1 - CHAT_EMPTY_HINT_BASELINE_OFFSET;
            assert_eq!((first_center + last_center) / 2, center_y);
        }
    }

    #[test]
    fn side_panel_tabs_register_hits() {
        let rect = RectI::new(0, 0, 270, 600);
        let state = AppState::default();
        let mut frame = Frame::new();
        draw_chat_panel(&mut frame, rect, &state, false);
        for id in [ids::CHAT_TAB, ids::RELATED_TAB] {
            let region = frame
                .hits
                .regions()
                .iter()
                .find(|region| region.id == id)
                .unwrap_or_else(|| panic!("missing tab hit region {id:?}"));
            assert_eq!(
                frame.hits.hit_test(region.rect.x + 2, region.rect.y + 2),
                Some(id)
            );
        }
    }

    #[test]
    fn chat_input_resizer_overrides_input_hit_at_top_edge() {
        let rect = RectI::new(0, 0, 270, 600);
        let state = AppState::default();
        let mut frame = Frame::new();
        draw_chat_panel(&mut frame, rect, &state, false);
        let handle = chat_input_resize_rect(rect, state.chat_input_height);
        assert_eq!(
            handle.bottom(),
            chat_composer_rect(rect, state.chat_input_height).y
        );
        assert_eq!(
            frame
                .hits
                .hit_test(handle.x + 20, handle.y + handle.height / 2),
            Some(ids::CHAT_INPUT_RESIZER)
        );
        let input = chat_input_rect(rect, state.chat_input_height);
        assert_eq!(
            frame.hits.hit_test(input.x + 20, input.bottom() - 4),
            Some(ids::CHAT_INPUT)
        );
    }

    #[test]
    fn chat_scroll_thumb_has_its_own_hit_strip() {
        let rect = RectI::new(0, 0, 600, 600);
        let mut state = AppState::default();
        for _ in 0..20 {
            state.chat_messages.push(pl_core::mock::ChatMessage {
                role: ChatRole::Assistant,
                text: "a fairly long reply message".to_owned(),
                state: ChatMessageState::Done,
                tool_log: Vec::new(),
            });
        }
        let mut renderer = |_: &mut Frame, _: RectI, _: &str, _: usize, _: bool| 0;
        let mut frame = Frame::new();
        let mut content_height = 0;
        draw_chat_panel_with_markdown(
            &mut frame,
            rect,
            &state,
            false,
            &mut renderer,
            &mut content_height,
        );
        assert!(state.max_chat_scroll() > 0);
        let bar = chat_scrollbar_rect(rect, state.chat_input_height);
        assert_eq!(
            frame.hits.hit_test(bar.right() - 6, bar.y + 20),
            Some(ids::CHAT_SCROLL)
        );

        // Content height should not change with scroll position, otherwise the maximum scroll keeps shrinking while dragging.
        state.chat_scroll_y = 100;
        let mut frame = Frame::new();
        let mut scrolled_height = 0;
        draw_chat_panel_with_markdown(
            &mut frame,
            rect,
            &state,
            false,
            &mut renderer,
            &mut scrolled_height,
        );
        assert_eq!(scrolled_height, content_height);
    }

    #[test]
    fn chat_composer_uses_theme_input_fill() {
        let rect = RectI::new(0, 0, 270, 600);
        let mut state = AppState::default();
        state.chat_messages.push(pl_core::mock::ChatMessage {
            role: ChatRole::User,
            text: "how many files".to_owned(),
            state: ChatMessageState::Done,
            tool_log: Vec::new(),
        });
        state.chat_messages.push(pl_core::mock::ChatMessage {
            role: ChatRole::Assistant,
            text: "27 files in total".to_owned(),
            state: ChatMessageState::Done,
            tool_log: Vec::new(),
        });
        let mut frame = Frame::new();
        let mut renderer = |_: &mut Frame, _: RectI, _: &str, _: usize, _: bool| 40;
        let mut content_height = 0;
        draw_chat_panel_with_markdown(
            &mut frame,
            rect,
            &state,
            false,
            &mut renderer,
            &mut content_height,
        );
        assert!(
            frame.commands.iter().any(|command| matches!(
                command,
                DrawCommand::RoundRect { color, .. }
                    if *color == pl_theme::CHAT_COMPOSER_BG
            )),
            "input box should use the theme-dependent input panel fill"
        );
    }

    #[test]
    fn user_bubble_fits_text_and_aligns_right() {
        let rect = RectI::new(0, 0, 270, 600);
        let mut state = AppState::default();
        state.chat_messages.push(pl_core::mock::ChatMessage {
            role: ChatRole::User,
            text: "how many files".to_owned(),
            state: ChatMessageState::Done,
            tool_log: Vec::new(),
        });
        let mut frame = Frame::new();
        draw_chat_panel(&mut frame, rect, &state, false);

        let bodies = state.chat_message_bodies.borrow();
        let body = bodies[0].as_ref().unwrap();
        assert!(
            body.rect.width < rect.width - 48 - 16,
            "user bubble should fit the text width"
        );
        let line_width = approx_text_width("how many files", CHAT_TEXT_FONT_SIZE) as i32;
        let drawn: Vec<(i32, i32)> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Text {
                    x,
                    baseline_y,
                    text,
                    color,
                    ..
                } if text == "how many files" && *color == pl_theme::TEXT_SECONDARY => {
                    Some((*x, *baseline_y))
                }
                _ => None,
            })
            .collect();
        assert_eq!(drawn.len(), 1);
        assert_eq!(
            drawn[0].0 + line_width,
            body.rect.right(),
            "user text should be right-aligned to the inner edge of the bubble"
        );
        assert_eq!(
            drawn[0].1,
            body.rect.y + CHAT_USER_BASELINE_OFFSET,
            "user text should be vertically centered in the bubble"
        );
        let expected_bubble = RectI::new(
            body.rect.x - 8,
            body.rect.y - CHAT_USER_BUBBLE_PADDING,
            body.rect.width + 16,
            body.rect.height + CHAT_USER_BUBBLE_PADDING * 2,
        );
        assert!(
            frame.commands.iter().any(|command| matches!(
                command,
                DrawCommand::RoundRect { rect, .. } if *rect == expected_bubble
            )),
            "user question should draw a background box"
        );
    }

    #[test]
    fn multiline_user_question_aligns_left() {
        let rect = RectI::new(0, 0, 270, 600);
        let mut state = AppState::default();
        state.chat_messages.push(pl_core::mock::ChatMessage {
            role: ChatRole::User,
            text: "Please summarize which files are in the current vault and whether there are any technical files".to_owned(),
            state: ChatMessageState::Done,
            tool_log: Vec::new(),
        });
        let mut frame = Frame::new();
        draw_chat_panel(&mut frame, rect, &state, false);
        let bodies = state.chat_message_bodies.borrow();
        let body = bodies[0].as_ref().unwrap();
        let xs: Vec<(i32, String)> = frame
            .commands
            .iter()
            .filter_map(|command| match command {
                DrawCommand::Text {
                    x,
                    baseline_y,
                    color,
                    text,
                    ..
                } if *color == pl_theme::TEXT_SECONDARY
                    && *baseline_y >= body.rect.y
                    && *baseline_y <= body.rect.bottom() + 20 =>
                {
                    Some((*x, text.clone()))
                }
                _ => None,
            })
            .collect();
        assert!(
            xs.len() > 1,
            "long question should wrap into multiple lines"
        );
        assert!(
            xs.iter().all(|(x, _)| *x == body.rect.x),
            "multi-line question should be left-aligned: {xs:?}"
        );
    }

    #[test]
    fn assistant_markdown_layout_offsets_editor_top_padding() {
        let rect = RectI::new(0, 0, 270, 600);
        let mut state = AppState::default();
        state.chat_messages.push(pl_core::mock::ChatMessage {
            role: ChatRole::Assistant,
            text: "**Results**".to_owned(),
            state: ChatMessageState::Done,
            tool_log: vec!["Read file".to_owned()],
        });
        let mut drawn_rects = Vec::new();
        let mut renderer = |_: &mut Frame, layout: RectI, _: &str, _: usize, draw: bool| -> i32 {
            if draw {
                drawn_rects.push(layout);
            }
            60
        };
        let mut frame = Frame::new();
        let mut height = 0;
        draw_chat_panel_with_markdown(&mut frame, rect, &state, false, &mut renderer, &mut height);

        let bodies = state.chat_message_bodies.borrow();
        let body = bodies[0].as_ref().unwrap();
        assert_eq!(
            body.layout_rect.y,
            body.rect.y - WYSIWYG_TOP_PADDING,
            "Markdown layout should move up to offset the editor's top padding"
        );
        assert_eq!(drawn_rects, vec![body.layout_rect]);
    }

    #[test]
    fn related_cards_register_section_toggle_hits() {
        let rect = RectI::new(0, 0, 270, 600);
        let mut state = AppState::default();
        state.lines = vec![
            "# Recent".to_owned(),
            "## headline2".to_owned(),
            "- [x] done".to_owned(),
            "- [ ] todo".to_owned(),
            "See [[Calendar]].".to_owned(),
        ];
        state.side_panel_page = SidePanelPage::Related;
        let mut frame = Frame::new();
        draw_chat_panel(&mut frame, rect, &state, false);
        for id in [
            ids::RELATED_BACKLINKS_TOGGLE,
            ids::RELATED_OUTLINKS_TOGGLE,
            ids::RELATED_OUTLINE_TOGGLE,
            ids::RELATED_TASKS_TOGGLE,
            ids::related_detail_row(0),
            ids::related_detail_row(2),
        ] {
            let region = frame
                .hits
                .regions()
                .iter()
                .find(|region| region.id == id)
                .unwrap_or_else(|| panic!("missing group collapse hit region {id:?}"));
            assert_eq!(
                frame.hits.hit_test(region.rect.x + 4, region.rect.y + 4),
                Some(id)
            );
        }
    }

    #[test]
    fn related_outline_row_marks_today_with_a_badge_on_the_right() {
        let card = RectI::new(0, 0, 250, 20);
        let today = pl_core::journals::today();
        let mut frame = Frame::new();
        related_outline_row(
            &mut frame,
            card,
            0,
            &pl_core::RelatedOutlineItem {
                title: format!("{} {}", today.label(), today.weekday()),
                level: 1,
                source: 0,
                date: Some(today),
            },
            false,
        );
        let badge_x = card.right() - 12 - today_badge_width();
        assert!(frame.commands.iter().any(|command| matches!(
            command,
            rr_frame::DrawCommand::RoundRect { rect, color, .. }
                if rect.x == badge_x
                    && rect.width == today_badge_width()
                    && *color == pl_theme::SELECTION
        )));
        assert!(frame.commands.iter().any(|command| matches!(
            command,
            rr_frame::DrawCommand::Text { text, x, .. }
                if text.as_str() == "Today" && *x == badge_x + 8
        )));

        let mut plain = Frame::new();
        related_outline_row(
            &mut plain,
            card,
            0,
            &pl_core::RelatedOutlineItem {
                title: format!(
                    "{} {}",
                    today.add_days(-1).label(),
                    today.add_days(-1).weekday()
                ),
                level: 1,
                source: 0,
                date: Some(today.add_days(-1)),
            },
            false,
        );
        assert!(!plain.commands.iter().any(|command| matches!(
            command,
            rr_frame::DrawCommand::Text { text, .. } if text.as_str() == "Today"
        )));
    }

    #[test]
    fn related_task_row_shows_journal_date_on_the_right() {
        let card = RectI::new(0, 0, 260, 20);
        let mut frame = Frame::new();
        related_task_row(
            &mut frame,
            card,
            0,
            &pl_core::RelatedTaskItem {
                text: "review notes".to_owned(),
                checked: false,
                source: 0,
                date: Some(pl_core::journals::JournalDate {
                    year: 2026,
                    month: 12,
                    day: 6,
                }),
            },
        );
        let date_width = approx_text_width("2026-12-06", pl_theme::FONT_META).ceil() as i32;
        let expected_x = card.right() - 12 - date_width;
        assert!(frame.commands.iter().any(|command| matches!(
            command,
            rr_frame::DrawCommand::Text {
                text,
                x,
                font_size,
                ..
            } if text.as_str() == "2026-12-06"
                && *x == expected_x
                && *font_size == pl_theme::FONT_META
        )));

        let mut plain = Frame::new();
        related_task_row(
            &mut plain,
            card,
            0,
            &pl_core::RelatedTaskItem {
                text: "review notes".to_owned(),
                checked: false,
                source: 0,
                date: None,
            },
        );
        assert!(!plain.commands.iter().any(|command| matches!(
            command,
            rr_frame::DrawCommand::Text { text, .. } if text.as_str() == "2026-12-06"
        )));
    }

    #[test]
    fn tasks_card_registers_hits_for_every_task() {
        let rect = RectI::new(0, 0, 270, 600);
        let mut state = AppState::default();
        state.lines = vec![
            "# Recent".to_owned(),
            "## headline2".to_owned(),
            "- [ ] task 1".to_owned(),
            "- [ ] task 2".to_owned(),
            "- [ ] task 3".to_owned(),
            "- [ ] task 4".to_owned(),
            "- [ ] task 5".to_owned(),
            "- [ ] task 6".to_owned(),
        ];
        state.side_panel_page = SidePanelPage::Related;
        let mut frame = Frame::new();
        draw_chat_panel(&mut frame, rect, &state, false);
        for index in 2..8 {
            let id = ids::related_detail_row(index);
            assert!(
                frame.hits.regions().iter().any(|region| region.id == id),
                "missing task row hit region {id:?}"
            );
        }
    }
}
