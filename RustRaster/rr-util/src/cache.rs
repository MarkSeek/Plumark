//! Cross-frame cache invalidated by version keys.

use std::collections::HashMap;
use std::hash::Hash;

/// Cache container keyed by `K` and controlled by a `u64` version.
///
/// On a version mismatch `get` returns `None`; the caller should recompute and `insert`.
#[derive(Debug)]
pub struct VersionedCache<K, V>
where
    K: Eq + Hash,
{
    entries: HashMap<K, (u64, V)>,
}

impl<K, V> Default for VersionedCache<K, V>
where
    K: Eq + Hash,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V> VersionedCache<K, V>
where
    K: Eq + Hash,
{
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn get(&self, key: &K, version: u64) -> Option<&V> {
        match self.entries.get(key) {
            Some((cached_version, value)) if *cached_version == version => Some(value),
            _ => None,
        }
    }

    pub fn insert(&mut self, key: K, version: u64, value: V) {
        self.entries.insert(key, (version, value));
    }

    /// Remove all entries older than the given version to prevent unbounded cache growth.
    pub fn retain_versions_from(&mut self, min_version: u64) {
        self.entries
            .retain(|_, (version, _)| *version >= min_version);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::VersionedCache;

    #[test]
    fn version_mismatch_invalidates_entry() {
        let mut cache = VersionedCache::<u64, &str>::new();
        cache.insert(1, 10, "text");
        assert_eq!(cache.get(&1, 10), Some(&"text"));
        assert_eq!(cache.get(&1, 11), None);
    }
}
