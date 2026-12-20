//! Conversions between source byte offsets, line/column positions, and character offsets.

use std::ops::Range;

/// The starting byte offset of each line, including 0 for the first line.
pub fn line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(index + 1);
        }
    }
    starts
}

/// The (line, character column) corresponding to a byte offset.
pub fn line_col_at(source: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(source.len());
    let mut line = 0usize;
    let mut line_start = 0usize;
    for (index, byte) in source.bytes().enumerate() {
        if index >= offset {
            break;
        }
        if byte == b'\n' {
            line += 1;
            line_start = index + 1;
        }
    }
    let col = source[line_start..offset].chars().count();
    (line, col)
}

/// The byte offset corresponding to a (line, character column) position.
pub fn offset_at_line_col(source: &str, line: usize, col: usize) -> usize {
    let starts = line_starts(source);
    let line = line.min(starts.len() - 1);
    let line_start = starts[line];
    let line_end = starts
        .get(line + 1)
        .map(|next| next.saturating_sub(1))
        .unwrap_or(source.len());
    let mut offset = line_start;
    for (index, character) in source[line_start..line_end].char_indices().take(col) {
        offset = line_start + index + character.len_utf8();
    }
    offset.min(line_end)
}

/// Moves a byte offset by a number of characters, snapping to valid character boundaries.
pub fn move_chars(source: &str, offset: usize, delta: i32) -> usize {
    let offset = clamp_boundary(source, offset);
    if delta >= 0 {
        let mut result = offset;
        for _ in 0..delta {
            match source[result..].chars().next() {
                Some(character) => result += character.len_utf8(),
                None => break,
            }
        }
        result
    } else {
        let mut result = offset;
        for _ in 0..delta.abs() {
            match source[..result].char_indices().next_back() {
                Some((index, _)) => result = index,
                None => break,
            }
        }
        result
    }
}

/// Snaps an arbitrary offset to the nearest valid character boundary.
pub fn clamp_boundary(source: &str, offset: usize) -> usize {
    let mut offset = offset.min(source.len());
    while offset > 0 && !source.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// Locates text within a source slice, returning the byte offset of the text start
/// relative to the slice.
pub fn locate_text(source: &str, range: &Range<usize>, text: &str) -> usize {
    // Parser event ranges may fall in the middle of a multibyte character; snap to
    // a valid boundary before slicing.
    let start = clamp_boundary(source, range.start);
    let end = clamp_boundary(source, range.end).max(start);
    let slice = &source[start..end];
    slice.find(text).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_utf8_offsets_to_line_and_column() {
        let source = "# Tïtle\n\néody";
        let offset = source.find('é').unwrap();
        assert_eq!(line_col_at(source, offset), (2, 0));
        assert_eq!(offset_at_line_col(source, 2, 1), offset + 'é'.len_utf8());
    }

    #[test]
    fn move_chars_skips_multibyte_characters() {
        let source = "aéb";
        let middle = source.find('é').unwrap();
        assert_eq!(move_chars(source, middle, 1), source.find('b').unwrap());
        assert_eq!(move_chars(source, middle, -1), 0);
        assert_eq!(clamp_boundary(source, middle + 1), middle);
    }

    #[test]
    fn locate_text_clamps_ranges_inside_multibyte_characters() {
        let source = "a€êb";
        let cover = source.find('€').unwrap();
        let range = cover..cover + 4;
        assert_eq!(locate_text(source, &range, "€"), 0);
    }
}
