//! Words for a command line that the operator runs himself.

/// A name or a path as one word in a shell: as it is if it is plain, else in single quotes.
// newtype: any text, a repo's name or a path, becomes one word; it is shown, never run here
pub fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "-_./".contains(c);
    if !word.is_empty() && word.chars().all(plain) && !word.starts_with('-') {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_word_in_a_shell() {
        for (name, word) in [
            ("utsikt", "utsikt"),
            (
                "/projects/ludwig/target/debug/ludwig",
                "/projects/ludwig/target/debug/ludwig",
            ),
            ("my repo", "'my repo'"),
            ("it's; ls", r"'it'\''s; ls'"),
            ("", "''"),
        ] {
            assert_eq!(quoted(name), word);
        }
    }
}
