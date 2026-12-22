//! Local issues: one Markdown file each, in `issues/`. The format is described in
//! `issues/README.md`. [`parse_all`] parses text, and [`read`] reads a directory of them
//! through [`IssueFiles`].

mod files;

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

pub use files::{DirFiles, IssueFiles, MemoryFiles, Named, Shelf, read};

/// An issue's number, the same in every repo's series: only together with a repo does it
/// name an issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct IssueNumber(u32);

impl fmt::Display for IssueNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("an issue number is a number, such as 13 or #13, not `{0}`")]
pub struct BadIssueNumber(String);

/// `13` or `#13`.
impl IssueNumber {
    pub fn get(self) -> u32 {
        self.0
    }
}

impl FromStr for IssueNumber {
    type Err = BadIssueNumber;

    fn from_str(s: &str) -> Result<Self, BadIssueNumber> {
        let digits = s.strip_prefix('#').unwrap_or(s);
        let plain = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        let number = plain.then(|| digits.parse().ok()).flatten();
        number.map(Self).ok_or_else(|| BadIssueNumber(s.to_owned()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Open,
    Doing,
    Done,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Status::Open => "open",
            Status::Doing => "doing",
            Status::Done => "done",
        })
    }
}

impl FromStr for Status {
    type Err = Problem;

    fn from_str(s: &str) -> Result<Self, Problem> {
        match s {
            "open" => Ok(Status::Open),
            "doing" => Ok(Status::Doing),
            "done" => Ok(Status::Done),
            other => Err(Problem::UnknownStatus(other.to_owned())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub number: IssueNumber,
    pub status: Status,
    pub title: String,
    /// The text after the title line, trimmed: Markdown, kept as it is.
    pub body: String,
    /// What it waits for, as `needs:` lists it; empty without one.
    pub needs: Vec<Need>,
}

/// An issue that another one waits for: of the same repo, or of the repo named.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Need {
    /// `None` for the same repo; otherwise a repo's name as written, which may be unknown.
    pub repo: Option<String>,
    pub number: IssueNumber,
}

impl fmt::Display for Need {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.repo {
            None => write!(f, "{}", self.number.0),
            Some(repo) => write!(f, "{repo}#{}", self.number.0),
        }
    }
}

/// `12` or `ludwig#30`.
impl FromStr for Need {
    type Err = Problem;

