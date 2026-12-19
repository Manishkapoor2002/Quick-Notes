use std::ops::Range;

use crate::error::CoreError;

/// Returns the number of Unicode scalar values (`char`s) in `s`.
///
/// Matches `GtkTextBuffer` character/iter offsets, which count Unicode codepoints
/// rather than UTF-8 bytes.
#[inline]
pub fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// Converts a Unicode character offset into a UTF-8 byte offset in `s`.
///
/// Returns `None` if `char_idx > char_len(s)`.
pub fn char_to_byte_index(s: &str, char_idx: usize) -> Option<usize> {
    if char_idx == 0 {
        return Some(0);
    }
    let mut count = 0usize;
    for (byte_idx, _) in s.char_indices() {
        if count == char_idx {
            return Some(byte_idx);
        }
        count += 1;
    }
    if count == char_idx {
        Some(s.len())
    } else {
        None
    }
}

/// Converts a `[char_start..char_end]` Unicode character range into a UTF-8 byte `Range<usize>`.
pub fn char_range_to_byte_range(
    s: &str,
    char_start: usize,
    char_end: usize,
) -> Result<Range<usize>, CoreError> {
    let total_chars = char_len(s);
    if char_start > char_end || char_end > total_chars {
        return Err(CoreError::InvalidCharRange {
            start: char_start,
            end: char_end,
            char_len: total_chars,
        });
    }
    let byte_start = char_to_byte_index(s, char_start).ok_or(CoreError::InvalidCharRange {
        start: char_start,
        end: char_end,
        char_len: total_chars,
    })?;
    let byte_end = char_to_byte_index(s, char_end).ok_or(CoreError::InvalidCharRange {
        start: char_start,
        end: char_end,
        char_len: total_chars,
    })?;
    Ok(byte_start..byte_end)
}

/// Safely slices `s` by `[char_start..char_end]` Unicode character offsets.
pub fn slice_chars(s: &str, char_start: usize, char_end: usize) -> Result<&str, CoreError> {
    let range = char_range_to_byte_range(s, char_start, char_end)?;
    Ok(&s[range])
}

/// Converts a UTF-8 byte offset in `s` into a Unicode character offset.
pub fn byte_to_char_index(s: &str, byte_idx: usize) -> Result<usize, CoreError> {
    if !s.is_char_boundary(byte_idx) {
        return Err(CoreError::InvalidByteBoundary {
            byte_idx,
            byte_len: s.len(),
        });
    }
    Ok(s[..byte_idx].chars().count())
}
