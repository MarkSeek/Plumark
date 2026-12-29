//! Streaming, disk-backed full-text search for the Ctrl+P dialog.
//!
//! Files are opened and read line by line from disk on demand, so the memory footprint
//! does not grow with the size of the vault. Results carry the file path and a short
//! context snippet, allowing the UI to render and open hits without keeping document
//! contents in `AppState::docs`.

use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pl_core::{DocId, SearchHit, SearchHitKind, SearchResult, SearchSnippet};

use crate::find_matches;

/// Upper bound on the bytes streamed from a single file. Larger or binary files are skipped.
pub const MAX_SEARCH_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Characters of context kept before and after a match in a result snippet.
const SNIPPET_BEFORE: usize = 12;
const SNIPPET_AFTER: usize = 28;
/// How often to check the cancellation generation while streaming one large file.
const CANCEL_CHECK_LINES: usize = 32;
/// How many bytes to read before re-checking cancellation within a single large line.
const CANCEL_CHECK_BYTES: u64 = 64 * 1024;
/// Number of hits buffered before delivering a chunk to the caller.
const CHUNK_SIZE: usize = 24;
/// Maximum time between chunk deliveries while hits are still being found.
const CHUNK_FLUSH_INTERVAL: Duration = Duration::from_millis(40);

/// Receives hits produced by one streaming search pass.
trait HitSink {
    /// Record one hit; return `false` when no more hits should be produced.
    fn push(&mut self, result: SearchResult) -> bool;
    /// Deliver buffered hits when enough time has elapsed since the last delivery.
    fn flush_if_due(&mut self) {}
}

/// Buffers hits into chunks so the caller can render results while the scan is still running.
struct ChunkCollector<F> {
    buffer: Vec<SearchResult>,
    count: usize,
    limit: usize,
    last_flush: Instant,
    emit: F,
}

impl<F: FnMut(Vec<SearchResult>)> ChunkCollector<F> {
    fn new(limit: usize, emit: F) -> Self {
        Self {
            buffer: Vec::with_capacity(CHUNK_SIZE),
            count: 0,
            limit,
            last_flush: Instant::now(),
            emit,
        }
    }

    fn flush(&mut self) {
        if !self.buffer.is_empty() {
            let chunk = std::mem::replace(&mut self.buffer, Vec::with_capacity(CHUNK_SIZE));
            (self.emit)(chunk);
        }
        self.last_flush = Instant::now();
    }
}

impl<F: FnMut(Vec<SearchResult>)> HitSink for ChunkCollector<F> {
    fn push(&mut self, result: SearchResult) -> bool {
        if self.count >= self.limit {
            return false;
        }
        self.count += 1;
        self.buffer.push(result);
        if self.buffer.len() >= CHUNK_SIZE {
            self.flush();
        }
        self.count < self.limit
    }

    fn flush_if_due(&mut self) {
        if !self.buffer.is_empty() && self.last_flush.elapsed() >= CHUNK_FLUSH_INTERVAL {
            self.flush();
        }
    }
}

/// An in-memory document (demo or test fixture) that has no vault path.
#[derive(Debug, Clone)]
pub struct InMemoryDoc {
    pub doc_id: DocId,
    pub title: String,
    pub content: String,
}

/// Which document should be prioritized as the active one during search.
#[derive(Debug, Clone)]
pub enum ActiveSearchDoc {
    /// A vault file whose live buffer is supplied here instead of being read from disk.
    Disk {
        relative: PathBuf,
        doc_id: Option<DocId>,
        content: String,
    },
    /// An in-memory document whose live buffer is supplied here.
    Memory {
        doc_id: DocId,
        content: String,
    },
    None,
}

/// A snapshot of everything the background worker needs for one search pass.
///
/// `files` holds relative paths ordered as they appear in the file tree; `in_memory_docs`
/// only holds documents without a disk path (opened vault files are represented in `files`
/// and their live edits via `active_doc`). No full vault content is stored here.
#[derive(Debug, Clone)]
pub struct SearchRequest {
    pub generation: u64,
    pub query: String,
    pub case_sensitive: bool,
    pub limit: usize,
    pub vault_root: PathBuf,
    pub files: Vec<PathBuf>,
    pub active_doc: ActiveSearchDoc,
    pub in_memory_docs: Vec<InMemoryDoc>,
}

