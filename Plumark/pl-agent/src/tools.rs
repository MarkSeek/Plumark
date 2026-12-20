//! Function Calling tools: JSON schemas, mode gating, and safe file operations within the vault.

use crate::knowledge::{collect, Chunk};
use crate::types::{AgentError, AgentMode, ToolResult};
use pl_core::vault::FileNode;
use serde_json::{json, Value};
use std::fs;
use std::path::{Component, Path, PathBuf};

const MAX_READ_BYTES: u64 = 64 * 1024;
const MAX_SEARCH_HITS: usize = 20;

fn readonly_schemas() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "list_notes",
                "description": "List relative paths of all files and folders in the vault",
                "parameters": {"type": "object", "properties": {}, "additionalProperties": false},
            },
        }),
        json!({
            "type": "function",
            "function": {
                "name": "read_note",
                "description": "Read the complete text of a file in the vault; path is relative to the vault root",
                "parameters": {
                    "type": "object",
                    "properties": {"path": {"type": "string", "description": "Relative path, e.g. notes/a.md"}},
                    "required": ["path"],
                    "additionalProperties": false,
                },
            },
        }),
        json!({
            "type": "function",
            "function": {
                "name": "search_notes",
                "description": "Search all vault files by keyword, returning relative paths and matching excerpts",
                "parameters": {
                    "type": "object",
                    "properties": {"query": {"type": "string", "description": "Search keyword"}},
                    "required": ["query"],
                    "additionalProperties": false,
                },
            },
        }),
    ]
}

fn write_schemas() -> Vec<Value> {
    let content_property = json!({
        "type": "string",
        "description": "Markdown text to write",
    });
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "write_note",
                "description": "Overwrite a file in the vault; create it if it does not exist",
                "parameters": {
                    "type": "object",
                    "properties": {"path": {"type": "string"}, "content": content_property},
                    "required": ["path", "content"],
                    "additionalProperties": false,
                },
            },
        }),
        json!({
            "type": "function",
            "function": {
                "name": "create_note",
                "description": "Create a new file in the vault; if the name exists, a number is appended automatically; returns the actual path",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Target relative path"},
                        "content": {"type": "string", "description": "Optional initial content"},
                    },
                    "required": ["path"],
                    "additionalProperties": false,
                },
            },
        }),
        json!({
            "type": "function",
            "function": {
                "name": "append_note",
                "description": "Append text to the end of a file in the vault",
                "parameters": {
                    "type": "object",
                    "properties": {"path": {"type": "string"}, "content": {"type": "string"}},
                    "required": ["path", "content"],
                    "additionalProperties": false,
                },
            },
        }),
    ]
}

/// Generates tool declarations based on mode: Q&A mode includes no write tools.
pub fn tool_schemas(mode: AgentMode) -> Vec<Value> {
    let mut tools = readonly_schemas();
    if mode == AgentMode::Agent {
        tools.extend(write_schemas());
    }
    tools
}

fn is_write_tool(name: &str) -> bool {
    matches!(name, "write_note" | "create_note" | "append_note")
}

/// Validates a relative path: rejects absolute paths, upward traversal, hidden directories,
/// non-text extensions, and symbolic links.
pub fn safe_path(root: &Path, relative: &str) -> Result<PathBuf, AgentError> {
    let path = Path::new(relative);
    if relative.trim().is_empty() || path.as_os_str().is_empty() {
        return Err(AgentError::Tool("Path cannot be empty".to_owned()));
    }
    for component in path.components() {
        let Component::Normal(part) = component else {
            return Err(AgentError::Tool(format!(
                "Illegal path component: {relative}"
            )));
        };
        let part = part.to_string_lossy();
        if part.starts_with('.') {
            return Err(AgentError::Tool(format!(
                "Access to hidden items is not allowed: {relative}"
            )));
        }
    }
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_lowercase();
    if !matches!(extension.as_str(), "" | "md" | "txt") {
        return Err(AgentError::Tool(format!(
            "Only Markdown or text files are allowed: {relative}"
        )));
    }
    let canonical_root = root
        .canonicalize()
        .map_err(|error| AgentError::Io(error.to_string()))?;
    let candidate = root.join(path);
    let mut ancestor = candidate.as_path();
    while !ancestor.exists() {
        ancestor = ancestor
            .parent()
            .ok_or_else(|| AgentError::Tool("Path is outside the vault root".to_owned()))?;
    }
    let canonical_ancestor = ancestor
        .canonicalize()
        .map_err(|error| AgentError::Io(error.to_string()))?;
    if canonical_ancestor != canonical_root && !canonical_ancestor.starts_with(&canonical_root) {
        return Err(AgentError::Tool(
            "Path is outside the vault root".to_owned(),
        ));
    }
    if let Ok(metadata) = fs::symlink_metadata(&candidate) {
        if metadata.file_type().is_symlink() {
            return Err(AgentError::Tool(
                "Writing through symbolic links is not allowed".to_owned(),
            ));
        }
    }
    Ok(candidate)
}

