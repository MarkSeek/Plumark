//! pl-search — Full-text search, in-document find/replace, and result highlighting
//!
//! This crate handles only plain-text matching: it searches both document filenames and
//! bodies, returning hits as byte offsets into the original text.
//! Query input, result lists, and navigation are handled by `pl-core` / `pl-ui` / `pl-app`.

use pl_core::{mock::Doc, SearchHit, SearchHitKind};

pub mod stream;
pub use stream::{
    search_stream, search_stream_with, ActiveSearchDoc, InMemoryDoc, SearchCancel, SearchRequest,
};

/// Folds the original text to lowercase while recording, for each folded byte, the
/// corresponding character range in the original.
///
/// Unicode case folding can change byte length (for example `İ` → `i` + combining dot),
/// so offsets obtained by calling `find` on the folded string cannot be used directly as
/// a `TextSelection` in the original. A bidirectional mapping is kept here to restore hit
/// ranges to UTF-8 character boundaries in the original text.
fn fold_with_map(source: &str) -> (String, Vec<usize>, Vec<usize>) {
    let mut folded = String::with_capacity(source.len());
    let mut starts = Vec::with_capacity(source.len());
    let mut ends = Vec::with_capacity(source.len());
    for (offset, character) in source.char_indices() {
        let char_end = offset + character.len_utf8();
        for lowered in character.to_lowercase() {
            let mut buffer = [0u8; 4];
            for _ in lowered.encode_utf8(&mut buffer).as_bytes() {
                starts.push(offset);
                ends.push(char_end);
            }
            folded.push(lowered);
        }
    }
    (folded, starts, ends)
}

/// Finds all matches in a piece of text, returning byte ranges in the original text.
pub(crate) fn find_matches(source: &str, query: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    if case_sensitive {
        return source
            .match_indices(query)
            .map(|(start, _)| (start, start + query.len()))
            .collect();
    }
    // ASCII case folding preserves byte offsets one-to-one, so it avoids building the
    // per-byte offset map used for Unicode case folding.
    if source.is_ascii() && query.is_ascii() {
        let needle = query.to_ascii_lowercase();
        return source
            .to_ascii_lowercase()
            .match_indices(&needle)
            .map(|(start, _)| (start, start + needle.len()))
            .collect();
    }
    let needle = query.to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let (folded, starts, ends) = fold_with_map(source);
    folded
        .match_indices(&needle)
        .filter_map(|(index, _)| {
            let last = index + needle.len();
            if last == 0 || last > ends.len() {
                None
            } else {
                Some((starts[index], ends[last - 1]))
            }
        })
        .collect()
}

/// The line number and character column of a byte offset, both zero-based.
fn line_col(source: &str, offset: usize) -> (usize, usize) {
    let before = &source[..offset];
    let line = before.bytes().filter(|byte| *byte == b'\n').count();
    let line_start = before.rfind('\n').map(|index| index + 1).unwrap_or(0);
    let col = source[line_start..offset].chars().count();
    (line, col)
}

/// Searches all documents for a keyword, matching both filenames and bodies.
///
/// The content being edited in the active document exists only in `active_source`
/// (`AppState::source_text()`); `docs[active_doc_key].content` may be stale, so the
/// former is used explicitly for the active document.
/// Hits in the active document come first; within a document, filename hits take priority
/// over content hits to make locating by filename easier.
pub fn search_docs(
    docs: &[Doc],
    active_doc_key: usize,
    active_source: &str,
    query: &str,
    case_sensitive: bool,
    limit: usize,
) -> Vec<SearchHit> {
    if query.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut order: Vec<usize> = (0..docs.len()).collect();
    if active_doc_key < docs.len() {
        order.retain(|index| *index != active_doc_key);
        order.insert(0, active_doc_key);
    }
    let mut hits = Vec::new();
    for doc_index in order {
        let doc = &docs[doc_index];
        let source: &str = if doc_index == active_doc_key {
            active_source
        } else {
            &doc.content
        };

        for (byte_start, byte_end) in find_matches(&doc.title, query, case_sensitive) {
            let (_, col) = line_col(&doc.title, byte_start);
            hits.push(SearchHit {
                doc_id: Some(doc.id),
                kind: SearchHitKind::Filename,
                byte_start,
                byte_end,
                line: 0,
                col,
            });
            if hits.len() >= limit {
                return hits;
            }
        }

        for (byte_start, byte_end) in find_matches(source, query, case_sensitive) {
            let (line, col) = line_col(source, byte_start);
            hits.push(SearchHit {
                doc_id: Some(doc.id),
                kind: SearchHitKind::Content,
                byte_start,
                byte_end,
                line,
                col,
            });
            if hits.len() >= limit {
                return hits;
            }
        }
    }
    hits
}

