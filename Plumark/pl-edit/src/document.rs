//! Source-offset editing and Typora-style block shortcut input.

use pl_core::Editor;

/// Inserts text at the WYSIWYG cursor.
pub fn insert_at_cursor(state: &mut Editor, text: &str) {
    let offset = state.wysiwyg_cursor;
    state.insert_text_at_byte(offset, text);
}

/// Deletes the character before the WYSIWYG cursor; deletes the whole selection if one exists.
pub fn backspace_at_cursor(state: &mut Editor) {
    if state.pending_hard_break.is_some() {
        // Backspace on the visual-only Shift+Enter line removes that line without touching the source.
        state.clear_pending_hard_break();
        return;
    }
    if let Some((start, end)) = state.selection_range() {
        state.delete_range(start, end);
        return;
    }
    let offset = state.wysiwyg_cursor;
    if offset == 0 {
        return;
    }
    let source = state.source_text();
    let (line, _) = state.line_col_from_byte(offset);
    let line_start = state.byte_from_line_col(line, 0);
    let line_end = state.byte_from_line_col(line, usize::MAX);
    let current = &source[line_start..line_end];
    if empty_block_prefix_len(current).is_some() {
        // Backspace on an empty list/task/quote item should delete the whole item: remove
        // the marker together with the newline before it, otherwise an empty line is left
        // in the source after the marker is gone while the cursor appears to be back at
        // the end of the previous item.
        let start = source[..line_start].rfind('\n').unwrap_or(line_start);
        state.delete_range(start, line_end);
        return;
    }
    let previous = source[..offset]
        .char_indices()
        .next_back()
        .map(|(index, _)| index)
        .unwrap_or(0);
    state.delete_range(previous, offset);
}

/// Deletes the character after the WYSIWYG cursor; deletes the whole selection if one exists.
pub fn delete_forward_at_cursor(state: &mut Editor) {
    if state.pending_hard_break.is_some() {
        state.clear_pending_hard_break();
        return;
    }
    if let Some((start, end)) = state.selection_range() {
        state.delete_range(start, end);
        return;
    }
    let source = state.source_text();
    let offset = state.wysiwyg_cursor.min(source.len());
    let end = source[offset..]
        .char_indices()
        .next()
        .map(|(index, character)| offset + index + character.len_utf8())
        .unwrap_or(offset);
    state.delete_range(offset, end);
}

/// On Enter, continues list, task-list, or quote markers according to the current block;
/// an empty marker line ends the block.
pub fn newline_at_cursor(state: &mut Editor) {
    state.clear_pending_hard_break();
    let source = state.source_text();
    let offset = state.wysiwyg_cursor.min(source.len());
    let (line, _) = state.line_col_from_byte(offset);
    let line_start = state.byte_from_line_col(line, 0);
    let line_end = state.byte_from_line_col(line, usize::MAX);
    let current = &source[line_start..line_end];
    if empty_block_prefix_len(current).is_some() {
        // Replace the marker line together with its trailing newline by a single newline,
        // which both ends the list and leaves the cursor at the start of the next line.
        let replace_end = line_end + pl_core::source_lines::line_break_len_at(&source, line_end);
        state.replace_document_bytes(line_start, replace_end, "\n");
        return;
    }
    let insertion = format!("\n{}", continuation_prefix(current));
    state.insert_text_at_byte(offset, &insertion);
}