fn arg_string(arguments: &Value, key: &str) -> Result<String, AgentError> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| AgentError::Tool(format!("Missing argument {key}")))
}

fn collect_paths(nodes: &[FileNode], out: &mut Vec<String>) {
    for node in nodes {
        out.push(node.path.to_string_lossy().replace('\\', "/"));
        collect_paths(&node.children, out);
    }
}

fn list_notes(root: &Path) -> Result<String, AgentError> {
    let mut paths = Vec::new();
    collect_paths(&pl_vault::scan_tree(root), &mut paths);
    Ok(if paths.is_empty() {
        "Vault is empty".to_owned()
    } else {
        paths.join("\n")
    })
}

fn read_note(root: &Path, arguments: &Value) -> Result<String, AgentError> {
    let relative = arg_string(arguments, "path")?;
    let path = safe_path(root, &relative)?;
    let metadata = fs::metadata(&path).map_err(|error| AgentError::Io(error.to_string()))?;
    if metadata.len() > MAX_READ_BYTES {
        return Err(AgentError::Tool(
            "File is too large to read completely".to_owned(),
        ));
    }
    fs::read_to_string(&path).map_err(|error| AgentError::Io(error.to_string()))
}

fn search_notes(root: &Path, arguments: &Value) -> Result<String, AgentError> {
    let query = arg_string(arguments, "query")?;
    let chunks: Vec<Chunk> = collect(root)
        .into_iter()
        .filter(|chunk| pl_search::search_text(&chunk.text, &query, false).len() > 0)
        .collect();
    if chunks.is_empty() {
        return Ok(format!("No notes containing \"{query}\""));
    }
    let mut lines = Vec::new();
    for chunk in chunks.into_iter().take(MAX_SEARCH_HITS) {
        let preview: String = chunk.text.chars().take(300).collect();
        lines.push(format!("{}: {}", chunk.path, preview.replace('\n', " ")));
    }
    Ok(lines.join("\n"))
}

fn write_note(root: &Path, arguments: &Value) -> Result<String, AgentError> {
    let relative = arg_string(arguments, "path")?;
    let content = arg_string(arguments, "content")?;
    let path = safe_path(root, &relative)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| AgentError::Io(error.to_string()))?;
    }
    fs::write(&path, content).map_err(|error| AgentError::Io(error.to_string()))?;
    Ok(format!("Wrote {}", relative))
}

fn create_note(root: &Path, arguments: &Value) -> Result<String, AgentError> {
    let relative = arg_string(arguments, "path")?;
    let path = safe_path(root, &relative)?;
    if path.exists() {
        return Err(AgentError::Tool(format!("File already exists: {relative}")));
    }
    let parent = path
        .parent()
        .map(|value| value.strip_prefix(root).unwrap_or(value))
        .unwrap_or_else(|| Path::new(""));
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| AgentError::Tool("Invalid file name".to_owned()))?;
    let created = pl_vault::create_file(root, parent, name)
        .map_err(|error| AgentError::Io(error.to_string()))?;
    if let Some(content) = arguments.get("content").and_then(Value::as_str) {
        fs::write(root.join(&created), content)
            .map_err(|error| AgentError::Io(error.to_string()))?;
    }
    Ok(format!(
        "Created {}",
        created.to_string_lossy().replace('\\', "/")
    ))
}

