//! Caches Markdown parse results by document version.

use std::cell::RefCell;

use crate::model::RenderDoc;
use crate::parser::parse;

#[derive(Debug)]
struct CacheEntry {
    doc_index: usize,
    version: u64,
    doc: RenderDoc,
}

/// A cache of parse results, reusable by version within the read-only `App::draw`.
#[derive(Debug, Default)]
pub struct MarkdownCache {
    entry: RefCell<Option<CacheEntry>>,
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
        let mut entry = self.entry.borrow_mut();
        let needs_parse = match entry.as_ref() {
            Some(cached) => cached.doc_index != doc_index || cached.version != version,
            None => true,
        };
        if needs_parse {
            *entry = Some(CacheEntry {
                doc_index,
                version,
                doc: parse(source),
            });
        }
        let cached = entry.as_ref().expect("cache entry initialized");
        f(&cached.doc)
    }

    /// Returns a clone of the current parse result, for use during event handling.
    pub fn doc(&self, doc_index: usize, version: u64, source: &str) -> RenderDoc {
        self.with_doc(doc_index, version, source, Clone::clone)
    }

    /// Clears the cache; call when the model becomes invalid for reasons other than
    /// changes to the document content.
    pub fn clear(&self) {
        *self.entry.borrow_mut() = None;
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
}