/// Finds a keyword in a single piece of text, returning byte ranges in the original;
/// reused by the Agent knowledge base for scoring.
pub fn search_text(source: &str, query: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
    find_matches(source, query, case_sensitive)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs() -> Vec<Doc> {
        vec![
            Doc {
                id: pl_core::DocId(0),
                title: "Alpha".to_owned(),
                content: "Review the week\nnotes".to_owned(),
                path: None,
            },
            Doc {
                id: pl_core::DocId(1),
                title: "Beta".to_owned(),
                content: "A short review of notes.".to_owned(),
                path: None,
            },
        ]
    }

    #[test]
    fn case_insensitive_search_puts_active_doc_first() {
        let docs = docs();
        let hits = search_docs(&docs, 1, "A short review of notes.", "REVIEW", false, 100);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].doc_id, Some(pl_core::DocId(1)));
        assert_eq!(hits[0].byte_start, 8);
        assert_eq!(hits[0].line, 0);
        assert_eq!(hits[1].doc_id, Some(pl_core::DocId(0)));
    }

    #[test]
    fn case_sensitive_search_respects_toggle() {
        let docs = docs();
        let hits = search_docs(&docs, 0, "Review the week\nnotes", "Review", true, 100);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].doc_id, Some(pl_core::DocId(0)));
        let lowercase = search_docs(&docs, 0, "Review the week\nnotes", "review", true, 100);
        assert_eq!(lowercase.len(), 1);
        assert_eq!(lowercase[0].doc_id, Some(pl_core::DocId(1)));
        assert_eq!(lowercase[0].byte_start, 8);
    }

    #[test]
    fn empty_query_returns_no_hits() {
        assert!(search_docs(&docs(), 0, "", "", false, 100).is_empty());
    }

    #[test]
    fn filename_matches_are_returned_with_title_byte_offsets() {
        let docs = docs();
        let hits = search_docs(&docs, 0, "", "Alpha", false, 100);
        let filename_hit = hits
            .iter()
            .find(|hit| hit.kind == SearchHitKind::Filename)
            .expect("title should match");
        assert_eq!(filename_hit.doc_id, Some(pl_core::DocId(0)));
        assert_eq!((filename_hit.byte_start, filename_hit.byte_end), (0, 5));
        assert_eq!(filename_hit.line, 0);
        assert_eq!(filename_hit.col, 0);
    }

    #[test]
    fn filename_search_respects_case_sensitivity() {
        let docs = docs();
        let folded = search_docs(&docs, 0, "", "ALPHA", false, 100);
        assert!(folded.iter().any(|hit| hit.kind == SearchHitKind::Filename));
        let strict = search_docs(&docs, 0, "", "ALPHA", true, 100);
        assert!(strict.iter().all(|hit| hit.kind != SearchHitKind::Filename));
    }

    #[test]
    fn unicode_case_folding_maps_back_to_char_boundaries() {
        let source = "İstanbul café";
        let (folded, starts, ends) = fold_with_map(source);
        assert_eq!(folded.len(), starts.len());
        assert_eq!(folded.len(), ends.len());
        let hits = find_matches(source, "i", false);
        assert_eq!(hits, vec![(0, 2)]);
        assert_eq!(&source[hits[0].0..hits[0].1], "İ");
    }

    #[test]
    fn limit_caps_result_count() {
        let docs = vec![Doc {
            id: pl_core::DocId(2),
            title: "Repeat".to_owned(),
            content: "note note note note".to_owned(),
            path: None,
        }];
        let hits = search_docs(&docs, 0, "note note note note", "note", false, 2);
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn ascii_case_folding_matches_unicode_path_offsets() {
        let source = "Review the REVIEW\nİstanbul café";
        assert_eq!(
            find_matches(source, "review", false),
            find_matches(source, "REVIEW", false)
        );
        assert_eq!(
            find_matches("Review REVIEW", "review", false),
            vec![(0, 6), (7, 13)]
        );
        assert_eq!(find_matches("İstanbul café", "CAFÉ", false), vec![(10, 15)]);
    }

    #[test]
    fn finds_multiple_matches_on_different_lines() {
        let source = "first note\nsecond note";
        let hits = find_matches(source, "note", false);
        assert_eq!(hits.len(), 2);
        assert_eq!(line_col(source, hits[1].0), (1, 7));
    }

    #[test]
    fn filename_matches_are_returned_before_content_matches() {
        let docs = vec![
            Doc {
                id: pl_core::DocId(3),
                title: "Review notes".to_owned(),
                content: "nothing here".to_owned(),
                path: None,
            },
            Doc {
                id: pl_core::DocId(4),
                title: "Alpha".to_owned(),
                content: "a review in the body".to_owned(),
                path: None,
            },
        ];
        let hits = search_docs(&docs, 0, "nothing here", "review", false, 100);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].doc_id, Some(docs[0].id));
        assert_eq!(hits[0].kind, SearchHitKind::Filename);
        assert_eq!(
            &"Review notes"[hits[0].byte_start..hits[0].byte_end],
            "Review"
        );
        assert_eq!(hits[1].doc_id, Some(docs[1].id));
        assert_eq!(hits[1].kind, SearchHitKind::Content);
    }

    #[test]
    fn filename_search_honors_case_sensitivity() {
        let docs = vec![Doc {
            id: pl_core::DocId(5),
            title: "Meeting Notes".to_owned(),
            content: String::new(),
            path: None,
        }];
        assert_eq!(search_docs(&docs, 0, "", "notes", false, 100).len(), 1);
        assert!(search_docs(&docs, 0, "", "notes", true, 100).is_empty());
        assert_eq!(search_docs(&docs, 0, "", "Notes", true, 100).len(), 1);
    }
}