fn append_note(root: &Path, arguments: &Value) -> Result<String, AgentError> {
    let relative = arg_string(arguments, "path")?;
    let content = arg_string(arguments, "content")?;
    let path = safe_path(root, &relative)?;
    let mut existing = if path.exists() {
        fs::read_to_string(&path).map_err(|error| AgentError::Io(error.to_string()))?
    } else {
        String::new()
    };
    if !existing.is_empty() && !existing.ends_with('\n') {
        existing.push('\n');
    }
    existing.push_str(&content);
    if !existing.ends_with('\n') {
        existing.push('\n');
    }
    fs::write(&path, existing).map_err(|error| AgentError::Io(error.to_string()))?;
    Ok(format!("Appended to {}", relative))
}

/// Executes a tool requested by the model; returns error text when arguments are invalid
/// or the mode disallows the tool.
pub fn execute_tool(
    name: &str,
    arguments: &str,
    root: &Path,
    mode: AgentMode,
) -> Result<ToolResult, AgentError> {
    if mode == AgentMode::Qa && is_write_tool(name) {
        return Err(AgentError::Tool(
            "File modification is not allowed in Q&A mode".to_owned(),
        ));
    }
    let parsed: Value = if arguments.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(arguments).map_err(|error| {
            AgentError::Protocol(format!("Tool arguments are not valid JSON: {error}"))
        })?
    };
    let content = match name {
        "list_notes" => list_notes(root)?,
        "read_note" => read_note(root, &parsed)?,
        "search_notes" => search_notes(root, &parsed)?,
        "write_note" => write_note(root, &parsed)?,
        "create_note" => create_note(root, &parsed)?,
        "append_note" => append_note(root, &parsed)?,
        _ => return Err(AgentError::Tool(format!("Unknown tool: {name}"))),
    };
    Ok(ToolResult {
        call_id: String::new(),
        content,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(tools: &[Value]) -> Vec<String> {
        tools
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn qa_mode_exposes_only_readonly_tools() {
        let qa = names(&tool_schemas(AgentMode::Qa));
        assert!(qa.contains(&"read_note".to_owned()));
        assert!(!qa.contains(&"write_note".to_owned()));
        let agent = names(&tool_schemas(AgentMode::Agent));
        assert!(agent.contains(&"write_note".to_owned()));
        assert!(agent.contains(&"create_note".to_owned()));
    }

    #[test]
    fn qa_mode_rejects_write_tool_even_if_called() {
        let root = std::env::temp_dir();
        let error = execute_tool(
            "write_note",
            r#"{"path":"a.md","content":"x"}"#,
            &root,
            AgentMode::Qa,
        )
        .unwrap_err();
        assert!(matches!(error, AgentError::Tool(_)));
    }

    #[test]
    fn safe_path_rejects_traversal_hidden_and_binary() {
        let root = std::env::temp_dir();
        assert!(safe_path(&root, "../a.md").is_err());
        assert!(safe_path(&root, "/a.md").is_err());
        assert!(safe_path(&root, ".hidden/a.md").is_err());
        assert!(safe_path(&root, "a.png").is_err());
        assert!(safe_path(&root, "a/b.md").is_ok());
    }

    #[test]
    fn tools_create_read_and_append_note() {
        let root = std::env::temp_dir().join(format!("pl-agent-tools-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let created = execute_tool(
            "create_note",
            r##"{"path":"todo.md","content":"# To-do"}"##,
            &root,
            AgentMode::Agent,
        )
        .unwrap();
        assert!(created.content.contains("todo.md"));
        let appended = execute_tool(
            "append_note",
            r#"{"path":"todo.md","content":"- Buy milk"}"#,
            &root,
            AgentMode::Agent,
        )
        .unwrap();
        assert!(appended.content.contains("todo.md"));
        let read = execute_tool(
            "read_note",
            r#"{"path":"todo.md"}"#,
            &root,
            AgentMode::Agent,
        )
        .unwrap();
        assert!(read.content.contains("Buy milk"));
        let list = execute_tool("list_notes", "", &root, AgentMode::Agent).unwrap();
        assert!(list.content.contains("todo.md"));
        let _ = fs::remove_dir_all(&root);
    }
}
