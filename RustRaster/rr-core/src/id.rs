//! Stable IDs and cache version keys.

/// Widget identity, allocated by `rr-util::IdAllocator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WidgetId(pub u64);

impl WidgetId {
    pub const INVALID: Self = Self(0);

    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub fn is_valid(self) -> bool {
        self.0 != Self::INVALID.0
    }
}

/// Font identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontId(pub u64);

impl FontId {
    pub fn new(value: u64) -> Self {
        Self(value)
    }
}

/// Cache content version key: a content hash and version number together determine cache validity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct VersionKey {
    pub content: u64,
    pub version: u64,
}

impl VersionKey {
    pub const fn new(content: u64, version: u64) -> Self {
        Self { content, version }
    }

    pub fn bump(self) -> Self {
        Self::new(self.content, self.version.wrapping_add(1))
    }
}
