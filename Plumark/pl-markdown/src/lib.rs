//! pl-markdown — pulldown-cmark block AST and incremental per-block re-parsing
//!
//! Currently implements CommonMark parsing, source-offset mapping, and version-based caching.

pub mod cache;
pub mod html;
pub mod incremental;
pub mod lines;
pub mod model;
pub mod offset;
pub mod parser;

pub use cache::MarkdownCache;
pub use html::{inline_tag, InlineTag};
pub use incremental::{
    block_local_safe, incremental_safe, localized_edit_boundaries, LocalizedEdit,
};
pub use lines::{BlankLine, DocumentLines};
pub use model::{
    apply_heading_style, heading_weight, BlockContent, BlockKind, Footnote,
    FootnoteDefinitionMarker, FootnoteRole, HtmlColor, InlineSpan, RenderBlock, RenderDoc,
    SpanStyle,
};
pub use parser::{has_link_at, link_at, parse};
