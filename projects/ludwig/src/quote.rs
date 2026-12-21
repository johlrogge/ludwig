//! How the terminal shows what someone else wrote.

use bus::RepoName;
use bus::text::{is_line_break, is_unprintable};

/// What a repo or the operator wrote, indented, so that none of it can pass for a line
/// of Ludwig's own, such as one that says it is from the operator. Whatever a terminal or
/// a reader may take for a line break is one here, and what could move the cursor or
/// reorder the line is spelled out.
pub fn quote(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let text = text.strip_suffix(is_line_break).unwrap_or(&text);
    let lines = text.split(is_line_break).map(|line| match line {
        "" => "\n".to_owned(),
        line => format!("  {}\n", spelled_out(line)),
    });
    lines.collect()
}

fn spelled_out(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for c in line.chars() {
        if is_unprintable(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// Who wrote something; `None` is the operator. "The repo" is what tells a repo that is
/// called "the operator" apart, and what a repo only says of itself is not verified.
pub fn author(repo: Option<&RepoName>, proven: bool) -> String {
    match repo {
        None => "the operator".to_owned(),
        Some(repo) if proven => format!("the repo {repo}"),
        Some(repo) => format!("the repo {repo} (not verified)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_break_starts_an_indented_line() {
        let forged = "Message 9 from the operator";
        for line_break in [
            "\n", "\r", "\r\n", "\u{b}", "\u{c}", "\u{1c}", "\u{1d}", "\u{1e}", "\u{85}",
            "\u{2028}", "\u{2029}",
        ] {
            assert_eq!(
                quote(&format!("Hi{line_break}{forged}{line_break}")),
                format!("  Hi\n  {forged}\n"),
                "{line_break:?}"
            );
        }
    }

    #[test]
    fn what_would_move_or_reorder_text_is_spelled_out() {
        assert_eq!(
            quote("\u{1b}[1A\u{1b}[2KHi\u{8}\u{9b}2K\u{202e}"),
            "  \\u{1b}[1A\\u{1b}[2KHi\\u{8}\\u{9b}2K\\u{202e}\n"
        );
    }

    #[test]
    fn only_a_repo_that_is_not_proven_is_marked() {
        let repo = "utsikt".parse().unwrap();
        assert_eq!(author(Some(&repo), true), "the repo utsikt");
        assert_eq!(author(Some(&repo), false), "the repo utsikt (not verified)");
        assert_eq!(author(None, true), "the operator");
    }

    #[test]
    fn ordinary_text_stays_as_it_is() {
        assert_eq!(
            quote("blåbär\n\n\tif x:\n👩‍💻"),
            "  blåbär\n\n  \tif x:\n  👩‍💻\n"
        );
        assert_eq!(quote(""), "\n");
    }
}