    fn from_str(s: &str) -> Result<Self, Problem> {
        let bad = || Problem::BadNeed(s.to_owned());
        let (repo, digits) = match s.rsplit_once('#') {
            None => (None, s),
            Some((repo, digits)) => (Some(repo), digits),
        };
        let repo_ok = repo.is_none_or(|repo| {
            let forbidden = |c: char| c.is_control() || "/#,[]\"'".contains(c);
            !repo.trim().is_empty() && repo.trim() == repo && !repo.contains(forbidden)
        });
        let plain = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        let number = plain
            .then(|| digits.parse().ok())
            .flatten()
            .filter(|_| repo_ok);
        let number = number.map(IssueNumber).ok_or_else(bad)?;
        let repo = repo.map(str::to_owned);
        Ok(Need { repo, number })
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("{file}: {problem}")]
pub struct IssueError {
    pub file: String,
    pub problem: Problem,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Problem {
    #[error("the file name must be NNNN-short-name.md")]
    FileName,
    #[error("missing front matter between `---` lines")]
    NoFrontMatter,
    #[error("missing `status:` in the front matter")]
    NoStatus,
    #[error("unknown status `{0}`: use open, doing or done")]
    UnknownStatus(String),
    #[error("missing the title")]
    NoTitle,
    #[error("`needs:` must be a list such as [12, ludwig#30], not `{0}`")]
    BadNeeds(String),
    #[error("`{0}` in `needs:` is neither a number, such as 12, nor repo#N, such as ludwig#30")]
    BadNeed(String),
    #[error("`needs:` lists {0} twice")]
    NeededTwice(String),
    #[error("number {0} is already used by another issue")]
    DuplicateNumber(IssueNumber),
}

/// Parse `(file name, text)` pairs into issues, ordered by number.
pub fn parse_all<N, T>(files: impl IntoIterator<Item = (N, T)>) -> Result<Vec<Issue>, IssueError>
where
    N: AsRef<str>,
    T: AsRef<str>,
{
    let mut issues = BTreeMap::new();
    for (name, text) in files {
        let at_file = |problem| IssueError {
            file: name.as_ref().to_owned(),
            problem,
        };
        let issue = parse(name.as_ref(), text.as_ref()).map_err(at_file)?;
        let number = issue.number;
        if issues.insert(number, issue).is_some() {
            return Err(at_file(Problem::DuplicateNumber(number)));
        }
    }
    Ok(issues.into_values().collect())
}

fn parse(file_name: &str, text: &str) -> Result<Issue, Problem> {
    let number = number_in(file_name).ok_or(Problem::FileName)?;
    let (front_matter, body) = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .ok_or(Problem::NoFrontMatter)?;
    let status = first_with_prefix(front_matter, "status:")
        .ok_or(Problem::NoStatus)?
        .parse()?;
    let needs = match value_of(front_matter, "needs:") {
        None => Vec::new(),
        Some(list) => needs(list)?,
    };
    let (title, body) = title_and_body(body).ok_or(Problem::NoTitle)?;
    Ok(Issue {
        number,
        status,
        title: title.to_owned(),
        body: body.to_owned(),
        needs,
    })
}

/// A flow list, `[12, ludwig#30]`, of distinct needs; `[]` is none.
fn needs(list: &str) -> Result<Vec<Need>, Problem> {
    let inner = list
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'));
    let inner = inner.ok_or_else(|| Problem::BadNeeds(list.to_owned()))?;
    if inner.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut needs: Vec<Need> = Vec::new();
    for item in inner.split(',') {
        let need: Need = item.trim().parse()?;
        if needs.contains(&need) {
            return Err(Problem::NeededTwice(need.to_string()));
        }
        needs.push(need);
    }
    Ok(needs)
}

/// The first `# ` line's title, and the text after that line, trimmed.
fn title_and_body(text: &str) -> Option<(&str, &str)> {
    let mut rest = text;
    while !rest.is_empty() {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        if let Some(title) = line.strip_prefix("# ") {
            let title = title.trim();
            return (!title.is_empty()).then_some((title, after.trim()));
        }
        rest = after;
    }
    None
}

fn number_in(file_name: &str) -> Option<IssueNumber> {
    let (digits, name) = file_name.strip_suffix(".md")?.split_once('-')?;
    let well_formed =
        digits.len() == 4 && digits.bytes().all(|b| b.is_ascii_digit()) && !name.is_empty();
    well_formed
        .then(|| digits.parse().ok())
        .flatten()
        .map(IssueNumber)
}

/// The trimmed value of the first line with this key, blank or not.
fn value_of<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(key))
        .map(str::trim)
}

fn first_with_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(prefix))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUS: &str = "---\nstatus: doing\n---\n\n# Kick bike bus\n\nText.\n";
    const HOOKS: &str = "---\nstatus: open\n---\n\n# Hooks\n";

    fn problem(name: &str, text: &str) -> Problem {
        parse_all([(name, text)]).unwrap_err().problem
    }

    #[test]
    fn issues_come_back_ordered_by_number() {
        let issues = parse_all([("0003-hooks.md", HOOKS), ("0001-bus.md", BUS)]).unwrap();
        assert_eq!(
            issues,
            [
                Issue {
                    number: IssueNumber(1),
                    status: Status::Doing,
                    title: "Kick bike bus".into(),
                    body: "Text.".into(),
                    needs: vec![],
                },
                Issue {
                    number: IssueNumber(3),
                    status: Status::Open,
                    title: "Hooks".into(),
                    body: String::new(),
                    needs: vec![],
                },
            ]
        );
    }

    #[test]
    fn the_body_is_the_text_after_the_title_trimmed() {
        let text = "---\nstatus: open\n---\n\n# Bus\n\n  First line.\n\n<script>x</script>\n\n";
        let issues = parse_all([("0001-bus.md", text)]).unwrap();
        assert_eq!(issues[0].body, "First line.\n\n<script>x</script>");
    }

    #[test]
    fn a_malformed_issue_is_an_error_naming_the_file() {
        let error = parse_all([("0001-bus.md", "# No front matter\n")]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "0001-bus.md: missing front matter between `---` lines"
        );
    }

    #[test]
    fn each_missing_part_has_its_own_problem() {
        assert_eq!(problem("bus.md", BUS), Problem::FileName);
        assert_eq!(problem("1-bus.md", BUS), Problem::FileName);
        assert_eq!(
            problem("0001-a.md", "---\nx: y\n---\n# T\n"),
            Problem::NoStatus
        );
        assert_eq!(
            problem("0001-a.md", "---\nstatus: later\n---\n# T\n"),
            Problem::UnknownStatus("later".into())
        );
        assert_eq!(
            problem("0001-a.md", "---\nstatus: open\n---\ntext\n"),
            Problem::NoTitle
        );
    }

    fn needs(list: &str) -> Result<Vec<Need>, Problem> {
        let text = format!("---\nstatus: open\nneeds: {list}\n---\n# T\n");
        let issues = parse_all([("0001-a.md", text)]).map_err(|e| e.problem)?;
        Ok(issues[0].needs.clone())
    }

    #[test]
    fn needs_lists_numbers_of_the_same_repo_and_repo_hash_n_of_others() {
        let need = |repo: Option<&str>, n: u32| Need {
            repo: repo.map(str::to_owned),
            number: IssueNumber(n),
        };
        assert_eq!(
            needs("[12, ludwig#30,my repo#7 ]"),
            Ok(vec![
                need(None, 12),
                need(Some("ludwig"), 30),
                need(Some("my repo"), 7)
            ])
        );
        assert_eq!(needs("[]"), Ok(vec![]));
        assert_eq!(needs("[ ]"), Ok(vec![]));
        assert_eq!(need(Some("ludwig"), 30).to_string(), "ludwig#30");
        assert_eq!(need(None, 12).to_string(), "12");
    }

    #[test]
    fn an_issue_without_needs_waits_for_nothing() {
        let issues = parse_all([("0003-hooks.md", HOOKS)]).unwrap();
        assert_eq!(issues[0].needs, []);
    }

    #[test]
    fn anything_else_in_needs_is_a_problem_naming_it() {
        for list in ["", "12", "[12", "12]", "- 12"] {
            assert_eq!(needs(list), Err(Problem::BadNeeds(list.into())), "{list}");
        }
        for (list, item) in [
            ("[12,]", ""),
            ("[,12]", ""),
            ("[#12]", "#12"),
            ("[x]", "x"),
            ("[ludwig#]", "ludwig#"),
            ("[ludwig#x]", "ludwig#x"),
            ("[#]", "#"),
            ("[a/b#1]", "a/b#1"),
            ("[a#b#1]", "a#b#1"),
            ("[ ludwig #1]", "ludwig #1"),
            ("[-1]", "-1"),
            ("[[12]]", "[12]"),
            ("[\"12\"]", "\"12\""),
        ] {
            assert_eq!(needs(list), Err(Problem::BadNeed(item.into())), "{list}");
        }
        assert_eq!(needs("[12, 12]"), Err(Problem::NeededTwice("12".into())));
        let error = parse_all([("0001-a.md", "---\nstatus: open\nneeds: [x]\n---\n# T\n")]);
        assert_eq!(
            error.unwrap_err().to_string(),
            "0001-a.md: `x` in `needs:` is neither a number, such as 12, nor repo#N, such as ludwig#30"
        );
    }

    #[test]
    fn a_number_is_read_with_or_without_its_hash() {
        for text in ["13", "#13", "0013"] {
            assert_eq!(text.parse(), Ok(IssueNumber(13)), "{text}");
        }
        for text in ["x", "", "#", "-1", "+1", "1 3", "##13"] {
            assert!(text.parse::<IssueNumber>().is_err(), "{text}");
        }
        assert_eq!(serde_json::to_string(&IssueNumber(13)).unwrap(), "13");
    }

    #[test]
    fn a_number_is_used_once() {
        let error = parse_all([("0001-bus.md", BUS), ("0001-hooks.md", HOOKS)]).unwrap_err();
        assert_eq!(error.problem, Problem::DuplicateNumber(IssueNumber(1)));
    }
}
