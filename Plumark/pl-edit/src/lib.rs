//! pl-edit — Editing transactions: block shortcut input and source-offset write-back
//!
//! The WYSIWYG side operates only on source byte offsets; all edits ultimately write
//! back to `AppState::lines`.

pub mod document;

pub use document::{
    backspace_at_cursor, delete_forward_at_cursor, hard_break_at_cursor, insert_at_cursor,
    is_empty_block_at_cursor, newline_at_cursor, paragraph_break_at_cursor, toggle_task_at_cursor,
};
