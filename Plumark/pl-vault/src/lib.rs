//! pl-vault — Notebook/file management: directory tree, file CRUD, saving, and watching
//!
//! The current implementation scans a local directory; the root defaults to the `notes`
//! folder next to the executable.

use pl_core::vault::FileNode;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// The default vault root: the `notes` folder in the directory containing the running
/// program.
pub fn notes_root() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("notes")
}

/// Reads the directory tree; creates the root if it does not exist, and silently ignores
/// hidden items and unreadable children.
pub fn scan_tree(root: &Path) -> Vec<FileNode> {
    let _ = fs::create_dir_all(root);
    scan_dir(root, Path::new(""), 0)
}

/// Collect all file paths from a scanned tree in deterministic order.
pub fn collect_file_paths(nodes: &[FileNode], output: &mut Vec<PathBuf>) {
    for node in nodes {
        if node.is_dir {
            collect_file_paths(&node.children, output);
        } else {
            output.push(node.path.clone());
        }
    }
}

fn scan_dir(base: &Path, relative: &Path, depth: usize) -> Vec<FileNode> {
    if depth >= 16 {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(base.join(relative)) else {
        return Vec::new();
    };
    let mut nodes = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let child_relative = relative.join(&name);
        let is_dir = kind.is_dir();
        let children = if is_dir {
            scan_dir(base, &child_relative, depth + 1)
        } else if kind.is_file() {
            Vec::new()
        } else {
            continue;
        };
        nodes.push(FileNode {
            name,
            path: child_relative,
            is_dir,
            children,
        });
    }
    nodes.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });
    nodes
}

/// Creates a new file and returns its path relative to the root; a numeric suffix is
/// appended automatically on name collisions.
pub fn create_file(root: &Path, parent: &Path, name: &str) -> io::Result<PathBuf> {
    let path = unique_path(root, parent, name)?;
    if let Some(directory) = path.parent() {
        fs::create_dir_all(root.join(directory))?;
    }
    let title = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Note".to_owned());
    fs::write(root.join(&path), format!("# {title}\n"))?;
    Ok(path)
}

/// Creates a new folder and returns its path relative to the root; a numeric suffix is
/// appended automatically on name collisions.
pub fn create_dir(root: &Path, parent: &Path, name: &str) -> io::Result<PathBuf> {
    let path = unique_path(root, parent, name)?;
    fs::create_dir_all(root.join(&path))?;
    Ok(path)
}

/// Renames a file or folder and returns the new relative path.
pub fn rename_entry(root: &Path, relative: &Path, name: &str) -> io::Result<PathBuf> {
    validate_name(name)?;
    if relative.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Cannot rename the vault root",
        ));
    }
    let parent = relative.parent().unwrap_or_else(|| Path::new(""));
    let target = parent.join(name);
    if target == relative {
        return Ok(relative.to_path_buf());
    }
    if root.join(&target).exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Name already exists",
        ));
    }
    fs::rename(root.join(relative), root.join(&target))?;
    Ok(target)
}

/// Moves a file or folder into the target folder; moving into itself or a descendant
/// is rejected.
pub fn move_entry(root: &Path, relative: &Path, target_dir: &Path) -> io::Result<PathBuf> {
    if relative.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Cannot move the vault root",
        ));
    }
    if target_dir.starts_with(relative) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Cannot move a folder into itself",
        ));
    }
    let name = relative
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid path"))?
        .to_string_lossy()
        .into_owned();
    let target = unique_path(root, target_dir, &name)?;
    if target == relative {
        return Ok(relative.to_path_buf());
    }
    fs::create_dir_all(root.join(target_dir))?;
    fs::rename(root.join(relative), root.join(&target))?;
    Ok(target)
}

/// Deletes an entry by moving it into the hidden `.trash` directory rather than erasing
/// the data outright.
pub fn trash_entry(root: &Path, relative: &Path) -> io::Result<()> {
    if relative.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Cannot delete the vault root",
        ));
    }
    let trash = Path::new(".trash");
    let name = relative
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid path"))?
        .to_string_lossy()
        .into_owned();
    let target = unique_path(root, trash, &name)?;
    fs::create_dir_all(root.join(trash))?;
    fs::rename(root.join(relative), root.join(target))?;
    Ok(())
}

fn validate_name(name: &str) -> io::Result<()> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
    {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid name"));
    }
    Ok(())
}

fn unique_path(root: &Path, parent: &Path, name: &str) -> io::Result<PathBuf> {
    validate_name(name)?;
    let name = name.trim();
    let (stem, extension) = match name.rfind('.') {
        Some(index) if index > 0 => (&name[..index], &name[index..]),
        _ => (name, ""),
    };
    for attempt in 0..1000 {
        let candidate = if attempt == 0 {
            name.to_owned()
        } else {
            format!("{stem} ({attempt}){extension}")
        };
        let path = parent.join(candidate);
        if !root.join(&path).exists() {
            return Ok(path);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "No available name",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_directories_before_files() {
        let root = std::env::temp_dir().join(format!("pl-vault-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("alpha")).unwrap();
        fs::write(root.join("zeta.md"), "# zeta").unwrap();
        fs::write(root.join("alpha/note.md"), "# note").unwrap();
        fs::write(root.join(".hidden"), "ignored").unwrap();

        let nodes = scan_tree(&root);
        assert_eq!(nodes.len(), 2);
        assert!(nodes[0].is_dir);
        assert_eq!(nodes[0].path, Path::new("alpha"));
        assert_eq!(nodes[0].children[0].path, Path::new("alpha/note.md"));
        assert_eq!(nodes[1].path, Path::new("zeta.md"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn creates_renames_moves_and_trashes_entries() {
        let root = std::env::temp_dir().join(format!("pl-vault-crud-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let folder = create_dir(&root, Path::new(""), "daily").unwrap();
        assert_eq!(folder, Path::new("daily"));
        let file = create_file(&root, &folder, "note.md").unwrap();
        assert_eq!(file, Path::new("daily/note.md"));
        assert!(root.join(&file).is_file());

        let renamed = rename_entry(&root, &file, "journal.md").unwrap();
        assert_eq!(renamed, Path::new("daily/journal.md"));
        assert!(!root.join(&file).exists());

        let moved = move_entry(&root, &renamed, Path::new("")).unwrap();
        assert_eq!(moved, Path::new("journal.md"));
        assert!(root.join(&moved).is_file());
        assert!(move_entry(&root, Path::new("daily"), Path::new("daily/sub")).is_err());

        trash_entry(&root, &moved).unwrap();
        assert!(!root.join(&moved).exists());
        assert!(root.join(".trash/journal.md").is_file());

        let _ = fs::remove_dir_all(&root);
    }
}