/// Enter creates a new paragraph: ordinary lines are separated by a blank line, while
/// list/task/quote lines continue their markers.
/// Pressing Enter again when the current line has only a marker and no content clears the
/// marker, ends the block, and moves the cursor to the new paragraph.
pub fn paragraph_break_at_cursor(state: &mut Editor) {
    state.clear_pending_hard_break();
    let source = state.source_text();
    let offset = state.wysiwyg_cursor.min(source.len());
    let (line, _) = state.line_col_from_byte(offset);
    let line_start = state.byte_from_line_col(line, 0);
    let line_end = state.byte_from_line_col(line, usize::MAX);
    let current = &source[line_start..line_end];
    if empty_block_prefix_len(current).is_some() {
        // Replace an empty marker line together with its trailing newline by a single
        // newline: the source becomes "list / blank line / new paragraph", and the cursor
        // naturally lands at the start of the new paragraph instead of staying on the
        // previous list or separator line.
        let replace_end = line_end + pl_core::source_lines::line_break_len_at(&source, line_end);
        state.replace_document_bytes(line_start, replace_end, "\n");
        return;
    }
    let prefix = continuation_prefix(current);
    let insertion = if prefix.is_empty() {
        "\n\n".to_owned()
    } else {
        format!("\n{prefix}")
    };
    state.insert_text_at_byte(offset, &insertion);
}

/// Shift+Enter requests an in-paragraph visual line break at the caret. The break is only
/// shown visually until a real character is typed, so the source stays clean and a blank
/// source line cannot be confused with a paragraph separator.
pub fn hard_break_at_cursor(state: &mut Editor) {
    if state.selection_range().is_none() {
        if let Some(pending) = state.pending_hard_break {
            if state.wysiwyg_cursor == pending {
                // A consecutive Shift+Enter materializes the previous visual-only break even
                // when its line is empty, then opens another visual line at the new caret.
                state.clear_pending_hard_break();
                let needs_separator = pl_core::source_lines::is_hard_break_continuation_line(
                    state.source_str(),
                    pending,
                );
                let insertion = if needs_separator { "  \n\n" } else { "  \n" };
                state.insert_text_at_byte(pending, insertion);
                let cursor = pending + "  \n".len();
                state.set_wysiwyg_cursor(cursor);
                state.start_pending_hard_break();
                return;
            }
        }
        if state.start_pending_hard_break() {
            return;
        }
    }
    let source = state.source_text();
    let offset = state.wysiwyg_cursor.min(source.len());
    state.insert_text_at_byte(offset, "  \n");
}

/// Toggles the task-list checkbox state of the current line.
pub fn toggle_task_at_cursor(state: &mut Editor) {
    let source = state.source_text();
    let (line, _) = state.line_col_from_byte(state.wysiwyg_cursor);
    let line_start = state.byte_from_line_col(line, 0);
    let line_end = state.byte_from_line_col(line, usize::MAX);
    let current = &source[line_start..line_end];
    let trimmed = current.trim_start();
    let Some((bullet, checked)) = ["- ", "* ", "+ "].into_iter().find_map(|bullet| {
        let rest = trimmed.strip_prefix(bullet)?;
        if rest.starts_with("[x] ") || rest.starts_with("[X] ") {
            Some((bullet, true))
        } else if rest.starts_with("[ ] ") {
            Some((bullet, false))
        } else {
            None
        }
    }) else {
        return;
    };
    let indent_len = current.len() - trimmed.len();
    let marker_start = line_start + indent_len;
    let marker_end = marker_start + 6;
    if marker_end > line_end {
        return;
    }
    let prefix_text = if checked {
        format!("{bullet}[ ] ")
    } else {
        format!("{bullet}[x] ")
    };
    state.delete_range(marker_start, marker_end);
    state.insert_text_at_byte(marker_start, &prefix_text);
}

