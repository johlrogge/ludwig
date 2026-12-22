//! The answers that a question offers, which the page shows as buttons.

use issue::IssueNumber;
use serde::{Deserialize, Serialize};

use crate::RepoName;
use crate::text::{is_line_break, is_unprintable};

/// The most answers a question may offer.
pub const MOST_OPTIONS: usize = 6;

/// The most characters in one answer.
pub const LONGEST_OPTION: usize = 80;

/// The answers a question offers, in the order given: at most [`MOST_OPTIONS`], each one
/// line of at most [`LONGEST_OPTION`] characters, none blank. Only [`Options::new`] checks
/// that; the log is read as written, since it holds nothing else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Options(Vec<String>);

/// Why the answers a question offers were not accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BadOptions {
    #[error("{0} options are too many: a question offers at most {MOST_OPTIONS}")]
    TooMany(usize),
    #[error("an option is empty")]
    Empty,
    #[error("the option {0:?} is more than one line")]
    NotOneLine(String),
    #[error("the option {0:?} has a character that isn't shown")]
    Unprintable(String),
    #[error("the option {0:?} is longer than {LONGEST_OPTION} characters")]
    TooLong(String),
    #[error("options are for questions to the operator: the repo {0} sees no buttons")]
    ToARepo(RepoName),
}

impl Options {
    pub fn new(options: Vec<String>) -> Result<Self, BadOptions> {
        if options.len() > MOST_OPTIONS {
            return Err(BadOptions::TooMany(options.len()));
        }
        for option in &options {
            check(option)?;
        }
        Ok(Self(options))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn as_slice(&self) -> &[String] {
        &self.0
    }

    pub fn into_vec(self) -> Vec<String> {
        self.0
    }
}

fn check(option: &str) -> Result<(), BadOptions> {
    let bad = |why: fn(String) -> BadOptions| Err(why(option.to_owned()));
    if option.trim().is_empty() {
        Err(BadOptions::Empty)
    } else if option.chars().any(is_line_break) {
        bad(BadOptions::NotOneLine)
    } else if option.chars().any(is_unprintable) {
        bad(BadOptions::Unprintable)
    } else if option.chars().count() > LONGEST_OPTION {
        bad(BadOptions::TooLong)
    } else {
        Ok(())
    }
}

/// A question as a session puts it, without its files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ask {
    /// The operator unless it names a repo.
    pub to: Option<RepoName>,
    pub text: String,
    /// An issue of the speaker's repo.
    pub issue: Option<IssueNumber>,
    pub options: Options,
}

impl Ask {
    /// Without an issue or options.
    pub fn new(to: Option<RepoName>, text: impl Into<String>) -> Self {
        Self {
            to,
            text: text.into(),
            ..Self::default()
        }
    }

    /// Refuses options on a question to a repo: only the page offers them as buttons.
    pub fn check(&self) -> Result<(), BadOptions> {
        match &self.to {
            Some(repo) if !self.options.is_empty() => Err(BadOptions::ToARepo(repo.clone())),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(options: &[&str]) -> Result<Options, BadOptions> {
        Options::new(options.iter().map(|&o| o.to_owned()).collect())
    }

    #[test]
    fn up_to_six_lines_of_up_to_80_characters_are_taken() {
        let six = ["Yes", "No", "As recommended", "Later", "ö", "a b"];
        assert_eq!(options(&six).unwrap().as_slice(), six);
        assert!(options(&[]).unwrap().is_empty());
        let long = "é".repeat(LONGEST_OPTION);
        assert!(options(&[&long]).is_ok(), "characters, not bytes");
    }

    #[test]
    fn more_or_longer_or_blank_or_several_lines_are_refused() {
        let seven = ["1", "2", "3", "4", "5", "6", "7"];
        assert_eq!(options(&seven), Err(BadOptions::TooMany(7)));
        assert_eq!(options(&["Yes", " "]), Err(BadOptions::Empty));
        assert_eq!(options(&[""]), Err(BadOptions::Empty));
        let two_lines = "Yes\nNo";
        assert_eq!(
            options(&[two_lines]),
            Err(BadOptions::NotOneLine(two_lines.into()))
        );
        let escape = "Yes\u{1b}[2J";
        assert_eq!(
            options(&[escape]),
            Err(BadOptions::Unprintable(escape.into()))
        );
        let long = "a".repeat(LONGEST_OPTION + 1);
        assert_eq!(options(&[&long]), Err(BadOptions::TooLong(long.clone())));
        let error = options(&seven).unwrap_err().to_string();
        assert_eq!(error, "7 options are too many: a question offers at most 6");
    }

    #[test]
    fn only_a_question_to_the_operator_offers_options() {
        let utsikt: RepoName = "utsikt".parse().unwrap();
        let offering = |to: Option<RepoName>| Ask {
            options: options(&["Yes"]).unwrap(),
            ..Ask::new(to, "Merge?")
        };
        assert_eq!(offering(None).check(), Ok(()));
        assert_eq!(Ask::new(Some(utsikt.clone()), "Port?").check(), Ok(()));
        let refused = offering(Some(utsikt.clone())).check();
        assert_eq!(refused, Err(BadOptions::ToARepo(utsikt)));
        assert_eq!(
            refused.unwrap_err().to_string(),
            "options are for questions to the operator: the repo utsikt sees no buttons"
        );
    }
}
