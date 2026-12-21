//! Which characters do more than show themselves.

/// Every character that some terminal, editor or reader starts a new line at.
pub fn is_line_break(c: char) -> bool {
    matches!(c, '\n'..='\r' | '\u{1c}'..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Every character that could move the cursor, clear the screen, or show a line in
/// another order than it is written. A tab does no harm.
pub fn is_unprintable(c: char) -> bool {
    (c.is_control() && c != '\t')
        || is_line_break(c)
        // Marks, embeddings, overrides and isolates for text from right to left.
        || matches!(
            c,
            '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}
