//! Local mock data: sample documents, sidebar entries, tabs, and chat messages.

use std::path::PathBuf;

use crate::{DocId, TabTarget};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    pub id: DocId,
    pub title: String,
    pub content: String,
    /// Disk path of a document in the file tree; `None` for in-memory demo documents.
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarIcon {
    File,
    Folder,
    Journals,
    Calendar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidebarEntry {
    pub label: &'static str,
    pub doc_index: usize,
    /// Target opened on click; Journals and Calendar are virtual pages and correspond to no document in `docs`.
    pub target: TabTarget,
    pub icon: SidebarIcon,
    /// y offset relative to the top of the sidebar.
    pub offset_y: i32,
    pub show_focus: bool,
    /// Static entries of the MEMORY group have been replaced by the real file tree and are no longer drawn.
    pub in_memory: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatRole {
    User,
    Assistant,
}

/// Completion status of a chat message; Pending means the background Agent is still running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatMessageState {
    Pending,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub text: String,
    pub state: ChatMessageState,
    /// Summary of tools executed for this reply.
    pub tool_log: Vec<String>,
}

pub fn docs() -> Vec<Doc> {
    vec![
        Doc {
            id: DocId(0),
            title: "Untitled 1".to_owned(),
            content: String::new(),
            path: None,
        },
        Doc {
            id: DocId(1),
            title: "2026-10-06".to_owned(),
            content: "# 2026-10-06\n\nA daily note created for the local demo.\n\n- [x] Review the week\n- [ ] Collect ideas\n".to_owned(),
            path: None,
        },
        Doc {
            id: DocId(2),
            title: "Untitled 2".to_owned(),
            content: "# Untitled 2\n\nStart writing here. Use `Ctrl+E` to switch between Source and Preview.\n".to_owned(),
            path: None,
        },
        Doc {
            id: DocId(3),
            title: "Untitled".to_owned(),
            content: "# Untitled\n\nAn empty note in the local mock vault.\n".to_owned(),
            path: None,
        },
        Doc {
            id: DocId(4),
            title: "Journals".to_owned(),
            content: "# Journals\n\n## Today\n\nA short journal entry.\n\n> Notes are kept in memory for this demo.\n".to_owned(),
            path: None,
        },
        Doc {
            id: DocId(5),
            title: "Calendar".to_owned(),
            content: "# Calendar\n\n- [x] Monday: plan the sprint\n- [ ] Wednesday: review notes\n- Friday: write summary\n".to_owned(),
            path: None,
        },
        Doc {
            id: DocId(6),
            title: "Agent".to_owned(),
            content: "# Agent\n\nThis note is a placeholder for agent experiments.\n".to_owned(),
            path: None,
        },
        Doc {
            id: DocId(7),
            title: "TabDebug".to_owned(),
            content: "# TabDebug\n\nDebug note for tab and scroll behavior.\n".to_owned(),
            path: None,
        },
    ]
}

pub fn sidebar_entries() -> Vec<SidebarEntry> {
    vec![
        SidebarEntry {
            label: "Journals",
            doc_index: 4,
            target: TabTarget::Journals,
            icon: SidebarIcon::Journals,
            offset_y: 56,
            show_focus: false,
            in_memory: false,
        },
        SidebarEntry {
            label: "Calendar",
            doc_index: 5,
            target: TabTarget::Calendar,
            icon: SidebarIcon::Calendar,
            offset_y: 90,
            show_focus: false,
            in_memory: false,
        },
    ]
}

pub fn initial_tabs() -> Vec<TabTarget> {
    vec![
        TabTarget::Doc(DocId(0)),
        TabTarget::Journals,
        TabTarget::Calendar,
    ]
}

pub fn first_sidebar_index_for_doc(doc_index: usize) -> usize {
    sidebar_entries()
        .iter()
        .position(|entry| entry.doc_index == doc_index)
        .unwrap_or(0)
}

pub fn reply(input: &str) -> String {
    let trimmed = input.trim();
    let preview: String = trimmed.chars().take(40).collect();
    if trimmed.is_empty() {
        "I did not receive any text. Try typing a question.".to_owned()
    } else {
        format!(
            "Mock reply: received \"{preview}\" ({} characters). This is a local demo; no network call was made.",
            trimmed.chars().count()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_data_has_expected_entries() {
        assert_eq!(docs().len(), 8);
        assert_eq!(
            initial_tabs(),
            vec![
                TabTarget::Doc(DocId(0)),
                TabTarget::Journals,
                TabTarget::Calendar
            ]
        );
        assert_eq!(first_sidebar_index_for_doc(4), 0);
        assert!(reply("hello").contains("hello"));
    }
}
