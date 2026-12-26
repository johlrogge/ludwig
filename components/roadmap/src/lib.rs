//! A repo's roadmap: `ROADMAP.md` at its root, kept by its product owner. Its `#` line is
//! the title; each `##` heading is a section, in plan order, with a stable key at its end,
//! pandoc style: `## Decks show work {#decks}`. An issue names the section it serves by
//! that key, so a heading can be renamed without orphaning issues. The text under a
//! heading, `###` and below included, is free. [`parse`] reads text, and [`read`] reads a
//! repo's file through [`RoadmapFiles`].

mod files;

use std::fmt;
use std::str::FromStr;

use serde::Serialize;

pub use files::{DirFiles, FILE, MOST, MemoryFiles, RoadmapFiles, read};

/// The most sections that a roadmap may have.
pub const MOST_SECTIONS: usize = 64;

/// The longest key, in bytes.
pub const LONGEST_KEY: usize = 64;

/// The most characters of a title.
pub const LONGEST_TITLE: usize = 200;

/// What is known of a repo's roadmap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// No `ROADMAP.md`.
    NoFile,
    /// What can't be read or parsed, naming the file, such as `ROADMAP.md: line 3: …`.
    Bad(String),
    /// Its sections, in plan order.
    Read(Vec<Section>),
}

/// A `##` heading of the roadmap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Section {
    pub key: SectionKey,
    /// The heading's text, without its key.
    pub title: String,
}

/// A section's stable name: a lowercase letter, then lowercase letters, digits and `-`, at
/// most [`LONGEST_KEY`] bytes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct SectionKey(String);

impl SectionKey {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SectionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "a section's key is a lowercase letter, then lowercase letters, digits and -, of at \
     most {LONGEST_KEY} bytes, such as decks, not `{0}`"
)]
pub struct BadKey(pub String);

impl FromStr for SectionKey {
    type Err = BadKey;

    fn from_str(s: &str) -> Result<Self, BadKey> {
        let mut bytes = s.bytes();
        let first = bytes.next().is_some_and(|b| b.is_ascii_lowercase());
        let rest = bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        let fits = first && rest && s.len() <= LONGEST_KEY;
        fits.then(|| Self(s.to_owned()))
            .ok_or_else(|| BadKey(s.to_owned()))
    }
}

/// The sections of a roadmap's text, in order. An error names the line, such as
/// `line 3: …`. Lines in fenced code blocks are text, never headings: a fence is as
/// CommonMark has it, [`Fence`].
pub fn parse(text: &str) -> Result<Vec<Section>, String> {
    let mut sections: Vec<Section> = Vec::new();
    let mut fence: Option<Fence> = None;
    for (n, line) in text.lines().enumerate() {
        let at = |why: String| format!("line {}: {why}", n + 1);
        match fence {
            Some(open) => {
                if open.closed_by(line) {
                    fence = None;
                }
                continue;
            }
            None => {
                fence = Fence::opened_by(line);
                if fence.is_some() {
                    continue;
                }
            }
        }
        if let Some(title) = heading(line, "#") {
            titled(title).map_err(at)?;
            continue;
        }
        let Some(heading) = heading(line, "##") else {
            continue;
        };
        let (title, key) = keyed(heading).map_err(at)?;
        titled(title).map_err(at)?;
        if sections.iter().any(|section| section.key == key) {
            return Err(at(format!("the key `{key}` is used twice")));
        }
        if sections.len() == MOST_SECTIONS {
            return Err(at(format!("more than {MOST_SECTIONS} sections")));
        }
        let title = title.to_owned();
        sections.push(Section { key, title });
    }
    Ok(sections)
}

/// A fenced code block's opening: at most 3 spaces in, then 3 or more backticks or
/// tildes. It closes on a line of the same character, at least as many, with nothing but
/// spaces after them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fence {
    mark: char,
    length: usize,
}

impl Fence {
    /// The fence that this line opens, if it opens one. A backtick fence's info string
    /// may have no backtick: "```x```" is inline code, no fence.
    fn opened_by(line: &str) -> Option<Fence> {
        let (mark, length, info) = Self::run(line)?;
        let inline = mark == '`' && info.contains('`');
        (!inline).then_some(Fence { mark, length })
    }

    fn closed_by(self, line: &str) -> bool {
        Self::run(line).is_some_and(|(mark, length, after)| {
            mark == self.mark && length >= self.length && after.trim_matches([' ', '\t']).is_empty()
        })
    }

    /// The fence character, how many there are, and the text after them.
    fn run(line: &str) -> Option<(char, usize, &str)> {
        let rest = line.trim_start_matches(' ');
        if line.len() - rest.len() > 3 {
            return None;
        }
        let mark = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
        let after = rest.trim_start_matches(mark);
        let length = rest.len() - after.len();
        (length >= 3).then_some((mark, length, after))
    }
}

/// The text of a heading of exactly this level, without the closing `#`s that may end it.
fn heading<'a>(line: &'a str, level: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(level)?;
    let text = match rest.strip_prefix(' ') {
        Some(text) => text.trim(),
        None => rest.is_empty().then_some("")?,
    };
    let open = text.trim_end_matches('#');
    let closed = open.is_empty() || open.ends_with([' ', '\t']);
    Some(if closed { open.trim_end() } else { text })
}

