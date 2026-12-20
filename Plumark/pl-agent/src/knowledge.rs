//! Vault knowledge base: scans all files, splits them into chunks, and selects context by keyword relevance.

use pl_core::vault::FileNode;
use std::fs;

/// Maximum number of files included in a single request.
const MAX_FILES: usize = 200;
/// Maximum number of bytes read from a single file.
const MAX_FILE_BYTES: u64 = 64 * 1024;
/// Maximum total number of bytes read across all files.
const MAX_TOTAL_BYTES: usize = 1024 * 1024;
/// Maximum number of characters in a single chunk.
const MAX_CHUNK_CHARS: usize = 1200;

/// A text chunk with its relative path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub path: String,
    pub text: String,
}

/// Recursively expands the file tree, keeping only regular files.
fn flatten(nodes: &[FileNode], out: &mut Vec<FileNode>) {
    for node in nodes {
        if node.is_dir {
            flatten(&node.children, out);
        } else {
            out.push(node.clone());
        }
    }
}

/// Splits text into chunks by paragraph; overly long paragraphs are further split by character count.
fn split_chunks(text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    for paragraph in text.split("\n\n") {
        let paragraph = paragraph.trim();
        if paragraph.is_empty() {
            continue;
        }
        let mut rest = paragraph;
        while rest.chars().count() > MAX_CHUNK_CHARS {
            let boundary = rest
                .char_indices()
                .nth(MAX_CHUNK_CHARS)
                .map(|(index, _)| index)
                .unwrap_or(rest.len());
            chunks.push(rest[..boundary].trim().to_owned());
            rest = rest[boundary..].trim();
        }
        if !rest.is_empty() {
            chunks.push(rest.to_owned());
        }
    }
    chunks
}

/// Scans all text files under the vault and splits them into chunks; hidden items, binaries,
/// and over-limit files are skipped.
pub fn collect(root: &std::path::Path) -> Vec<Chunk> {
    let tree = pl_vault::scan_tree(root);
    let mut files = Vec::new();
    flatten(&tree, &mut files);
    let mut chunks = Vec::new();
    let mut total = 0usize;
    for node in files {
        if chunks.len() >= MAX_FILES {
            break;
        }
        let Some(name) = node.path.to_str() else {
            continue;
        };
        if name.split('/').any(|part| part.starts_with('.')) {
            continue;
        }
        let path = root.join(&node.path);
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES || total >= MAX_TOTAL_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        total = total.saturating_add(bytes.len());
        for chunk in split_chunks(&text) {
            chunks.push(Chunk {
                path: name.replace('\\', "/"),
                text: chunk,
            });
        }
    }
    chunks
}

/// Extracts search terms from a question: keeps the whole sentence and also splits it on
/// whitespace and common punctuation.
fn query_terms(question: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let whole = question.trim();
    if whole.len() >= 2 {
        terms.push(whole.to_lowercase());
    }
    for token in whole.split(|c: char| c.is_whitespace() || "，。！？、；：,.-!?".contains(c))
    {
        let token = token.trim().to_lowercase();
        if token.chars().count() >= 2 && !terms.contains(&token) {
            terms.push(token);
        }
    }
    terms
}

fn score(chunk: &Chunk, terms: &[String]) -> usize {
    let path = chunk.path.to_lowercase();
    let body = chunk.text.to_lowercase();
    terms
        .iter()
        .map(|term| {
            pl_search::search_text(&body, term, false).len()
                + if path.contains(term) { 4 } else { 0 }
        })
        .sum()
}

/// Selects the chunks most relevant to the question and joins them into context text
/// that can be injected into a system/user message.
pub fn retrieve(chunks: &[Chunk], question: &str, budget_chars: usize) -> String {
    if chunks.is_empty() {
        return "(No readable notes in the vault)".to_owned();
    }
    let terms = query_terms(question);
    let mut ranked: Vec<(usize, &Chunk)> = chunks
        .iter()
        .enumerate()
        .map(|(_, chunk)| (score(chunk, &terms), chunk))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.path.cmp(&b.1.path)));

    let mut result = String::new();
    let mut used = 0usize;
    let mut selected = 0usize;
    for (_, chunk) in ranked {
        let entry = format!("- {}:\n{}\n", chunk.path, chunk.text);
        let size = entry.chars().count();
        if selected > 0 && used + size > budget_chars {
            break;
        }
        result.push_str(&entry);
        used += size;
        selected += 1;
        if used >= budget_chars {
            break;
        }
    }
    if result.is_empty() {
        "(No note excerpts relevant to the question)".to_owned()
    } else {
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_paragraphs_and_long_text() {
        let chunks = split_chunks("First part\n\nSecond part");
        assert_eq!(chunks, vec!["First part", "Second part"]);
        let long = "x".repeat(MAX_CHUNK_CHARS + 10);
        let chunks = split_chunks(&long);
        assert_eq!(chunks.len(), 2);
    }

    #[test]
    fn query_terms_keep_whole_question_and_tokens() {
        let terms = query_terms("Summarize my notes please");
        assert!(terms.contains(&"summarize my notes please".to_lowercase()));
        assert!(terms.contains(&"summarize".to_owned()));
        assert!(terms.contains(&"notes".to_owned()));
    }

    #[test]
    fn collect_skips_hidden_and_reads_notes() {
        let root = std::env::temp_dir().join(format!("pl-agent-kb-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.md"), "apple banana\n\nsome content").unwrap();
        fs::write(root.join(".hidden/secret.md"), "should not appear").unwrap();
        fs::write(root.join("sub/b.txt"), "[1, 2, 3]").unwrap();
        let chunks = collect(&root);
        let paths: Vec<&str> = chunks.iter().map(|chunk| chunk.path.as_str()).collect();
        assert!(paths.contains(&"a.md"));
        assert!(paths.contains(&"sub/b.txt"));
        assert!(!paths.iter().any(|path| path.contains("hidden")));
        let context = retrieve(&chunks, "banana", 6000);
        assert!(context.contains("a.md"));
        let _ = fs::remove_dir_all(&root);
    }
}
