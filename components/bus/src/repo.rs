use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A repo's address: the name of the directory its main checkout is in.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RepoName(String);

/// Control characters are out so that a name always fits on the line that says who a
/// message is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a repo's name must not be blank, or contain a slash or a control character")]
pub struct BadRepoName;

impl TryFrom<String> for RepoName {
    type Error = BadRepoName;

    fn try_from(name: String) -> Result<Self, BadRepoName> {
        if name.trim().is_empty() || name.contains(|c: char| c == '/' || c.is_control()) {
            return Err(BadRepoName);
        }
        Ok(Self(name))
    }
}

impl FromStr for RepoName {
    type Err = BadRepoName;

    fn from_str(name: &str) -> Result<Self, BadRepoName> {
        name.to_owned().try_into()
    }
}

impl From<RepoName> for String {
    fn from(name: RepoName) -> Self {
        name.0
    }
}

impl fmt::Display for RepoName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_never_blank_a_path_or_more_than_a_line() {
        for name in ["utsikt", "my repo", ".dotfiles", "blåbär"] {
            assert_eq!(name.parse::<RepoName>().unwrap().to_string(), name);
        }
        for name in ["", " ", "/", "a/b", "a\nb", "\u{1b}[2Ka"] {
            assert_eq!(name.parse::<RepoName>(), Err(BadRepoName), "{name:?}");
        }
    }
}
