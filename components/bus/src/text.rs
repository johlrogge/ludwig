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

/// Every character that shows nothing by itself: the format characters of Unicode, such as
/// zero-width spaces and joiners, invisible operators and tags.
pub fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{600}'..='\u{605}'
            | '\u{61c}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{890}'..='\u{891}'
            | '\u{8e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

/// The most characters of a line that a session says of itself, such as what it does or
/// what it waits for.
pub const LONGEST_LINE: usize = 200;

/// Whether a character in such a line shows itself and nothing else.
pub fn shows(c: char) -> bool {
    !is_unprintable(c) && !is_format(c)
}

/// The text made into such a line: every character that doesn't [show](shows) itself
/// becomes a space, spaces become one, and it is cut to [`LONGEST_LINE`] characters with
/// "…"; `None` if nothing is left.
pub fn one_line(text: &str) -> Option<String> {
    let shown: String = text
        .chars()
        .map(|c| if shows(c) { c } else { ' ' })
        .collect();
    let line = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= LONGEST_LINE {
        return Some(line);
    }
    let cut: String = line.chars().take(LONGEST_LINE - 1).collect();
    Some(format!("{}…", cut.trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_text_becomes_one_line_that_shows_itself() {
        assert_eq!(
            one_line("  Allow\n  Bash?\t").as_deref(),
            Some("Allow Bash?")
        );
        assert_eq!(one_line("a\u{1b}[2Jb").as_deref(), Some("a [2Jb"));
        assert_eq!(one_line("a\u{202e}b\u{200b}c").as_deref(), Some("a b c"));
        assert_eq!(one_line(" \n\u{200b}"), None);
        let long = one_line(&"ä".repeat(LONGEST_LINE + 1)).unwrap();
        assert_eq!(long.chars().count(), LONGEST_LINE);
        assert!(long.ends_with('…') && long.chars().all(shows));
        let exact = "a".repeat(LONGEST_LINE);
        assert_eq!(one_line(&exact), Some(exact));
    }
}
