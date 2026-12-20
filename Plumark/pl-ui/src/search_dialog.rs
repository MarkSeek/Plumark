//! Ctrl+P search dialog: scrim, query input, result list, and match highlighting.
//!
//! Like the context menu, it is drawn in logical pixel coordinates, with hit regions registered last to keep it above all panels.

use crate::primitives::{
    approx_text_width, caret, file_icon, hline, outlined_panel, rich_text, scrollbar, search_icon,
    text,
};
use pl_core::{ids, scrollbar_geometry, AppState, SearchHit, SearchHitKind};
use rr_core::{Color, RectI};
use rr_frame::Frame;

const DIALOG_WIDTH: i32 = 660;
const DIALOG_HEIGHT: i32 = 448;
const HEADER_HEIGHT: i32 = 48;
const INPUT_HEIGHT: i32 = 44;
const LIST_GAP: i32 = 12;
const FOOTER_HEIGHT: i32 = 30;
const RESULT_HEIGHT: i32 = 48;
/// Fixed column width reserved for the scrollbar on the right of the result list, preventing result rows from overlapping it.
const SCROLL_GUTTER: i32 = 12;

/// Position of the search dialog on the canvas: horizontally centered and near the top to leave room for context.
pub fn dialog_rect(state: &AppState) -> RectI {
    let canvas_width = state.canvas_width();
    let canvas_height = state.canvas_height();
    let width = DIALOG_WIDTH.min(canvas_width - 48).max(240);
    let height = DIALOG_HEIGHT.min(canvas_height - 48).max(200);
    let x = ((canvas_width - width) / 2).max(0);
    let y = ((canvas_height - height) / 4).max(0);
    RectI::new(x, y, width, height)
}

/// Query input rectangle.
pub fn search_input_rect(dialog: RectI) -> RectI {
    RectI::new(
        dialog.x + 16,
        dialog.y + HEADER_HEIGHT,
        dialog.width - 32,
        INPUT_HEIGHT,
    )
}

/// Visible rectangle of the result list.
pub fn result_list_rect(dialog: RectI) -> RectI {
    RectI::new(
        dialog.x + 16,
        dialog.y + HEADER_HEIGHT + INPUT_HEIGHT + LIST_GAP,
        dialog.width - 32,
        dialog.height - HEADER_HEIGHT - INPUT_HEIGHT - LIST_GAP - FOOTER_HEIGHT,
    )
}

/// Scrollbar track rectangle, also serving as the hit region for clicks and drags.
pub fn scroll_track_rect(dialog: RectI) -> RectI {
    let list = result_list_rect(dialog);
    RectI::new(
        list.right() - SCROLL_GUTTER,
        list.y,
        SCROLL_GUTTER,
        list.height,
    )
}

/// Rectangle of a single result row; returns `None` when invisible. The caller must still register a hit by index so the row can be clicked after scrolling.
pub fn result_rect(dialog: RectI, index: usize, scroll_y: i32) -> Option<RectI> {
    let list = result_list_rect(dialog);
    let y = list.y + index as i32 * RESULT_HEIGHT - scroll_y;
    if y + RESULT_HEIGHT < list.y || y > list.y + list.height {
        return None;
    }
    Some(RectI::new(
        list.x,
        y,
        list.width - SCROLL_GUTTER,
        RESULT_HEIGHT,
    ))
}

/// Number of rows in the current list: recent files when there is no query, search results otherwise.
pub fn visible_row_count(state: &AppState) -> usize {
    if state.search.showing_recent() {
        state.recent_rows().len()
    } else {
        state.search.hits.len()
    }
}

/// Maximum scroll offset of the result list.
pub fn max_result_scroll(state: &AppState, dialog: RectI) -> i32 {
    let list = result_list_rect(dialog);
    (visible_row_count(state) as i32 * RESULT_HEIGHT - list.height).max(0)
}

/// Scroll the result list by a line-based wheel delta; `delta_lines` follows the same direction as `Event::Wheel::delta`, with positive values scrolling up.
pub fn scroll_search_results(state: &mut AppState, delta_lines: f32) {
    let max = max_result_scroll(state, dialog_rect(state));
    let pixels = (delta_lines * RESULT_HEIGHT as f32).round() as i32;
    state.search.scroll_y = (state.search.scroll_y - pixels).clamp(0, max);
}

