//! pl-emoji — emoji data and picker
//!
//! Provides a shortcode table for common emojis, search, and a plain-text transform that
//! expands `:shortcode:` sequences in Markdown text into Unicode emojis. The expansion
//! preserves source byte ranges so the preview layout can map displayed characters back
//! to the original Markdown.

use std::ops::Range;

/// An emoji entry: the shortcode excludes the surrounding colons, and `keywords` are used
/// for picker search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Emoji {
    pub shortcode: &'static str,
    pub glyph: &'static str,
    pub keywords: &'static [&'static str],
}

impl Emoji {
    /// The full shortcode ready to insert into source text, for example `:smile:`.
    pub fn code(self) -> String {
        format!(":{}:", self.shortcode)
    }
}

/// Table of common emojis. Each glyph is a single Unicode scalar to prevent the current
/// per-character shaping pipeline from splitting apart ZWJ or variation-selector sequences.
pub const EMOJIS: &[Emoji] = &[
    Emoji {
        shortcode: "grinning",
        glyph: "😀",
        keywords: &["grin", "happy", "laugh"],
    },
    Emoji {
        shortcode: "smile",
        glyph: "😄",
        keywords: &["happy", "joy", "smile"],
    },
    Emoji {
        shortcode: "smiley",
        glyph: "😃",
        keywords: &["happy", "big", "smiley"],
    },
    Emoji {
        shortcode: "joy",
        glyph: "😂",
        keywords: &["laugh", "tears", "joy"],
    },
    Emoji {
        shortcode: "rofl",
        glyph: "🤣",
        keywords: &["laugh", "lol", "rofl"],
    },
    Emoji {
        shortcode: "wink",
        glyph: "😉",
        keywords: &["eye", "flirt", "wink"],
    },
    Emoji {
        shortcode: "blush",
        glyph: "😊",
        keywords: &["shy", "happy"],
    },
    Emoji {
        shortcode: "heart_eyes",
        glyph: "😍",
        keywords: &["love", "heart", "adore"],
    },
    Emoji {
        shortcode: "thinking",
        glyph: "🤔",
        keywords: &["think", "hmm"],
    },
    Emoji {
        shortcode: "neutral",
        glyph: "😐",
        keywords: &["meh", "flat", "speechless"],
    },
    Emoji {
        shortcode: "sleepy",
        glyph: "😴",
        keywords: &["sleep", "tired", "sleepy"],
    },
    Emoji {
        shortcode: "tired",
        glyph: "😩",
        keywords: &["weary", "sad", "tired"],
    },
    Emoji {
        shortcode: "sob",
        glyph: "😭",
        keywords: &["cry", "sad", "sob"],
    },
    Emoji {
        shortcode: "cry",
        glyph: "😢",
        keywords: &["sad", "tear", "cry"],
    },
    Emoji {
        shortcode: "angry",
        glyph: "😠",
        keywords: &["mad", "angry"],
    },
    Emoji {
        shortcode: "rage",
        glyph: "😡",
        keywords: &["mad", "furious"],
    },
    Emoji {
        shortcode: "devil",
        glyph: "😈",
        keywords: &["evil", "devil"],
    },
    Emoji {
        shortcode: "angel",
        glyph: "😇",
        keywords: &["innocent", "angel"],
    },
    Emoji {
        shortcode: "clown",
        glyph: "🤡",
        keywords: &["funny", "clown"],
    },
    Emoji {
        shortcode: "thumbsup",
        glyph: "👍",
        keywords: &["ok", "yes", "like", "+1", "thumbsup"],
    },
    Emoji {
        shortcode: "thumbsdown",
        glyph: "👎",
        keywords: &["no", "dislike", "-1", "thumbsdown"],
    },
    Emoji {
        shortcode: "ok_hand",
        glyph: "👌",
        keywords: &["ok", "perfect"],
    },
    Emoji {
        shortcode: "clap",
        glyph: "👏",
        keywords: &["applause", "bravo", "clap"],
    },
    Emoji {
        shortcode: "wave",
        glyph: "👋",
        keywords: &["hello", "bye", "wave"],
    },
    Emoji {
        shortcode: "raised_hands",
        glyph: "🙌",
        keywords: &["celebrate", "hooray", "raise"],
    },
    Emoji {
        shortcode: "pray",
        glyph: "🙏",
        keywords: &["thanks", "please", "pray"],
    },
    Emoji {
        shortcode: "muscle",
        glyph: "💪",
        keywords: &["strong", "power", "cheer", "muscle"],
    },
    Emoji {
        shortcode: "eyes",
        glyph: "👀",
        keywords: &["look", "watch"],
    },
    Emoji {
        shortcode: "brain",
        glyph: "🧠",
        keywords: &["smart", "idea", "brain"],
    },
    Emoji {
        shortcode: "tada",
        glyph: "🎉",
        keywords: &["party", "celebrate", "confetti"],
    },
    Emoji {
        shortcode: "confetti",
        glyph: "🎊",
        keywords: &["party", "celebrate", "ribbon"],
    },
    Emoji {
        shortcode: "rocket",
        glyph: "🚀",
        keywords: &["launch", "fast", "rocket"],
    },
    Emoji {
        shortcode: "fire",
        glyph: "🔥",
        keywords: &["hot", "lit", "fire"],
    },
    Emoji {
        shortcode: "sparkles",
        glyph: "✨",
        keywords: &["shine", "magic", "sparkle"],
    },
    Emoji {
        shortcode: "star",
        glyph: "⭐",
        keywords: &["favorite", "star"],
    },
    Emoji {
        shortcode: "heart",
        glyph: "❤",
        keywords: &["love", "red", "redheart"],
    },
    Emoji {
        shortcode: "blue_heart",
        glyph: "💙",
        keywords: &["love", "blue", "blueheart"],
    },
    Emoji {
        shortcode: "green_heart",
        glyph: "💚",
        keywords: &["love", "green", "greenheart"],
    },
    Emoji {
        shortcode: "broken_heart",
        glyph: "💔",
        keywords: &["sad", "breakup", "brokenheart"],
    },
    Emoji {
        shortcode: "bulb",
        glyph: "💡",
        keywords: &["idea", "light", "bulb"],
    },
    Emoji {
        shortcode: "check",
        glyph: "✅",
        keywords: &["done", "ok", "check"],
    },
    Emoji {
        shortcode: "x",
        glyph: "❌",
        keywords: &["no", "wrong", "cross"],
    },
    Emoji {
        shortcode: "warning",
        glyph: "⚠",
        keywords: &["alert", "caution", "warning"],
    },
    Emoji {
        shortcode: "100",
        glyph: "💯",
        keywords: &["perfect", "hundred"],
    },
    Emoji {
        shortcode: "gift",
        glyph: "🎁",
        keywords: &["present", "gift"],
    },
    Emoji {
        shortcode: "cake",
        glyph: "🎂",
        keywords: &["birthday", "cake"],
    },
    Emoji {
        shortcode: "coffee",
        glyph: "☕",
        keywords: &["tea", "drink", "coffee"],
    },
    Emoji {
        shortcode: "pizza",
        glyph: "🍕",
        keywords: &["food", "pizza"],
    },
    Emoji {
        shortcode: "sun",
        glyph: "☀",
        keywords: &["sunny", "sun"],
    },
    Emoji {
        shortcode: "moon",
        glyph: "🌙",
        keywords: &["night", "moon"],
    },
    Emoji {
        shortcode: "earth",
        glyph: "🌍",
        keywords: &["world", "globe", "earth"],
    },
    Emoji {
        shortcode: "cat",
        glyph: "🐱",
        keywords: &["animal", "kitten", "cat"],
    },
    Emoji {
        shortcode: "dog",
        glyph: "🐶",
        keywords: &["animal", "puppy", "dog"],
    },
    Emoji {
        shortcode: "fox",
        glyph: "🦊",
        keywords: &["animal", "fox"],
    },
    Emoji {
        shortcode: "panda",
        glyph: "🐼",
        keywords: &["animal", "panda"],
    },
    Emoji {
        shortcode: "unicorn",
        glyph: "🦄",
        keywords: &["animal", "magic", "unicorn"],
    },
    Emoji {
        shortcode: "rainbow",
        glyph: "🌈",
        keywords: &["color", "rainbow"],
    },
    Emoji {
        shortcode: "note",
        glyph: "🎵",
        keywords: &["music", "song"],
    },
    Emoji {
        shortcode: "headphones",
        glyph: "🎧",
        keywords: &["music", "listen", "headphones"],
    },
    Emoji {
        shortcode: "computer",
        glyph: "💻",
        keywords: &["laptop", "code", "computer"],
    },
    Emoji {
        shortcode: "phone",
        glyph: "📱",
        keywords: &["mobile", "phone"],
    },
    Emoji {
        shortcode: "lock",
        glyph: "🔒",
        keywords: &["secure", "private", "lock"],
    },
    Emoji {
        shortcode: "key",
        glyph: "🔑",
        keywords: &["password", "key"],
    },
    Emoji {
        shortcode: "books",
        glyph: "📚",
        keywords: &["read", "library", "book"],
    },
    Emoji {
        shortcode: "pencil",
        glyph: "✏",
        keywords: &["write", "edit", "pencil"],
    },
    Emoji {
        shortcode: "memo",
        glyph: "📝",
        keywords: &["note", "write"],
    },
    Emoji {
        shortcode: "calendar",
        glyph: "📅",
        keywords: &["date", "schedule", "calendar"],
    },
    Emoji {
        shortcode: "clock",
        glyph: "⏰",
        keywords: &["time", "alarm", "clock"],
    },
    Emoji {
        shortcode: "link",
        glyph: "🔗",
        keywords: &["url", "chain", "link"],
    },
    Emoji {
        shortcode: "balloon",
        glyph: "🎈",
        keywords: &["party", "balloon"],
    },
];

