//! Slash-command menu: block catalog, query filtering, and popup state.
//!
//! Typing `/` at the beginning of a WYSIWYG line opens a Notion-style block picker.
//! The characters typed after `/` filter the catalog; selecting an item replaces the
//! slash query with the corresponding Markdown block prefix.

/// Section grouping shown in the slash menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlashSection {
    Basic,
    Advanced,
}

/// Block kinds insertable from the slash menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlashBlockKind {
    Text,
    Heading1,
    Heading2,
    Heading3,
    BulletedList,
    NumberedList,
    ToDo,
    Quote,
    Code,
    Divider,
    Table,
}

/// Icon-badge family, which determines the badge tint and glyph style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlashBadge {
    /// Accent-tinted typographic badge (`Aa`, `H1`, ...).
    Text,
    /// Green-tinted list/task icon.
    List,
    /// Warm-tinted advanced block icon.
    Advanced,
}

/// One entry in the slash-command catalog.
#[derive(Debug, Clone, Copy)]
pub struct SlashItem {
    pub kind: SlashBlockKind,
    pub section: SlashSection,
    /// English label; translated at draw time through `pl_i18n`.
    pub label: &'static str,
    /// English description; translated at draw time through `pl_i18n`.
    pub description: &'static str,
    /// Typographic badge text for `SlashBadge::Text` items.
    pub badge: &'static str,
    /// Search aliases, matched case-insensitively against the query.
    pub keywords: &'static [&'static str],
}

/// Catalog in display order: basic blocks first, then advanced blocks.
pub const SLASH_ITEMS: &[SlashItem] = &[
    SlashItem {
        kind: SlashBlockKind::Text,
        section: SlashSection::Basic,
        label: "Text",
        description: "Plain paragraph",
        badge: "Aa",
        keywords: &["text", "paragraph", "p", "plain"],
    },
    SlashItem {
        kind: SlashBlockKind::Heading1,
        section: SlashSection::Basic,
        label: "Heading 1",
        description: "Large section heading",
        badge: "H1",
        keywords: &["h1", "heading 1", "heading1", "title", "large"],
    },
    SlashItem {
        kind: SlashBlockKind::Heading2,
        section: SlashSection::Basic,
        label: "Heading 2",
        description: "Medium section heading",
        badge: "H2",
        keywords: &["h2", "heading 2", "heading2", "medium"],
    },
    SlashItem {
        kind: SlashBlockKind::Heading3,
        section: SlashSection::Basic,
        label: "Heading 3",
        description: "Small section heading",
        badge: "H3",
        keywords: &["h3", "heading 3", "heading3", "small"],
    },
    SlashItem {
        kind: SlashBlockKind::BulletedList,
        section: SlashSection::Basic,
        label: "Bulleted list",
        description: "Simple bulleted list",
        badge: "",
        keywords: &["bullet", "bulleted", "list", "unordered", "ul"],
    },
    SlashItem {
        kind: SlashBlockKind::NumberedList,
        section: SlashSection::Basic,
        label: "Numbered list",
        description: "Ordered list with numbers",
        badge: "",
        keywords: &["number", "numbered", "ordered", "list", "ol"],
    },
    SlashItem {
        kind: SlashBlockKind::ToDo,
        section: SlashSection::Basic,
        label: "To-do",
        description: "Task with a checkbox",
        badge: "",
        keywords: &["todo", "to-do", "task", "checkbox", "check"],
    },
    SlashItem {
        kind: SlashBlockKind::Quote,
        section: SlashSection::Advanced,
        label: "Quote",
        description: "Capture a quotation",
        badge: "",
        keywords: &["quote", "blockquote", "citation"],
    },
    SlashItem {
        kind: SlashBlockKind::Code,
        section: SlashSection::Advanced,
        label: "Code",
        description: "Code with syntax highlighting",
        badge: "",
        keywords: &["code", "snippet", "fence", "programming"],
    },
    SlashItem {
        kind: SlashBlockKind::Divider,
        section: SlashSection::Advanced,
        label: "Divider",
        description: "Visually separate sections",
        badge: "",
        keywords: &["divider", "separator", "rule", "hr", "line"],
    },
    SlashItem {
        kind: SlashBlockKind::Table,
        section: SlashSection::Advanced,
        label: "Table",
        description: "Organize data in rows and columns",
        badge: "",
        keywords: &["table", "grid", "columns"],
    },
];

/// Byte length of a leading Markdown block marker (heading, list, task, or quote)
/// on a line, including indentation; returns 0 for an ordinary paragraph line.
pub fn block_marker_len(line: &str) -> usize {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    let marker = if trimmed.starts_with("- [ ] ")
        || trimmed.starts_with("- [x] ")
        || trimmed.starts_with("- [X] ")
        || trimmed.starts_with("* [ ] ")
        || trimmed.starts_with("* [x] ")
        || trimmed.starts_with("* [X] ")
        || trimmed.starts_with("+ [ ] ")
        || trimmed.starts_with("+ [x] ")
        || trimmed.starts_with("+ [X] ")
    {
        6
    } else if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        2
    } else if trimmed.starts_with('>') {
        let mut len = 0;
        let mut rest = trimmed;
        while let Some(after_quote) = rest.strip_prefix('>') {
            len += 1;
            rest = after_quote;
            if let Some(after_space) = rest.strip_prefix(' ') {
                len += 1;
                rest = after_space;
            } else if let Some(after_tab) = rest.strip_prefix('\t') {
                len += 1;
                rest = after_tab;
            }
        }
        len
    } else {
        let digits = trimmed
            .chars()
            .take_while(|character| character.is_ascii_digit())
            .count();
        if digits > 0
            && trimmed
                .get(digits..)
                .is_some_and(|rest| rest.starts_with(". "))
        {
            digits + 2
        } else if trimmed.starts_with("# ") {
            2
        } else if trimmed.starts_with("## ") {
            3
        } else if trimmed.starts_with("### ") {
            4
        } else {
            0
        }
    };
    if trimmed.len() >= marker {
        indent + marker
    } else {
        0
    }
}