/// Adjust the result list scroll so the specified hit row is visible.
pub fn reveal_search_hit(state: &mut AppState, index: usize) {
    let list = result_list_rect(dialog_rect(state));
    let top = index as i32 * RESULT_HEIGHT;
    let bottom = top + RESULT_HEIGHT;
    if top < state.search.scroll_y {
        state.search.scroll_y = top;
    } else if bottom > state.search.scroll_y + list.height {
        state.search.scroll_y = bottom - list.height;
    }
}

/// Case-sensitivity toggle rectangle.
fn case_toggle_rect(dialog: RectI) -> RectI {
    RectI::new(dialog.right() - 92, dialog.y + 12, 40, 25)
}

/// Close button rectangle.
fn close_rect(dialog: RectI) -> RectI {
    RectI::new(dialog.right() - 42, dialog.y + 12, 26, 25)
}

/// Clamp a byte offset to the nearest UTF-8 character boundary for safe slicing during segment coloring.
fn clamp_boundary(value: &str, mut offset: usize) -> usize {
    while offset > 0 && !value.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// Split a piece of text into three segments by byte range — "prefix / match / suffix" — for segment coloring.
fn highlight_range(value: &str, start: usize, end: usize, base: Color) -> Vec<(String, Color)> {
    let start = clamp_boundary(value, start.min(value.len()));
    let end = clamp_boundary(value, end.min(value.len())).max(start);
    vec![
        (value[..start].to_owned(), base),
        (value[start..end].to_owned(), pl_theme::ACCENT),
        (value[end..].to_owned(), base),
    ]
}

/// First line of a result: the filename; highlight the matched fragment for filename hits.
fn title_segments(state: &AppState, hit: &SearchHit) -> Vec<(String, Color)> {
    let title = state
        .docs
        .get(hit.doc_index)
        .map(|doc| doc.title.as_str())
        .unwrap_or("Untitled");
    if hit.kind == SearchHitKind::Filename {
        highlight_range(
            title,
            hit.byte_start,
            hit.byte_end,
            pl_theme::TEXT_SECONDARY,
        )
    } else {
        vec![(title.to_owned(), pl_theme::TEXT_SECONDARY)]
    }
}

/// Second line of a result: show the relative path for filename hits, or a context snippet for content hits.
fn detail_segments(state: &AppState, hit: &SearchHit) -> Vec<(String, Color)> {
    if hit.kind == SearchHitKind::Filename {
        let path = state
            .docs
            .get(hit.doc_index)
            .and_then(|doc| doc.path.as_ref())
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| pl_i18n::tr("Filename Match"));
        return vec![(path, pl_theme::TEXT_FAINT)];
    }
    content_segments(state, hit)
}

/// Extract the line containing a content hit and split it into three segments — "prefix / match / suffix" — for segment coloring.
fn content_segments(state: &AppState, hit: &SearchHit) -> Vec<(String, Color)> {
    let source = if Some(hit.doc_index) == state.searchable_active_doc() {
        state.source_text()
    } else {
        state
            .docs
            .get(hit.doc_index)
            .map(|doc| doc.content.clone())
            .unwrap_or_default()
    };
    let Some(line) = source.lines().nth(hit.line) else {
        return vec![(String::new(), pl_theme::TEXT_MUTED)];
    };
    let characters: Vec<char> = line.chars().collect();
    let col = hit.col.min(characters.len());
    let match_len = state.search.query.chars().count().max(1);
    let matched_end = (col + match_len).min(characters.len());
    let from = col.saturating_sub(12);
    let to = (matched_end + 28).min(characters.len());
    let prefix: String = characters[from..col].iter().collect();
    let matched: String = characters[col..matched_end].iter().collect();
    let suffix: String = characters[matched_end..to].iter().collect();
    let mut segments: Vec<(String, Color)> = Vec::new();
    if from > 0 {
        segments.push(("…".to_owned(), pl_theme::TEXT_FAINT));
    }
    segments.push((prefix, pl_theme::TEXT_MUTED));
    segments.push((matched, pl_theme::ACCENT));
    segments.push((suffix, pl_theme::TEXT_MUTED));
    if to < characters.len() {
        segments.push(("…".to_owned(), pl_theme::TEXT_FAINT));
    }
    segments
}