/// Looks up an emoji by shortcode, ignoring case and surrounding colons.
pub fn lookup(shortcode: &str) -> Option<&'static Emoji> {
    let code = shortcode.strip_prefix(':').unwrap_or(shortcode);
    let code = code.strip_suffix(':').unwrap_or(code);
    let code = match code {
        "+1" | "thumbs_up" => "thumbsup",
        "-1" | "thumbs_down" => "thumbsdown",
        other => other,
    };
    EMOJIS
        .iter()
        .find(|emoji| emoji.shortcode.eq_ignore_ascii_case(code))
}

/// Searches by shortcode, keyword, or the emoji itself, preserving table order.
pub fn search(query: &str) -> Vec<&'static Emoji> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return EMOJIS.iter().collect();
    }
    EMOJIS
        .iter()
        .filter(|emoji| {
            emoji.shortcode.contains(&needle)
                || emoji.glyph == needle
                || emoji
                    .keywords
                    .iter()
                    .any(|keyword| keyword.to_lowercase().contains(&needle))
        })
        .collect()
}

/// Characters allowed in a shortcode: letters, digits, underscore, plus, and hyphen.
fn is_shortcode_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'+' | b'-')
}

/// Expands `:shortcode:` sequences in text into emojis, preserving source byte ranges
/// for each resulting segment.
///
/// Unrecognized shortcodes are left as-is; plain text is merged into as few segments as
/// possible while preserving order.
pub fn expand_shortcodes(text: &str, source: Range<usize>) -> Vec<(String, Range<usize>, bool)> {
    let bytes = text.as_bytes();
    let mut result = Vec::new();
    let mut plain_start = 0usize;
    let mut index = 0usize;

    while index < bytes.len() {
        if bytes[index] != b':' {
            index += 1;
            continue;
        }
        let mut end = index + 1;
        while end < bytes.len() && is_shortcode_byte(bytes[end]) {
            end += 1;
        }
        if end == index + 1 || end >= bytes.len() || bytes[end] != b':' {
            index += 1;
            continue;
        }
        let close = end;
        let code = &text[index..=close];
        let Some(emoji) = lookup(code) else {
            index += 1;
            continue;
        };
        if plain_start < index {
            result.push((
                text[plain_start..index].to_owned(),
                source.start + plain_start..source.start + index,
                false,
            ));
        }
        result.push((
            emoji.glyph.to_owned(),
            source.start + index..source.start + close + 1,
            true,
        ));
        index = close + 1;
        plain_start = index;
    }

    if plain_start < bytes.len() {
        result.push((
            text[plain_start..].to_owned(),
            source.start + plain_start..source.end,
            false,
        ));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_ignores_surrounding_colons_and_case() {
        assert_eq!(lookup("smile").map(|emoji| emoji.glyph), Some("😄"));
        assert_eq!(lookup(":SMILE:").map(|emoji| emoji.glyph), Some("😄"));
        assert!(lookup(":unknown:").is_none());
    }

    #[test]
    fn search_matches_shortcode_keyword_and_glyph() {
        assert!(search("fire").iter().any(|emoji| emoji.shortcode == "fire"));
        assert!(search("thumbs")
            .iter()
            .any(|emoji| emoji.shortcode == "thumbsup"));
        assert!(search("🚀").iter().any(|emoji| emoji.shortcode == "rocket"));
        assert_eq!(search("").len(), EMOJIS.len());
    }

    #[test]
    fn expand_shortcodes_keeps_source_offsets() {
        let text = "Hi :smile:! :unknown: :+1:";
        let expanded = expand_shortcodes(text, 40..40 + text.len());
        assert_eq!(
            expanded,
            vec![
                ("Hi ".to_owned(), 40..43, false),
                ("😄".to_owned(), 43..50, true),
                ("! :unknown: ".to_owned(), 50..62, false),
                ("👍".to_owned(), 62..66, true),
            ]
        );
    }

    #[test]
    fn expand_shortcodes_handles_plain_text_and_empty_input() {
        assert!(expand_shortcodes("", 0..0).is_empty());
        assert_eq!(
            expand_shortcodes("no codes here", 5..18),
            vec![("no codes here".to_owned(), 5..18, false)]
        );
        assert_eq!(
            expand_shortcodes(":::", 7..10),
            vec![(":::".to_owned(), 7..10, false)]
        );
    }
}