/// Returns the byte length of the whole line when it contains only a block marker
/// (list, task, quote) and no body text.
///
/// Indentation and the whitespace after the marker both count as part of the marker,
/// so clearing the entire line returns it to an ordinary paragraph.
fn empty_block_prefix_len(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    let indent_len = line.len() - trimmed.len();
    let marker_len = if trimmed.starts_with("- [ ] ")
        || trimmed.starts_with("- [x] ")
        || trimmed.starts_with("- [X] ")
        || trimmed.starts_with("* [ ] ")
        || trimmed.starts_with("* [x] ")
        || trimmed.starts_with("* [X] ")
        || trimmed.starts_with("+ [ ] ")
        || trimmed.starts_with("+ [x] ")
        || trimmed.starts_with("+ [X] ")
    {
        6
    } else if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        2
    } else if let Some(len) = quote_marker_len(trimmed) {
        len
    } else {
        let digits = trimmed
            .chars()
            .take_while(|character| character.is_ascii_digit())
            .count();
        if digits > 0 && trimmed[digits..].starts_with(". ") {
            digits + 2
        } else {
            return None;
        }
    };
    (trimmed.len() >= marker_len && trimmed[marker_len..].trim().is_empty())
        .then_some(indent_len + marker_len)
}

/// The byte length of consecutive quote markers at the start of a line: `> `, `> > `,
/// and `>>> ` all count as one group of quote markers.
fn quote_marker_len(trimmed: &str) -> Option<usize> {
    if !trimmed.starts_with('>') {
        return None;
    }
    let mut len = 0usize;
    let mut rest = trimmed;
    while let Some(after_quote) = rest.strip_prefix('>') {
        len += 1;
        rest = after_quote;
        if let Some(after_space) = rest.strip_prefix(' ') {
            len += 1;
            rest = after_space;
        } else if let Some(after_tab) = rest.strip_prefix('\t') {
            len += 1;
            rest = after_tab;
        }
    }
    Some(len)
}

/// Whether the line at the current cursor contains only a block marker (list, task,
/// quote) and no body text.
///
/// Enter on an empty marker line means ending the current block and should not be
/// rewritten into a hard line break by the Shift state.
pub fn is_empty_block_at_cursor(state: &Editor) -> bool {
    let source = state.source_text();
    let offset = state.wysiwyg_cursor.min(source.len());
    let (line, _) = state.line_col_from_byte(offset);
    let line_start = state.byte_from_line_col(line, 0);
    let line_end = state.byte_from_line_col(line, usize::MAX);
    empty_block_prefix_len(&source[line_start..line_end]).is_some()
}