/// A heading's title and the key at its end.
fn keyed(heading: &str) -> Result<(&str, SectionKey), String> {
    let no_key = || {
        format!(
            "the section `## {heading}` has no key: end its heading with one, such as {{#decks}}"
        )
    };
    let inner = heading.strip_suffix('}').ok_or_else(no_key)?;
    let (title, key) = inner.rsplit_once("{#").ok_or_else(no_key)?;
    let key = key.parse().map_err(|e: BadKey| e.to_string())?;
    Ok((title.trim(), key))
}

/// A title is there, and at most [`LONGEST_TITLE`] characters.
fn titled(title: &str) -> Result<(), String> {
    if title.is_empty() {
        return Err("a heading without a title".into());
    }
    if title.chars().nth(LONGEST_TITLE).is_some() {
        return Err(format!("a title longer than {LONGEST_TITLE} characters"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &str) -> SectionKey {
        s.parse().unwrap()
    }

    fn section(k: &str, title: &str) -> Section {
        Section {
            key: key(k),
            title: title.into(),
        }
    }

    #[test]
    fn sections_come_in_file_order_with_their_keys() {
        let text = "# Ludwig's roadmap\n\nWhy.\n\n## Decks show work {#decks}\n\nText.\n\n\
                    ### Not a section\n\n## The bus  {#bus-2}\n";
        assert_eq!(
            parse(text),
            Ok(vec![
                section("decks", "Decks show work"),
                section("bus-2", "The bus")
            ])
        );
        assert_eq!(parse(""), Ok(vec![]));
    }

    #[test]
    fn a_heading_in_a_fenced_block_is_text() {
        let text = "```markdown\n## Example\n```\n~~~\n## Also {#x}\n```\n~~~\n## Real {#real}\n";
        assert_eq!(parse(text), Ok(vec![section("real", "Real")]));
    }

    #[test]
    fn a_fence_is_as_commonmark_has_it() {
        let inline = "```x``` is inline code\n## Real {#real}\n";
        assert_eq!(parse(inline), Ok(vec![section("real", "Real")]));
        let longer = "````\n```\n## Not {#a}\n```\n## Still not {#b}\n````\n## Real {#real}\n";
        assert_eq!(parse(longer), Ok(vec![section("real", "Real")]));
        let info = "```rust\n```rust\n## Not {#a}\n``` \n## Real {#real}\n";
        assert_eq!(
            parse(info),
            Ok(vec![section("real", "Real")]),
            "an info string closes nothing"
        );
        let indented = "    ```\n## Real {#real}\n";
        assert_eq!(
            parse(indented),
            Ok(vec![section("real", "Real")]),
            "code, no fence"
        );
    }

    #[test]
    fn a_heading_may_end_in_closing_hashes() {
        let text = "# Plan ##\n## Decks show work {#decks} ##\n## C# {#c}\n## Bus {#bus}#\n";
        let bad = parse(text).unwrap_err();
        assert!(
            bad.starts_with("line 4: the section `## Bus {#bus}#` has no key"),
            "{bad}"
        );
        assert_eq!(
            parse("## Decks show work {#decks} ##  \n## C# {#c}\n"),
            Ok(vec![
                section("decks", "Decks show work"),
                section("c", "C#")
            ])
        );
    }

    #[test]
    fn a_key_is_lowercase_letters_digits_and_dashes_starting_with_a_letter() {
        for good in ["a", "decks", "a-1", &"k".repeat(LONGEST_KEY)] {
            assert_eq!(good.parse::<SectionKey>().unwrap().as_str(), good);
        }
        for bad in [
            "",
            "1a",
            "-a",
            "A",
            "a_b",
            "a b",
            "ä",
            &"k".repeat(LONGEST_KEY + 1),
        ] {
            assert_eq!(bad.parse::<SectionKey>(), Err(BadKey(bad.into())), "{bad}");
        }
        assert_eq!(serde_json::to_string(&key("decks")).unwrap(), "\"decks\"");
        assert_eq!(key("decks").to_string(), "decks");
    }

    #[test]
    fn each_bad_roadmap_names_its_line() {
        let no_key = "line 2: the section `## Decks` has no key: end its heading with one, \
                      such as {#decks}";
        assert_eq!(parse("# T\n## Decks\n"), Err(no_key.into()));
        let bad = parse("## Decks {#Decks}\n").unwrap_err();
        assert!(bad.starts_with("line 1: a section's key is"), "{bad}");
        assert!(bad.ends_with("not `Decks`"), "{bad}");
        assert_eq!(
            parse("## A {#a}\n\n## B {#a}\n"),
            Err("line 3: the key `a` is used twice".into())
        );
        assert_eq!(
            parse("## {#a}\n"),
            Err("line 1: a heading without a title".into())
        );
        let long = "t".repeat(LONGEST_TITLE);
        assert!(parse(&format!("# {long}\n## {long} {{#a}}\n")).is_ok());
        let longer = format!("{long}t");
        let too_long = "line 1: a title longer than 200 characters".to_owned();
        assert_eq!(
            parse(&format!("## {longer} {{#a}}\n")),
            Err(too_long.clone())
        );
        assert_eq!(parse(&format!("# {longer}\n")), Err(too_long));
    }

    #[test]
    fn a_roadmap_has_at_most_64_sections() {
        let sections =
            |n: usize| -> String { (0..n).map(|i| format!("## S {{#s{i}}}\n")).collect() };
        assert_eq!(parse(&sections(MOST_SECTIONS)).map(|s| s.len()), Ok(64));
        assert_eq!(
            parse(&sections(MOST_SECTIONS + 1)),
            Err("line 65: more than 64 sections".into())
        );
    }
}
