//! Caches Markdown parse results by document version.

use std::{cell::RefCell, rc::Rc};

use crate::incremental::{incremental_parse, incremental_parse_owned};
use crate::model::RenderDoc;
use crate::parser::parse;

/// Number of parsed documents kept at once, covering the active note plus journals and chat replies.
const MARKDOWN_CACHE_LIMIT: usize = 12;

#[derive(Debug)]
struct CacheEntry {
    doc_index: usize,
    version: u64,
    /// Source text of this parse, retained as the base for incremental re-parsing.
    source: String,
    doc: Rc<RenderDoc>,
}

/// A cache of parse results, reusable by version within the read-only `App::draw`.
///
/// Entries are kept in least-recently-used order so switching tabs or rendering chat
/// messages does not evict the parse result of the currently edited document.
#[derive(Debug, Default)]
pub struct MarkdownCache {
    entries: RefCell<Vec<CacheEntry>>,
}

impl MarkdownCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Gets the parse result for a version; re-parses when the version changes.
    pub fn with_doc<R>(
        &self,
        doc_index: usize,
        version: u64,
        source: &str,
        f: impl FnOnce(&RenderDoc) -> R,
    ) -> R {
        let doc = self.get_or_parse(doc_index, version, source);
        f(&doc)
    }

    /// Returns a clone of the current parse result, for use during event handling.
    pub fn doc(&self, doc_index: usize, version: u64, source: &str) -> RenderDoc {
        (*self.get_or_parse(doc_index, version, source)).clone()
    }

    /// Returns the shared parse result, avoiding a deep clone of the render model.
    pub fn shared_doc(&self, doc_index: usize, version: u64, source: &str) -> Rc<RenderDoc> {
        self.get_or_parse(doc_index, version, source)
    }

    fn get_or_parse(&self, doc_index: usize, version: u64, source: &str) -> Rc<RenderDoc> {
        if let Some(doc) = self.lookup(doc_index, version) {
            return doc;
        }
        // Take ownership of the previous parse when no layout still shares it, so
        // localized edits can rebase suffix blocks in place without cloning them.
        let base = {
            let mut entries = self.entries.borrow_mut();
            entries
                .iter()
                .rposition(|entry| entry.doc_index == doc_index)
                .map(|index| entries.remove(index))
        };
        let parsed = Rc::new(match base {
            Some(entry) => match Rc::try_unwrap(entry.doc) {
                Ok(owned) => incremental_parse_owned(&entry.source, owned, source),
                Err(shared) => incremental_parse(&entry.source, &shared, source)
                    .unwrap_or_else(|| parse(source)),
            },
            None => parse(source),
        });
        self.store(CacheEntry {
            doc_index,
            version,
            source: source.to_owned(),
            doc: Rc::clone(&parsed),
        });
        parsed
    }

    /// Clears the cache; call when the model becomes invalid for reasons other than
    /// changes to the document content.
    pub fn clear(&self) {
        self.entries.borrow_mut().clear();
    }

    fn lookup(&self, doc_index: usize, version: u64) -> Option<Rc<RenderDoc>> {
        let mut entries = self.entries.borrow_mut();
        let index = entries
            .iter()
            .position(|entry| entry.doc_index == doc_index && entry.version == version)?;
        let entry = entries.remove(index);
        let doc = Rc::clone(&entry.doc);
        entries.push(entry);
        Some(doc)
    }

    fn store(&self, entry: CacheEntry) {
        let mut entries = self.entries.borrow_mut();
        if let Some(index) = entries.iter().position(|cached| {
            cached.doc_index == entry.doc_index && cached.version == entry.version
        }) {
            entries.remove(index);
        }
        entries.push(entry);
        while entries.len() > MARKDOWN_CACHE_LIMIT {
            entries.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuses_parse_result_for_same_version() {
        let cache = MarkdownCache::new();
        let first = cache.doc(0, 1, "# One");
        let second = cache.doc(0, 1, "# One");
        assert_eq!(first.blocks.len(), second.blocks.len());

        let changed = cache.doc(0, 2, "# One\n\nTwo");
        assert_eq!(changed.blocks.len(), 2);
    }

    #[test]
    fn incremental_reparse_matches_full_parse_after_edit() {
        let cache = MarkdownCache::new();
        let before = "# Title\n\nFirst **bold** paragraph.\n\nSecond paragraph.\n\n# End\n\nFinal paragraph.\n";
        let after = before.replace("First **bold**", "Updated *italic*");
        let baseline = parse(&after);
        cache.with_doc(7, 1, before, |_| {});
        cache.with_doc(7, 2, &after, |doc| {
            assert_eq!(doc.blocks.len(), baseline.blocks.len());
            for (actual, expected) in doc.blocks.iter().zip(baseline.blocks.iter()) {
                assert_eq!(actual.source, expected.source);
                assert_eq!(actual.kind, expected.kind);
            }
        });
    }

    #[test]
    fn keeps_multiple_documents_and_evicts_oldest() {
        let cache = MarkdownCache::new();
        for index in 0..MARKDOWN_CACHE_LIMIT {
            cache.with_doc(index, 1, &format!("# Document {index}"), |_| {});
        }
        assert_eq!(cache.entries.borrow().len(), MARKDOWN_CACHE_LIMIT);
        cache.with_doc(0, 1, "# Different content", |doc| {
            assert_eq!(doc.blocks.len(), 1);
        });
        cache.with_doc(MARKDOWN_CACHE_LIMIT, 1, "# Extra", |_| {});
        assert_eq!(cache.entries.borrow().len(), MARKDOWN_CACHE_LIMIT);
        assert_eq!(cache.entries.borrow()[0].doc_index, 2);
    }
}