/// Derives the continuation prefix for the next line from the current line's text.
fn continuation_prefix(line: &str) -> String {
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    if trimmed.starts_with("- [ ] ") || trimmed.starts_with("- [x] ") {
        return format!("{indent}- [ ] ");
    }
    if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        return format!("{indent}- ");
    }
    if let Some(len) = quote_marker_len(trimmed) {
        let mut prefix = trimmed[..len].to_owned();
        if !prefix.ends_with(' ') && !prefix.ends_with('\t') {
            prefix.push(' ');
        }
        return format!("{indent}{prefix}");
    }
    let digits = trimmed
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .count();
    if digits > 0 && trimmed[digits..].starts_with(". ") {
        let number: usize = trimmed[..digits].parse().unwrap_or(1);
        return format!("{indent}{}. ", number + 1);
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newline_continues_task_and_quoted_lines() {
        let mut state = Editor::empty(1);
        state.lines = vec!["- [ ] Item".to_owned()].into();
        state.set_wysiwyg_cursor(state.source_text().len());
        newline_at_cursor(&mut state);
        assert_eq!(state.lines, vec!["- [ ] Item", "- [ ] "]);

        let mut state = Editor::empty(1);
        state.lines = vec!["> Quote".to_owned()].into();
        state.set_wysiwyg_cursor(state.source_text().len());
        newline_at_cursor(&mut state);
        assert_eq!(state.lines, vec!["> Quote", "> "]);
    }

    #[test]
    fn newline_keeps_nested_marker_indent() {
        let mut state = Editor::empty(1);
        state.lines = vec!["- Orange".to_owned(), "  - Tangerine".to_owned()].into();
        state.set_wysiwyg_cursor(state.source_text().len());
        newline_at_cursor(&mut state);
        assert_eq!(state.lines, vec!["- Orange", "  - Tangerine", "  - "]);

        let mut state = Editor::empty(1);
        state.lines = vec!["  - [x] Task".to_owned()].into();
        state.set_wysiwyg_cursor(state.source_text().len());
        newline_at_cursor(&mut state);
        assert_eq!(state.lines, vec!["  - [x] Task", "  - [ ] "]);

        let mut state = Editor::empty(1);
        state.lines = vec!["  > Quote".to_owned()].into();
        state.set_wysiwyg_cursor(state.source_text().len());
        newline_at_cursor(&mut state);
        assert_eq!(state.lines, vec!["  > Quote", "  > "]);

        let mut state = Editor::empty(1);
        state.lines = vec!["  3. Item".to_owned()].into();
        state.set_wysiwyg_cursor(state.source_text().len());
        newline_at_cursor(&mut state);
        assert_eq!(state.lines, vec!["  3. Item", "  4. "]);
    }

    #[test]
    fn paragraph_break_exits_empty_list_item_into_a_new_paragraph() {
        let mut state = Editor::empty(1);
        state.lines = vec!["First item".to_owned(), "- ".to_owned()].into();
        state.set_wysiwyg_cursor(state.source_text().len());
        paragraph_break_at_cursor(&mut state);

        assert_eq!(
            state.lines,
            vec!["First item".to_owned(), String::new(), String::new()]
        );
        assert_eq!(state.wysiwyg_cursor, state.source_text().len());
    }

    #[test]
    fn paragraph_break_with_following_line_moves_cursor_to_that_line() {
        let cases = [
            (
                vec!["* List item", "- ", ""],
                vec!["* List item", "", ""],
                2,
            ),
            (
                vec!["* List item", "- ", "Following"],
                vec!["* List item", "", "Following"],
                2,
            ),
            (
                vec!["* List item", "- ", "", "Following"],
                vec!["* List item", "", "", "Following"],
                2,
            ),
        ];
        for (lines, expected_lines, expected_line) in cases {
            let mut state = Editor::empty(1);
            state.lines = lines
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
                .into();
            let cursor = state.byte_from_line_col(1, usize::MAX);
            state.set_wysiwyg_cursor(cursor);
            paragraph_break_at_cursor(&mut state);

            assert_eq!(
                state.lines,
                expected_lines
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                state.wysiwyg_cursor,
                state.byte_from_line_col(expected_line, 0),
                "cursor should leave the separator and enter the following line"
            );
        }
    }

    #[test]
    fn paragraph_break_continues_nested_quote_markers() {
        for (source, expected) in [
            ("> Quote", "> "),
            ("> > Level two", "> > "),
            ("> > > Level three", "> > > "),
            (">>> Compact", ">>> "),
            ("  > > Indented", "  > > "),
        ] {
            let mut state = Editor::empty(1);
            state.lines = vec![source.to_owned()].into();
            state.set_wysiwyg_cursor(state.source_text().len());
            paragraph_break_at_cursor(&mut state);
            assert_eq!(
                state.lines,
                vec![source.to_owned(), expected.to_owned()],
                "source: {source}"
            );
        }
    }

    #[test]
    fn paragraph_break_exits_empty_nested_quote() {
        for marker in ["> ", "> > ", "> > > ", ">>> "] {
            let mut state = Editor::empty(1);
            state.lines = vec!["Quote".to_owned(), marker.to_owned()].into();
            state.set_wysiwyg_cursor(state.source_text().len());
            paragraph_break_at_cursor(&mut state);
            assert_eq!(
                state.lines,
                vec!["Quote".to_owned(), String::new(), String::new()],
                "marker: {marker}"
            );
        }
    }

    #[test]
    fn paragraph_break_exits_empty_task_ordered_and_quote_lines() {
        for source in [
            "- [ ] ", "* ", "+   ", "3. ", "> ", "  - ", "  - [x] ", "  4. ", "  > ",
        ] {
            let mut state = Editor::empty(1);
            state.lines = vec!["Existing content".to_owned(), source.to_owned()].into();
            state.set_wysiwyg_cursor(state.source_text().len());
            paragraph_break_at_cursor(&mut state);
            assert_eq!(
                state.lines,
                vec!["Existing content".to_owned(), String::new(), String::new()],
                "source: {source}"
            );
            assert_eq!(state.wysiwyg_cursor, state.source_text().len());
        }
    }

    #[test]
    fn paragraph_break_keeps_list_with_content() {
        let mut state = Editor::empty(1);
        state.lines = vec!["Last item".to_owned(), "- Has content".to_owned()].into();
        state.set_wysiwyg_cursor(state.source_text().len());
        paragraph_break_at_cursor(&mut state);
        assert_eq!(
            state.lines,
            vec![
                "Last item".to_owned(),
                "- Has content".to_owned(),
                "- ".to_owned()
            ]
        );
    }

    #[test]
    fn paragraph_break_separates_plain_paragraphs_with_a_blank_line() {
        let mut state = Editor::empty(1);
        state.lines = vec!["Body text".to_owned()].into();
        state.set_wysiwyg_cursor(state.source_text().len());
        paragraph_break_at_cursor(&mut state);

        assert_eq!(
            state.lines,
            vec!["Body text".to_owned(), String::new(), String::new()]
        );
        assert_eq!(state.wysiwyg_cursor, state.source_text().len());
    }

    #[test]
    fn paragraph_break_still_continues_list_markers() {
        let mut state = Editor::empty(1);
        state.lines = vec!["1. first".to_owned(), "- Item".to_owned()].into();
        state.set_wysiwyg_cursor(state.source_text().len());
        paragraph_break_at_cursor(&mut state);
        assert_eq!(
            state.lines,
            vec!["1. first".to_owned(), "- Item".to_owned(), "- ".to_owned()]
        );

        let mut state = Editor::empty(1);
        state.lines = vec!["> Quote".to_owned()].into();
        state.set_wysiwyg_cursor(state.source_text().len());
        paragraph_break_at_cursor(&mut state);
        assert_eq!(state.lines, vec!["> Quote".to_owned(), "> ".to_owned()]);
    }

    #[test]
    fn hard_break_mid_line_shows_pending_line_until_typing() {
        let mut state = Editor::empty(1);
        state.lines = vec!["Linebreak".to_owned()].into();
        state.set_wysiwyg_cursor("Line".len());
        hard_break_at_cursor(&mut state);

        assert_eq!(state.lines, vec!["Linebreak"]);
        assert_eq!(state.pending_hard_break, Some("Line".len()));
        assert_eq!(state.wysiwyg_cursor, "Line".len());

        insert_at_cursor(&mut state, "X");
        assert_eq!(state.lines, vec!["Line  ".to_owned(), "Xbreak".to_owned()]);
        assert_eq!(state.source_text(), "Line  \nXbreak");
        assert_eq!(state.pending_hard_break, None);
        assert_eq!(state.wysiwyg_cursor, "Line  \nX".len());
    }

    #[test]
    fn typing_on_implicit_hard_break_line_keeps_following_paragraph() {
        let mut state = Editor::empty(1);
        state.lines = vec!["段落3  ".to_owned(), String::new(), "段落4".to_owned()].into();
        let continuation = state.byte_from_line_col(1, 0);
        state.set_wysiwyg_cursor(continuation);
        insert_at_cursor(&mut state, "在");
        insert_at_cursor(&mut state, "大");

        assert_eq!(
            state.lines,
            vec![
                "段落3  ".to_owned(),
                "在大".to_owned(),
                String::new(),
                "段落4".to_owned()
            ]
        );
        assert_eq!(
            state.wysiwyg_cursor,
            state.byte_from_line_col(1, usize::MAX)
        );
    }

    #[test]
    fn hard_break_at_line_end_shows_pending_line_until_typing() {
        for (initial, expected) in [
            (
                vec!["行1".to_owned(), "行2".to_owned(), "行3".to_owned()],
                vec![
                    "行1  ".to_owned(),
                    "在".to_owned(),
                    "行2".to_owned(),
                    "行3".to_owned(),
                ],
            ),
            (
                vec![
                    "行1".to_owned(),
                    String::new(),
                    "行2".to_owned(),
                    "行3".to_owned(),
                ],
                vec![
                    "行1  ".to_owned(),
                    "在".to_owned(),
                    String::new(),
                    "行2".to_owned(),
                    "行3".to_owned(),
                ],
            ),
        ] {
            let mut state = Editor::empty(1);
            state.lines = initial.clone().into();
            state.set_wysiwyg_cursor("行1".len());
            hard_break_at_cursor(&mut state);

            assert_eq!(state.lines, initial, "Shift+Enter must not edit the source");
            assert_eq!(state.pending_hard_break, Some("行1".len()));
            assert_eq!(state.wysiwyg_cursor, "行1".len());

            insert_at_cursor(&mut state, "在");
            assert_eq!(state.pending_hard_break, None);
            assert_eq!(state.lines, expected);
            assert_eq!(
                state.wysiwyg_cursor,
                state.byte_from_line_col(1, usize::MAX),
                "caret must sit after the typed character"
            );
        }
    }

    #[test]
    fn backspace_and_enter_cancel_pending_hard_break() {
        let mut state = Editor::empty(1);
        state.lines = vec!["行1".to_owned(), String::new(), "行2".to_owned()].into();
        state.set_wysiwyg_cursor("行1".len());
        hard_break_at_cursor(&mut state);
        backspace_at_cursor(&mut state);
        assert_eq!(state.lines, vec!["行1", "", "行2"]);
        assert_eq!(state.pending_hard_break, None);
        assert_eq!(state.wysiwyg_cursor, "行1".len());

        hard_break_at_cursor(&mut state);
        newline_at_cursor(&mut state);
        assert_eq!(state.pending_hard_break, None);
        assert_eq!(state.lines, vec!["行1", "", "", "行2"]);
    }

    #[test]
    fn typing_after_shift_enter_keeps_separator_shape() {
        for (initial, expected) in [
            (
                vec!["段落3".to_owned(), String::new(), "段落4".to_owned()],
                vec![
                    "段落3  ".to_owned(),
                    "在大".to_owned(),
                    String::new(),
                    "段落4".to_owned(),
                ],
            ),
            (
                vec!["段落3".to_owned(), "段落4".to_owned()],
                vec!["段落3  ".to_owned(), "在大".to_owned(), "段落4".to_owned()],
            ),
        ] {
            let mut state = Editor::empty(1);
            state.lines = initial.into();
            state.set_wysiwyg_cursor("段落3".len());
            hard_break_at_cursor(&mut state);
            insert_at_cursor(&mut state, "在");
            insert_at_cursor(&mut state, "大");

            assert_eq!(state.lines, expected);
        }
    }

    #[test]
    fn consecutive_shift_enter_materializes_two_spaces_on_every_line() {
        let mut state = Editor::empty(1);
        state.lines = vec!["行1".to_owned(), String::new(), "行2".to_owned()].into();
        state.set_wysiwyg_cursor("行1".len());

        hard_break_at_cursor(&mut state);
        assert_eq!(state.source_text(), "行1\n\n行2");
        assert_eq!(state.pending_hard_break, Some("行1".len()));

        hard_break_at_cursor(&mut state);
        assert_eq!(state.source_text(), "行1  \n\n\n行2");
        assert_eq!(state.pending_hard_break, Some("行1  \n".len()));

        hard_break_at_cursor(&mut state);
        assert_eq!(state.source_text(), "行1  \n  \n\n\n行2");
        assert_eq!(state.pending_hard_break, Some("行1  \n  \n".len()));

        insert_at_cursor(&mut state, "X");
        assert_eq!(state.source_text(), "行1  \n  \n  \nX\n\n行2");
        assert_eq!(state.pending_hard_break, None);
        assert_eq!(
            state.wysiwyg_cursor,
            state.source_text().find('X').unwrap() + 'X'.len_utf8()
        );
    }

    #[test]
    fn consecutive_shift_enter_works_on_empty_document() {
        let mut state = Editor::empty(1);
        for _ in 0..3 {
            hard_break_at_cursor(&mut state);
        }
        assert_eq!(state.source_text(), "  \n  \n");
        assert_eq!(state.pending_hard_break, Some("  \n  \n".len()));
    }

    #[test]
    fn toggle_task_switches_marker() {
        let mut state = Editor::empty(1);
        state.lines = vec!["- [ ] Item".to_owned()].into();
        state.set_wysiwyg_cursor(3);
        toggle_task_at_cursor(&mut state);
        assert_eq!(state.lines[0], "- [x] Item");
    }

    #[test]
    fn toggle_task_supports_star_plus_and_uppercase_markers() {
        for (source, expected) in [
            ("* [ ] Item", "* [x] Item"),
            ("+ [ ] Item", "+ [x] Item"),
            ("* [x] Item", "* [ ] Item"),
            ("+ [X] Item", "+ [ ] Item"),
            ("  * [ ] Item", "  * [x] Item"),
        ] {
            let mut state = Editor::empty(1);
            state.lines = vec![source.to_owned()].into();
            state.set_wysiwyg_cursor(0);
            toggle_task_at_cursor(&mut state);
            assert_eq!(state.lines[0], expected, "source: {source}");
        }
    }

    #[test]
    fn both_panes_edit_the_same_source() {
        let mut state = Editor::empty(1);
        state.lines = vec!["éà".to_owned()].into();
        state.set_wysiwyg_cursor(2);
        insert_at_cursor(&mut state, "ê");
        assert_eq!(state.lines[0], "éêà");

        state.set_active_pane(pl_core::EditorPane::Source);
        state.cursor_line = 0;
        state.cursor_col = 0;
        state.insert_text("ç");
        assert_eq!(state.lines[0], "çéêà");

        state.set_active_pane(pl_core::EditorPane::Wysiwyg);
        assert_eq!(
            state.wysiwyg_cursor,
            state.byte_from_line_col(0, state.cursor_col)
        );
    }

    #[test]
    fn insert_and_backspace_use_source_offsets() {
        let mut state = Editor::empty(1);
        state.lines = vec!["éà".to_owned()].into();
        state.set_wysiwyg_cursor(2);
        insert_at_cursor(&mut state, "ê");
        assert_eq!(state.lines[0], "éêà");
        backspace_at_cursor(&mut state);
        assert_eq!(state.lines[0], "éà");
    }

    #[test]
    fn backspace_removes_empty_list_item_without_leaving_blank_source_line() {
        for (first, second, expected_first, expected_second) in [
            ("- Apple", "- Banana", "- Apple", "- Banana"),
            ("1. Apple", "2. Banana", "1. Apple", "2. Banana"),
        ] {
            let mut state = Editor::empty(1);
            state.lines = vec![first.to_owned(), second.to_owned()].into();
            let end = state.byte_from_line_col(0, usize::MAX);
            state.set_wysiwyg_cursor(end);
            paragraph_break_at_cursor(&mut state);
            insert_at_cursor(&mut state, "Hi");

            backspace_at_cursor(&mut state);
            backspace_at_cursor(&mut state);
            backspace_at_cursor(&mut state);

            assert_eq!(
                state.lines,
                vec![expected_first.to_owned(), expected_second.to_owned()],
                "source: {first}"
            );
            assert_eq!(
                state.wysiwyg_cursor,
                state.byte_from_line_col(0, usize::MAX)
            );
        }
    }
}