/// Draw the search dialog. The caller should draw it after menus so it stays on top.
pub fn draw_search_dialog(frame: &mut Frame, state: &AppState, input_focused: bool) {
    let dialog = dialog_rect(state);
    frame.rect(
        RectI::new(0, 0, state.canvas_width(), state.canvas_height()),
        pl_theme::SCRIM,
    );
    frame.round_rect(
        RectI::new(dialog.x + 3, dialog.y + 4, dialog.width, dialog.height),
        10,
        Color::rgba(0, 0, 0, 110),
    );
    outlined_panel(frame, dialog, 10, pl_theme::ELEVATED, pl_theme::BORDER);
    // Register the whole dialog hit region first so clicks on blank areas do not fall through to panels below and close the overlay;
    // the input, buttons, and result rows registered afterwards are higher in the hit order and remain clickable.
    frame.hit_rect(ids::SEARCH_DIALOG, dialog);

    // Title row: magnifying glass, title, case toggle, and close button.
    search_icon(frame, dialog.x + 18, dialog.y + 15, pl_theme::ICON);
    text(
        frame,
        dialog.x + 43,
        dialog.y + 31,
        pl_i18n::tr("Search"),
        pl_theme::FONT_SUBTITLE,
        pl_theme::TEXT,
    );
    let count = if state.search.showing_recent() {
        pl_i18n::tr1("{} recent files", state.recent_rows().len())
    } else {
        pl_i18n::tr1("{} results", state.search.hits.len())
    };
    let count_width = approx_text_width(&count, pl_theme::FONT_META) as i32;
    text(
        frame,
        case_toggle_rect(dialog).x - 10 - count_width,
        dialog.y + 29,
        &count,
        pl_theme::FONT_META,
        pl_theme::TEXT_MUTED,
    );
    let case_rect = case_toggle_rect(dialog);
    frame.round_rect(
        case_rect,
        5,
        if state.search.case_sensitive {
            pl_theme::ACTIVE
        } else {
            pl_theme::HOVER
        },
    );
    text(
        frame,
        case_rect.x + 8,
        case_rect.y + 18,
        "Aa",
        pl_theme::FONT_HINT,
        if state.search.case_sensitive {
            pl_theme::ACCENT
        } else {
            pl_theme::TEXT_MUTED
        },
    );
    frame.hit_rect(ids::SEARCH_CASE_TOGGLE, case_rect);

    let close = close_rect(dialog);
    frame.round_rect(close, 5, pl_theme::HOVER);
    text(
        frame,
        close.x + 8,
        close.y + 18,
        "×",
        pl_theme::FONT_SUBTITLE,
        pl_theme::TEXT_SECONDARY,
    );
    frame.hit_rect(ids::SEARCH_CLOSE, close);

    // Query input: reuse the hand-written pattern of the chat input box.
    let input = search_input_rect(dialog);
    outlined_panel(frame, input, 6, pl_theme::INPUT, pl_theme::BORDER);
    search_icon(frame, input.x + 10, input.y + 14, pl_theme::ICON);
    frame.hit_rect(ids::SEARCH_INPUT, input);
    let text_x = input.x + 35;
    let baseline = input.y + 29;
    let displayed = state.search.displayed_query();
    let cursor = state.search.query.len().min(state.search.cursor);
    if displayed.is_empty() {
        text(
            frame,
            text_x,
            baseline,
            pl_i18n::tr("Enter a keyword to search all documents…"),
            pl_theme::FONT_HINT,
            pl_theme::TEXT_MUTED,
        );
    } else {
        text(
            frame,
            text_x,
            baseline,
            &displayed,
            pl_theme::FONT_HINT,
            pl_theme::TEXT,
        );
        if let Some((start, end)) = state.search.query_selection_range() {
            let start_x = text_x
                + approx_text_width(
                    &displayed[..start.min(displayed.len())],
                    pl_theme::FONT_HINT,
                ) as i32;
            let width = approx_text_width(
                &displayed[start.min(displayed.len())..end.min(displayed.len())],
                pl_theme::FONT_HINT,
            )
            .max(1.0) as i32;
            frame.rect(
                RectI::new(start_x, input.y + 10, width, 19),
                pl_theme::SELECTION_DIM,
            );
        }
    }
    if input_focused {
        let before = approx_text_width(
            &displayed[..cursor.min(displayed.len())],
            pl_theme::FONT_HINT,
        );
        let caret_x = text_x + before as i32;
        let caret_top = input.y + 10;
        caret(frame, caret_x, caret_top, input.y + 29, pl_theme::CURSOR);
        frame.set_ime_cursor(RectI::new(caret_x, caret_top, 1, 19));
    }
    hline(
        frame,
        input.x,
        input.y + input.height + 5,
        input.width,
        pl_theme::BORDER,
    );

    // Result list: show recent files when there is no query, otherwise show filename and content hits.
    let list = result_list_rect(dialog);
    frame.push_clip(list);
    if state.search.showing_recent() {
        let rows = state.recent_rows();
        if rows.is_empty() {
            text(
                frame,
                list.x + 12,
                list.y + 30,
                pl_i18n::tr("No recently opened files"),
                pl_theme::FONT_HINT,
                pl_theme::TEXT_MUTED,
            );
        } else {
            for (index, row) in rows.iter().enumerate() {
                let Some(rect) = result_rect(dialog, index, state.search.scroll_y) else {
                    continue;
                };
                // Reuse the search-result Id range when there is no query: no hit rows will register the same Id at this point.
                let id = ids::search_result(index);
                let selected = index == state.search.selected;
                if selected {
                    frame.round_rect(rect, 4, pl_theme::ACTIVE);
                } else if state.is_hovered(id) {
                    frame.round_rect(rect, 4, pl_theme::HOVER);
                }
                frame.hit_rect(id, rect);
                file_icon(
                    frame,
                    rect.x + 10,
                    rect.y + 17,
                    if selected {
                        pl_theme::ACCENT
                    } else {
                        pl_theme::ICON
                    },
                );
                text(
                    frame,
                    rect.x + 34,
                    rect.y + 19,
                    &row.name,
                    pl_theme::FONT_HINT,
                    if selected {
                        pl_theme::ACCENT
                    } else {
                        pl_theme::TEXT_SECONDARY
                    },
                );
                text(
                    frame,
                    rect.x + 34,
                    rect.y + 38,
                    row.path.to_string_lossy().into_owned(),
                    pl_theme::FONT_META,
                    pl_theme::TEXT_FAINT,
                );
            }
        }
    } else if state.search.hits.is_empty() {
        text(
            frame,
            list.x + 12,
            list.y + 30,
            pl_i18n::tr("No matching filenames or document content"),
            pl_theme::FONT_HINT,
            pl_theme::TEXT_MUTED,
        );
    } else {
        for index in 0..state.search.hits.len() {
            let Some(row) = result_rect(dialog, index, state.search.scroll_y) else {
                continue;
            };
            let id = ids::search_result(index);
            if index == state.search.selected {
                frame.round_rect(row, 4, pl_theme::ACTIVE);
            } else if state.is_hovered(id) {
                frame.round_rect(row, 4, pl_theme::HOVER);
            }
            let hit = state.search.hits[index];
            let owned_title = title_segments(state, &hit);
            let title_parts: Vec<(&str, Color)> = owned_title
                .iter()
                .map(|(value, color)| (value.as_str(), *color))
                .collect();
            rich_text(
                frame,
                row.x + 10,
                row.y + 19,
                &title_parts,
                pl_theme::FONT_HINT,
            );
            let label = if hit.kind == SearchHitKind::Filename {
                pl_i18n::tr("Filename")
            } else {
                pl_i18n::tr1("Body · Line {}", hit.line + 1)
            };
            let label_width = approx_text_width(&label, pl_theme::FONT_META) as i32;
            text(
                frame,
                row.right() - 10 - label_width,
                row.y + 19,
                &label,
                pl_theme::FONT_META,
                pl_theme::TEXT_FAINT,
            );
            let owned_segments = detail_segments(state, &hit);
            let segments: Vec<(&str, Color)> = owned_segments
                .iter()
                .map(|(value, color)| (value.as_str(), *color))
                .collect();
            rich_text(
                frame,
                row.x + 10,
                row.y + 38,
                &segments,
                pl_theme::FONT_META,
            );
            frame.hit_rect(id, row);
        }
    }
    frame.pop_clip();

    let max_scroll = max_result_scroll(state, dialog);
    if max_scroll > 0 {
        let content_height = visible_row_count(state) as i32 * RESULT_HEIGHT;
        let geometry =
            scrollbar_geometry(list.y, list.height, content_height, state.search.scroll_y);
        scrollbar(
            frame,
            list.right() - 8,
            geometry.track_top,
            geometry.track_height,
            geometry.thumb_y,
            geometry.thumb_height,
            pl_theme::SCROLL_TRACK,
            pl_theme::SCROLL_THUMB,
        );
        // Register after the result rows so hit testing selects the scrollbar rather than the rows it covers.
        frame.hit_rect(ids::SEARCH_SCROLL, scroll_track_rect(dialog));
    }

    text(
        frame,
        dialog.x + 18,
        dialog.y + dialog.height - 11,
        pl_i18n::tr("↑↓ Select   Enter Open   Esc Close"),
        pl_theme::FONT_META,
        pl_theme::TEXT_MUTED,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use pl_core::AppState;
    use std::path::PathBuf;

    #[test]
    fn dialog_is_centered_and_result_rows_follow_scroll() {
        let state = AppState::new(1200, 800);
        let dialog = dialog_rect(&state);
        assert_eq!(dialog.x, (1200 - dialog.width) / 2);
        let row0 = result_rect(dialog, 0, 0).unwrap();
        let row2 = result_rect(dialog, 2, 0).unwrap();
        assert_eq!(row2.y - row0.y, 2 * RESULT_HEIGHT);
        let scrolled = result_rect(dialog, 2, RESULT_HEIGHT).unwrap();
        assert_eq!(scrolled.y, row2.y - RESULT_HEIGHT);
    }

    #[test]
    fn scrollbar_track_abuts_result_rows_without_overlapping() {
        let state = AppState::new(1000, 700);
        let dialog = dialog_rect(&state);
        let list = result_list_rect(dialog);
        let row = result_rect(dialog, 0, 0).unwrap();
        let track = scroll_track_rect(dialog);
        assert_eq!(track.x, row.right());
        assert_eq!(track.y, list.y);
        assert_eq!(track.height, list.height);
        assert!(track.right() <= list.right());
    }

    #[test]
    fn tiny_viewport_still_yields_positive_dialog() {
        let state = AppState::new(200, 120);
        let dialog = dialog_rect(&state);
        assert!(dialog.width > 0 && dialog.height > 0);
        assert!(dialog.x >= 0 && dialog.y >= 0);
    }

    #[test]
    fn empty_query_shows_recent_rows_and_query_switches_to_hits() {
        let root =
            std::env::temp_dir().join(format!("pl-ui-search-recent-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&root);
        let note = root.join("recent-note.md");
        std::fs::write(&note, "# note").unwrap();

        let mut state = AppState::new(1000, 700);
        state.vault_root = root.clone();
        state.set_recent_paths(vec![PathBuf::from("recent-note.md")]);
        assert!(state.search.showing_recent());
        assert_eq!(visible_row_count(&state), 1);
        assert_eq!(ids::search_result_index(ids::search_result(0)), Some(0));

        state.search.set_query("note");
        state.search.hits.push(SearchHit {
            doc_index: 0,
            kind: SearchHitKind::Content,
            byte_start: 2,
            byte_end: 6,
            line: 0,
            col: 2,
        });
        assert!(!state.search.showing_recent());
        assert_eq!(visible_row_count(&state), 1);

        let _ = std::fs::remove_dir_all(&root);
    }
}
