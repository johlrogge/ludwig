use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::text::is_unprintable;

/// A repo's address: the name of the directory its main checkout is in.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RepoName(String);

/// Control characters are out so that a name can't break or rewrite the line that says who
/// a message is from. `operator` is the operator's, so that `ludwig blocked --on operator`
/// names him and no repo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "a repo's name must not be blank or \"operator\", or contain a slash or a control character"
)]
pub struct BadRepoName;

/// The name that is the operator's, never a repo's.
pub const OPERATOR: &str = "operator";

impl TryFrom<String> for RepoName {
    type Error = BadRepoName;

    fn try_from(name: String) -> Result<Self, BadRepoName> {
        if name.trim().is_empty()
            || name == OPERATOR
            || name.contains(|c| matches!(c, '/' | '\t') || is_unprintable(c))
        {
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
        for name in [
            "",
            " ",
            "/",
            "a/b",
            "a\nb",
            "a\tb",
            "\u{1b}[2Ka",
            "a\u{2028}b",
            "\u{202e}a",
            "operator",
        ] {
            assert_eq!(name.parse::<RepoName>(), Err(BadRepoName), "{name:?}");
        }
    }
}
