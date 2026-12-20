//! Shared file-tree types: node paths are relative to the vault root, and tree-row order is the widget Id order.

use std::path::PathBuf;

/// A file or folder in the notes directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileNode {
    pub name: String,
    /// Path relative to the vault root; empty for the root itself.
    pub path: PathBuf,
    pub is_dir: bool,
    pub children: Vec<FileNode>,
}

/// A currently expanded row in the sidebar file tree, indexed the same way as `ids::tree_node`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub depth: usize,
}