/// Snapshot state shared by the UI thread to cancel stale background passes early.
#[derive(Debug, Clone)]
pub struct SearchCancel {
    generation: Arc<AtomicU64>,
}

impl SearchCancel {
    /// The initial generation matches request generation 1, so a default handle
    /// does not cancel the first search pass.
    pub fn new() -> Self {
        Self {
            generation: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn set(&self, generation: u64) {
        self.generation.store(generation, Ordering::Relaxed);
    }

    pub fn current(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    pub fn is_cancelled(&self, generation: u64) -> bool {
        self.current() != generation
    }

    /// Clone the handle for a worker thread without sharing mutable application state.
    pub fn handle(&self) -> Self {
        self.clone()
    }
}

impl Default for SearchCancel {
    fn default() -> Self {
        Self::new()
    }
}

/// Build a snippet around the first match on a line, preserving the original character positions.
fn snippet_for_line(line: &str, byte_start: usize, byte_end: usize, col: usize) -> SearchSnippet {
    let characters: Vec<char> = line.chars().collect();
    let matched_chars = line[byte_start..byte_end].chars().count().max(1);
    let matched_end = (col + matched_chars).min(characters.len());
    let from = col.saturating_sub(SNIPPET_BEFORE);
    let to = (matched_end + SNIPPET_AFTER).min(characters.len());
    SearchSnippet {
        prefix: characters[from..col.min(characters.len())].iter().collect(),
        matched: characters[col.min(characters.len())..matched_end]
            .iter()
            .collect(),
        suffix: characters[matched_end..to].iter().collect(),
        ellipsis_before: from > 0,
        ellipsis_after: to < characters.len(),
    }
}

/// Emit filename and content hits for one document, calling `on_line(line_index, line, offset)`
/// to obtain lines lazily. Stops as soon as `limit` hits are collected or cancellation is signalled.
fn search_document(
    request: &SearchRequest,
    cancel: &SearchCancel,
    doc_id: Option<DocId>,
    title: &str,
    path: &Path,
    hits: &mut impl HitSink,
    mut on_line: impl FnMut(usize) -> Option<(usize, String)>,
) -> bool {
    for (byte_start, byte_end) in find_matches(title, &request.query, request.case_sensitive) {
        let col = title[..byte_start].chars().count();
        if !hits.push(SearchResult {
            hit: SearchHit {
                doc_id,
                kind: SearchHitKind::Filename,
                byte_start,
                byte_end,
                line: 0,
                col,
            },
            title: title.to_owned(),
            path: path.to_path_buf(),
            snippet: SearchSnippet::default(),
        }) {
            return false;
        }
    }

    let mut line_index = 0usize;
    loop {
        if line_index.is_multiple_of(CANCEL_CHECK_LINES) {
            if cancel.is_cancelled(request.generation) {
                return false;
            }
            hits.flush_if_due();
        }
        let Some((line_start, line)) = on_line(line_index) else {
            break;
        };
        for (byte_start, byte_end) in find_matches(&line, &request.query, request.case_sensitive) {
            let col = line[..byte_start].chars().count();
            let snippet = snippet_for_line(&line, byte_start, byte_end, col);
            if !hits.push(SearchResult {
                hit: SearchHit {
                    doc_id,
                    kind: SearchHitKind::Content,
                    byte_start: line_start + byte_start,
                    byte_end: line_start + byte_end,
                    line: line_index,
                    col,
                },
                title: title.to_owned(),
                path: path.to_path_buf(),
                snippet,
            }) {
                return false;
            }
        }
        line_index += 1;
    }
    hits.flush_if_due();
    true
}

/// Search a string source line by line, using the same offsets as `str::lines()`.
fn search_in_memory(
    request: &SearchRequest,
    cancel: &SearchCancel,
    source: &str,
    doc_id: Option<DocId>,
    title: &str,
    path: &Path,
    hits: &mut impl HitSink,
) -> bool {
    // A query containing a newline can match across lines; use whole-text matching then.
    if request.query.contains('\n') {
        for (byte_start, byte_end) in find_matches(source, &request.query, request.case_sensitive) {
            let before = &source[..byte_start];
            let line = before.bytes().filter(|byte| *byte == b'\n').count();
            let line_start = before.rfind('\n').map(|index| index + 1).unwrap_or(0);
            let col = source[line_start..byte_start].chars().count();
            if !hits.push(SearchResult {
                hit: SearchHit {
                    doc_id,
                    kind: SearchHitKind::Content,
                    byte_start,
                    byte_end,
                    line,
                    col,
                },
                title: title.to_owned(),
                path: path.to_path_buf(),
                snippet: SearchSnippet::default(),
            }) {
                return false;
            }
        }
        hits.flush_if_due();
        return true;
    }

    let mut offset = 0usize;
    let mut iter = source.split_inclusive('\n');
    search_document(request, cancel, doc_id, title, path, hits, |_| {
        let raw = iter.next()?;
        let line = raw
            .strip_suffix('\n')
            .unwrap_or(raw)
            .strip_suffix('\r')
            .unwrap_or(raw);
        let result = (offset, line.to_owned());
        offset += raw.len();
        Some(result)
    })
}

/// Search a disk file line by line without loading the whole file into memory.
fn search_disk_file(
    request: &SearchRequest,
    cancel: &SearchCancel,
    relative: &Path,
    doc_id: Option<DocId>,
    hits: &mut impl HitSink,
) -> bool {
    let absolute = request.vault_root.join(relative);
    let Ok(metadata) = fs::metadata(&absolute) else {
        return true;
    };
    if !metadata.is_file() || metadata.len() > MAX_SEARCH_FILE_BYTES {
        return true;
    }
    let Ok(file) = File::open(&absolute) else {
        return true;
    };
    let mut reader = BufReader::new(file);
    let title = relative
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    // A query containing a newline can match across lines; read the bounded file once then.
    if request.query.contains('\n') {
        let mut content = String::new();
        if std::io::Read::read_to_string(&mut reader, &mut content).is_err() {
            return true;
        }
        return search_in_memory(request, cancel, &content, doc_id, &title, relative, hits);
    }

    let mut offset = 0usize;
    let mut bytes_read = 0u64;
    let mut last_cancel_check_bytes = 0u64;
    let mut buffer = Vec::new();
    search_document(request, cancel, doc_id, &title, relative, hits, |_| {
        if bytes_read >= MAX_SEARCH_FILE_BYTES {
            return None;
        }
        buffer.clear();
        let read = reader.read_until(b'\n', &mut buffer).ok()?;
        if read == 0 {
            return None;
        }
        bytes_read += read as u64;
        if bytes_read - last_cancel_check_bytes >= CANCEL_CHECK_BYTES {
            last_cancel_check_bytes = bytes_read;
            if cancel.is_cancelled(request.generation) {
                return None;
            }
        }
        let result = match std::str::from_utf8(&buffer) {
            Ok(raw) => {
                let line = raw
                    .strip_suffix('\n')
                    .unwrap_or(raw)
                    .strip_suffix('\r')
                    .unwrap_or(raw);
                (offset, line.to_owned())
            }
            // Skip non-UTF-8 lines (binary data) without ending the scan of this file.
            Err(_) => (offset, String::new()),
        };
        offset += read;
        Some(result)
    })
}

/// Run one streaming search pass, delivering hits in chunks as they are found in the same
/// order as `crate::search_docs` (active document first, then filename before content).
/// The callback is invoked incrementally while the scan is still running, and never with
/// an empty chunk; the final chunk is always delivered before this function returns.
pub fn search_stream_with(
    request: &SearchRequest,
    cancel: &SearchCancel,
    on_chunk: impl FnMut(Vec<SearchResult>),
) {
    let mut collector = ChunkCollector::new(request.limit, on_chunk);
    search_pass(request, cancel, &mut collector);
    collector.flush();
}

/// Run one streaming search pass, returning at most `request.limit` hits.
pub fn search_stream(request: &SearchRequest, cancel: &SearchCancel) -> Vec<SearchResult> {
    let mut hits = Vec::new();
    search_stream_with(request, cancel, |chunk| hits.extend(chunk));
    hits
}

fn search_pass(request: &SearchRequest, cancel: &SearchCancel, hits: &mut impl HitSink) {
    if request.query.is_empty() || request.limit == 0 || cancel.is_cancelled(request.generation) {
        return;
    }

    let mut in_memory: Vec<InMemoryDoc> = request.in_memory_docs.clone();
    let mut files: Vec<PathBuf> = request.files.clone();
    let mut active_relative: Option<PathBuf> = None;
    match &request.active_doc {
        ActiveSearchDoc::Disk {
            relative,
            doc_id,
            content,
        } => {
            files.retain(|path| path != relative);
            active_relative = Some(relative.clone());
            let title = relative
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !search_in_memory(request, cancel, content, *doc_id, &title, relative, hits) {
                return;
            }
        }
        ActiveSearchDoc::Memory { doc_id, content } => {
            let title = request
                .in_memory_docs
                .iter()
                .find(|doc| doc.doc_id == *doc_id)
                .map(|doc| doc.title.clone())
                .unwrap_or_default();
            in_memory.retain(|doc| doc.doc_id != *doc_id);
            in_memory.insert(
                0,
                InMemoryDoc {
                    doc_id: *doc_id,
                    title,
                    content: content.clone(),
                },
            );
        }
        ActiveSearchDoc::None => {}
    }

    for doc in &in_memory {
        if !search_in_memory(
            request,
            cancel,
            &doc.content,
            Some(doc.doc_id),
            &doc.title,
            Path::new(""),
            hits,
        ) {
            return;
        }
        hits.flush_if_due();
    }
    for relative in &files {
        if active_relative.as_deref() == Some(relative.as_path()) {
            continue;
        }
        if cancel.is_cancelled(request.generation) {
            return;
        }
        if !search_disk_file(request, cancel, relative, None, hits) {
            return;
        }
        hits.flush_if_due();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search_docs;
    use pl_core::mock::Doc;

    fn disk_request(root: &Path, query: &str, case_sensitive: bool) -> SearchRequest {
        SearchRequest {
            generation: 1,
            query: query.to_owned(),
            case_sensitive,
            limit: 200,
            vault_root: root.to_path_buf(),
            files: vec![PathBuf::from("a.md"), PathBuf::from("b.md")],
            active_doc: ActiveSearchDoc::None,
            in_memory_docs: Vec::new(),
        }
    }

    #[test]
    fn streaming_matches_in_memory_search_for_disk_files() {
        let root = std::env::temp_dir().join(format!("pl-search-stream-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("a.md"),
            "# Alpha\n\nReview the week\nİstanbul review\n",
        )
        .unwrap();
        fs::write(root.join("b.md"), "Second review notes\nREVIEW again\n").unwrap();

        let docs = vec![
            Doc {
                id: DocId(0),
                title: "a.md".to_owned(),
                content: fs::read_to_string(root.join("a.md")).unwrap(),
                path: None,
            },
            Doc {
                id: DocId(1),
                title: "b.md".to_owned(),
                content: fs::read_to_string(root.join("b.md")).unwrap(),
                path: None,
            },
        ];

        for query in ["review", "Review", "İSTANBUL", "week", "missing"] {
            for case_sensitive in [false, true] {
                let expected = search_docs(&docs, usize::MAX, "", query, case_sensitive, 200);
                let actual = search_stream(
                    &disk_request(&root, query, case_sensitive),
                    &SearchCancel::new(),
                );
                assert_eq!(
                    actual.len(),
                    expected.len(),
                    "count mismatch for {query} case_sensitive={case_sensitive}"
                );
                for (result, mut hit) in actual.iter().zip(expected.iter().copied()) {
                    // Disk files are not loaded into AppState::docs, so they carry no DocId.
                    hit.doc_id = None;
                    assert_eq!(&result.hit, &hit, "hit mismatch for {query}");
                    if hit.kind == SearchHitKind::Content {
                        assert!(!result.snippet.matched.is_empty());
                    }
                }
            }
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn streaming_active_override_and_in_memory_docs_preserve_order() {
        let root =
            std::env::temp_dir().join(format!("pl-search-stream-active-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.md"), "old review").unwrap();
        fs::write(root.join("b.md"), "other review").unwrap();

        let mut request = disk_request(&root, "review", false);
        request.active_doc = ActiveSearchDoc::Disk {
            relative: PathBuf::from("b.md"),
            doc_id: None,
            content: "live review".to_owned(),
        };
        request.in_memory_docs.push(InMemoryDoc {
            doc_id: DocId(0),
            title: "Memory".to_owned(),
            content: "memory review".to_owned(),
        });
        let results = search_stream(&request, &SearchCancel::new());
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].path, PathBuf::from("b.md"));
        assert_eq!(results[0].hit.byte_start, 5);
        assert_eq!(results[1].hit.doc_id, Some(DocId(0)));
        assert_eq!(results[2].path, PathBuf::from("a.md"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn streaming_stops_on_limit_and_cancellation() {
        let root =
            std::env::temp_dir().join(format!("pl-search-stream-limit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.md"), "needle\n".repeat(300)).unwrap();
        fs::write(root.join("b.md"), "needle\n".repeat(300)).unwrap();

        let mut request = disk_request(&root, "needle", false);
        request.limit = 5;
        assert_eq!(search_stream(&request, &SearchCancel::new()).len(), 5);

        let cancel = SearchCancel::new();
        cancel.set(2);
        assert!(search_stream(&request, &cancel).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn streaming_matches_cjk_and_multiline_queries() {
        let root =
            std::env::temp_dir().join(format!("pl-search-stream-cjk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.md"), "第一行 笔记内容\n第二行 Review\n").unwrap();

        let mut request = disk_request(&root, "笔记", false);
        let results = search_stream(&request, &SearchCancel::new());
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].hit.line, 0);
        assert_eq!(results[0].snippet.matched, "笔记");

        request.query = "内容\n第二行".to_owned();
        let results = search_stream(&request, &SearchCancel::new());
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].hit.byte_start, "第一行 笔记".len());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn streaming_delivers_incremental_chunks_without_losing_hits() {
        let root =
            std::env::temp_dir().join(format!("pl-search-stream-chunks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let mut files = Vec::new();
        for index in 0..60 {
            let relative = PathBuf::from(format!("doc-{index:03}.md"));
            fs::write(root.join(&relative), format!("review line {index}\n")).unwrap();
            files.push(relative);
        }
        let mut request = disk_request(&root, "review", false);
        request.files = files;

        let mut chunks: Vec<Vec<SearchResult>> = Vec::new();
        search_stream_with(&request, &SearchCancel::new(), |chunk| {
            assert!(!chunk.is_empty());
            chunks.push(chunk);
        });
        let total: usize = chunks.iter().map(Vec::len).sum();
        assert_eq!(total, 60);
        assert!(chunks.len() > 1, "results should arrive in multiple chunks");
        assert_eq!(chunks[0].len(), CHUNK_SIZE);
        assert_eq!(chunks[0][0].path, PathBuf::from("doc-000.md"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn collector_flushes_rare_matches_after_flush_interval() {
        let received = std::cell::RefCell::new(Vec::new());
        let mut collector = ChunkCollector::new(200, |chunk| received.borrow_mut().extend(chunk));
        let result = SearchResult {
            hit: SearchHit {
                doc_id: None,
                kind: SearchHitKind::Content,
                byte_start: 0,
                byte_end: 6,
                line: 0,
                col: 0,
            },
            title: "a.md".to_owned(),
            path: PathBuf::from("a.md"),
            snippet: SearchSnippet::default(),
        };
        assert!(collector.push(result));
        assert!(received.borrow().is_empty());
        std::thread::sleep(CHUNK_FLUSH_INTERVAL + Duration::from_millis(10));
        collector.flush_if_due();
        assert_eq!(received.borrow().len(), 1);
    }

    #[test]
    fn streaming_skips_files_above_size_limit() {
        let root =
            std::env::temp_dir().join(format!("pl-search-stream-size-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let file = File::create(root.join("a.md")).unwrap();
        file.set_len(MAX_SEARCH_FILE_BYTES + 1).unwrap();
        assert!(fs::metadata(root.join("a.md")).unwrap().len() > MAX_SEARCH_FILE_BYTES);
        assert!(
            search_stream(&disk_request(&root, "review", false), &SearchCancel::new()).is_empty()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn streaming_continues_after_invalid_utf8_lines_in_the_same_file() {
        let root =
            std::env::temp_dir().join(format!("pl-search-stream-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let mut content = vec![0xff, 0xfe, b'\n'];
        content.extend_from_slice(b"first review\n");
        content.extend_from_slice(&[0xff, b'\n']);
        content.extend_from_slice(b"second review\n");
        fs::write(root.join("a.md"), content).unwrap();

        let results = search_stream(&disk_request(&root, "review", false), &SearchCancel::new());
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].hit.line, 1);
        assert_eq!(results[0].hit.byte_start, 9);
        assert_eq!(results[1].hit.line, 3);
        assert_eq!(results[1].snippet.matched, "review");
        let _ = fs::remove_dir_all(&root);
    }
}
