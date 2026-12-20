//! rr-util — General utilities: cross-frame cache containers, object pools, ID allocation, and logging macros
//!
//! See plumark.md's layering plan for responsibilities.

pub mod cache;
pub mod id_allocator;

pub use cache::VersionedCache;
pub use id_allocator::IdAllocator;
