//! Source-line primitives shared by editing and layout.
//!
//! A source line is split into its content range and the range of the following line, so blank
//! lines, paragraph-separator lines, and hard-break lines follow one consistent model for both LF
//! and CRLF sources.

use std::iter::FusedIterator;

/// Byte ranges of a single source line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceLine {
    /// Start of the line content.
    pub start: usize,
    /// End of the line content, excluding the line break.
    pub end: usize,
    /// Start of the next line, or the source length for the final line.
    pub next: usize,
}

impl SourceLine {
    /// Content of the line without its line break.
    pub fn content<'a>(&self, source: &'a str) -> &'a str {
        &source[self.start.min(source.len())..self.end.min(source.len())]
    }

    /// Whether the line has no visible content.
    pub fn is_blank(&self, source: &str) -> bool {
        self.content(source).trim().is_empty()
    }

    /// Whether the line ends with a two-space Markdown hard break.
    pub fn has_hard_break(&self, source: &str) -> bool {
        line_has_hard_break(self.content(source))
    }
}

/// Whether `content` (without its line break) ends with two spaces marking a hard break.
pub fn line_has_hard_break(content: &str) -> bool {
    content
        .strip_suffix('\r')
        .unwrap_or(content)
        .ends_with("  ")
}

/// Length of the line break at `index`: 2 for CRLF, 1 for LF, otherwise 0.
pub fn line_break_len_at(source: &str, index: usize) -> usize {
    let bytes = source.as_bytes();
    if bytes.get(index) == Some(&b'\r') && bytes.get(index + 1) == Some(&b'\n') {
        2
    } else if bytes.get(index) == Some(&b'\n') {
        1
    } else {
        0
    }
}

/// Iterator over every source line, including the trailing empty line of a source that ends
/// with a line break.
#[derive(Debug, Clone)]
pub struct Lines<'a> {
    source: &'a str,
    offset: usize,
    done: bool,
}

impl<'a> Lines<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            offset: 0,
            done: false,
        }
    }
}

impl Iterator for Lines<'_> {
    type Item = SourceLine;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let start = self.offset;
        if let Some(relative) = self.source[start..].find('\n') {
            let newline = start + relative;
            let end = if newline > start && self.source.as_bytes()[newline - 1] == b'\r' {
                newline - 1
            } else {
                newline
            };
            let next = newline + 1;
            self.offset = next;
            Some(SourceLine { start, end, next })
        } else {
            self.done = true;
            Some(SourceLine {
                start,
                end: self.source.len(),
                next: self.source.len(),
            })
        }
    }
}

impl FusedIterator for Lines<'_> {}

/// Iterate all source lines; a source ending with a newline yields a final empty line.
pub fn lines(source: &str) -> Lines<'_> {
    Lines::new(source)
}

/// Whether `offset` is on the implicit empty continuation line after a paragraph's hard break and
/// before a single paragraph-separator newline. Typing there must add its own line break,
/// otherwise the inserted text would consume the separator and merge the following paragraph.
pub fn is_hard_break_continuation_line(source: &str, offset: usize) -> bool {
    if offset == 0 || offset > source.len() {
        return false;
    }
    let bytes = source.as_bytes();
    let previous_content_end =
        if offset >= 2 && bytes[offset - 2] == b'\r' && bytes[offset - 1] == b'\n' {
            offset - 2
        } else if offset > 0 && bytes[offset - 1] == b'\n' {
            offset - 1
        } else {
            return false;
        };
    let break_len = line_break_len_at(source, offset);
    if break_len == 0 {
        return false;
    }
    let after = &source[offset + break_len..];
    let next_line_end = after.find('\n').unwrap_or(after.len());
    if after[..next_line_end]
        .trim_end_matches('\r')
        .trim()
        .is_empty()
    {
        return false;
    }
    let previous_start = source[..previous_content_end]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    line_has_hard_break(&source[previous_start..previous_content_end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_split_lf_crlf_and_trailing_break() {
        let lf: Vec<_> = lines("a\n\nb").collect();
        assert_eq!(
            lf,
            vec![
                SourceLine {
                    start: 0,
                    end: 1,
                    next: 2
                },
                SourceLine {
                    start: 2,
                    end: 2,
                    next: 3
                },
                SourceLine {
                    start: 3,
                    end: 4,
                    next: 4
                },
            ]
        );
        let crlf: Vec<_> = lines("a\r\n\r\nb").collect();
        assert_eq!(
            crlf,
            vec![
                SourceLine {
                    start: 0,
                    end: 1,
                    next: 3
                },
                SourceLine {
                    start: 3,
                    end: 3,
                    next: 5
                },
                SourceLine {
                    start: 5,
                    end: 6,
                    next: 6
                },
            ]
        );
        let trailing: Vec<_> = lines("a\n").collect();
        assert_eq!(trailing.len(), 2);
        assert_eq!(
            trailing[1],
            SourceLine {
                start: 2,
                end: 2,
                next: 2
            }
        );
    }

    #[test]
    fn hard_break_continuation_only_materializes_before_single_separator() {
        let single = "段落3  \n\n段落4";
        let continuation = "段落3  ".len() + 1;
        assert!(is_hard_break_continuation_line(single, continuation));

        let dedicated = "段落3  \n\n\n段落4";
        assert!(!is_hard_break_continuation_line(dedicated, continuation));

        let plain = "段落3\n\n段落4";
        assert!(!is_hard_break_continuation_line(plain, "段落3".len() + 1));
    }
}