/// Whether text before a `/` on its line is only indentation or a block marker,
/// so the slash is effectively at the start of the block's content.
pub fn is_slash_trigger_prefix(prefix: &str) -> bool {
    let marker_len = block_marker_len(prefix);
    prefix
        .get(marker_len..)
        .is_some_and(|rest| rest.chars().all(char::is_whitespace))
}

/// Icon badge family of an item.
pub fn slash_badge(kind: SlashBlockKind) -> SlashBadge {
    match kind {
        SlashBlockKind::Text
        | SlashBlockKind::Heading1
        | SlashBlockKind::Heading2
        | SlashBlockKind::Heading3 => SlashBadge::Text,
        SlashBlockKind::BulletedList | SlashBlockKind::NumberedList | SlashBlockKind::ToDo => {
            SlashBadge::List
        }
        SlashBlockKind::Quote
        | SlashBlockKind::Code
        | SlashBlockKind::Divider
        | SlashBlockKind::Table => SlashBadge::Advanced,
    }
}

/// Indices into `SLASH_ITEMS` whose label, description, or keywords match `query`.
///
/// An empty query returns the full catalog. Matching is case-insensitive and checks
/// prefixes first so `/h1` ranks Heading 1 above unrelated matches.
pub fn filter_slash_items(query: &str) -> Vec<usize> {
    let query = query.trim().to_ascii_lowercase();
    if query.is_empty() {
        return (0..SLASH_ITEMS.len()).collect();
    }
    let mut items: Vec<usize> = SLASH_ITEMS
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            item.label.to_ascii_lowercase().contains(&query)
                || item.description.to_ascii_lowercase().contains(&query)
                || item.keywords.iter().any(|keyword| keyword.contains(&query))
        })
        .map(|(index, _)| index)
        .collect();
    items.sort_by_key(|&index| {
        let item = &SLASH_ITEMS[index];
        let prefix = item
            .keywords
            .iter()
            .any(|keyword| keyword.starts_with(&query));
        if prefix {
            0
        } else {
            1
        }
    });
    items
}

/// Markdown prefix to insert for a block kind, together with the caret offset relative
/// to the start of the inserted prefix.
pub fn slash_insert(kind: SlashBlockKind) -> (String, usize) {
    match kind {
        SlashBlockKind::Text => (String::new(), 0),
        SlashBlockKind::Heading1 => ("# ".to_owned(), 2),
        SlashBlockKind::Heading2 => ("## ".to_owned(), 3),
        SlashBlockKind::Heading3 => ("### ".to_owned(), 4),
        SlashBlockKind::BulletedList => ("- ".to_owned(), 2),
        SlashBlockKind::NumberedList => ("1. ".to_owned(), 3),
        SlashBlockKind::ToDo => ("- [ ] ".to_owned(), 6),
        SlashBlockKind::Quote => ("> ".to_owned(), 2),
        SlashBlockKind::Code => ("```\n\n```".to_owned(), 4),
        SlashBlockKind::Divider => ("---\n".to_owned(), 4),
        SlashBlockKind::Table => {
            let prefix = "| Column 1 | Column 2 |\n| --- | --- |\n|  |  |\n";
            (prefix.to_owned(), 2)
        }
    }
}

/// State of the slash-command popup while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlashMenuState {
    /// Source byte offset of the triggering `/`.
    pub slash_offset: usize,
    /// Characters typed after `/`, used to filter the catalog.
    pub query: String,
    /// Highlighted index into `filter_slash_items(&query)`.
    pub selected: usize,
    /// Scroll offset in logical pixels of the item list.
    pub scroll_y: i32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_lists_full_catalog_in_order() {
        let items = filter_slash_items("");
        assert_eq!(items.len(), SLASH_ITEMS.len());
        assert_eq!(items[0], 0);
        assert_eq!(items[1], 1);
    }

    #[test]
    fn query_filters_by_label_and_keywords() {
        assert_eq!(filter_slash_items("h2"), vec![2]);
        assert_eq!(filter_slash_items("heading"), vec![1, 2, 3]);
        assert_eq!(filter_slash_items("todo"), vec![6]);
        assert_eq!(filter_slash_items("checkbox"), vec![6]);
        assert_eq!(filter_slash_items("code"), vec![8]);
        assert!(filter_slash_items("zzzz").is_empty());
    }

    #[test]
    fn slash_trigger_prefix_accepts_line_start_and_block_markers() {
        for prefix in ["", "  ", "- ", "- [ ] ", "1. ", "> ", "## ", "  * [x] "] {
            assert!(is_slash_trigger_prefix(prefix), "prefix: {prefix}");
        }
        for prefix in ["hello", "- task ", "## Title"] {
            assert!(!is_slash_trigger_prefix(prefix), "prefix: {prefix}");
        }
    }

    #[test]
    fn insert_prefixes_match_markdown_blocks() {
        assert_eq!(slash_insert(SlashBlockKind::Heading1), ("# ".to_owned(), 2));
        assert_eq!(slash_insert(SlashBlockKind::ToDo), ("- [ ] ".to_owned(), 6));
        let (code, caret) = slash_insert(SlashBlockKind::Code);
        assert_eq!(code, "```\n\n```");
        assert_eq!(&code[..caret], "```\n");
    }
}
