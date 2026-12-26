//! Local issues: one Markdown file each, in `issues/`. The format is described in
//! `issues/README.md`. [`parse_all`] parses text, and [`read`] reads a directory of them
//! through [`IssueFiles`].

mod files;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use roadmap::SectionKey;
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
impl FromStr for IssueNumber {
    type Err = BadIssueNumber;

    fn from_str(s: &str) -> Result<Self, BadIssueNumber> {
        let digits = s.strip_prefix('#').unwrap_or(s);
        let plain = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        let number = plain.then(|| digits.parse().ok()).flatten();
        number.map(Self).ok_or_else(|| BadIssueNumber(s.to_owned()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Open,
    Doing,
    Done,
    /// Closed without being done, for the line that `why:` gives: out of scope, or stale.
    Dropped {
        why: String,
    },
}

impl Status {
    /// Done or dropped: nothing more will be done on it.
    pub fn is_closed(&self) -> bool {
        matches!(self, Status::Done | Status::Dropped { .. })
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Status::Open => "open",
            Status::Doing => "doing",
            Status::Done => "done",
            Status::Dropped { .. } => "dropped",
        })
    }
}

/// The status that `status:` gives, and for `dropped` the line that `why:` gives with it,
/// which no other status has.
fn status(front_matter: &str) -> Result<Status, Problem> {
    let status = first_with_prefix(front_matter, "status:").ok_or(Problem::NoStatus)?;
    let why = value_of(front_matter, "why:");
    match (status, why) {
        ("dropped", None | Some("")) => Err(Problem::NoWhy),
        ("dropped", Some(why)) => Ok(Status::Dropped {
            why: why.to_owned(),
        }),
        ("open" | "doing" | "done", Some(_)) => Err(Problem::WhyNotDropped(status.to_owned())),
        ("open", None) => Ok(Status::Open),
        ("doing", None) => Ok(Status::Doing),
        ("done", None) => Ok(Status::Done),
        (other, _) => Err(Problem::UnknownStatus(other.to_owned())),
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
    /// The full name of the goal it works towards, as `goal:` gives it, such as
    /// `spec::Right`; whether the repo has that goal is not told here.
    pub goal: Option<String>,
    /// The key of the roadmap section it serves, as `roadmap:` gives it; whether the repo's
    /// roadmap has that section is not told here.
    pub roadmap: Option<SectionKey>,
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

/// The most issues that one `needs:` may list.
pub const MOST_NEEDS: usize = 32;

/// The longest repo name, in bytes, that a need may give.
pub const LONGEST_REPO: usize = 64;

/// The longest goal name, in bytes, that `goal:` may give.
pub const LONGEST_GOAL: usize = 256;

/// A goal's full name: one word of at most [`LONGEST_GOAL`] bytes, nothing in it that
/// hides or moves the cursor.
fn goal(value: &str) -> Result<String, Problem> {
    let hides = |c: char| c.is_control() || is_format(c) || c.is_whitespace();
    let fits = !value.is_empty() && value.len() <= LONGEST_GOAL && !value.contains(hides);
    fits.then(|| value.to_owned())
        .ok_or_else(|| Problem::BadGoal(value.to_owned()))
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
            let forbidden = |c: char| c.is_control() || is_format(c) || "/#,[]\"'".contains(c);
            !repo.trim().is_empty()
                && repo.trim() == repo
                && repo.len() <= LONGEST_REPO
                && !repo.contains(forbidden)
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

/// Unicode's format characters (category Cf), which show nothing themselves but can hide
/// text or show it in another order: bidi marks and overrides, zero widths, tags.
fn is_format(c: char) -> bool {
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
    #[error("unknown status `{0}`: use open, doing, done or dropped")]
    UnknownStatus(String),
    #[error("`status: dropped` needs `why:`, one line that says why")]
    NoWhy,
    #[error("`why:` goes only with `status: dropped`, not with `{0}`")]
    WhyNotDropped(String),
    #[error("missing the title")]
    NoTitle,
    #[error("`needs:` must be a list such as [12, ludwig#30], not `{0}`")]
    BadNeeds(String),
    #[error("`{0}` in `needs:` is neither a number, such as 12, nor repo#N, such as ludwig#30")]
    BadNeed(String),
    #[error("`needs:` lists {0} twice")]
    NeededTwice(String),
    #[error(
        "`goal:` must be one goal's full name, such as spec::Right, of at most \
         {LONGEST_GOAL} bytes, not `{0}`"
    )]
    BadGoal(String),
    #[error("`roadmap:` must name one section of the roadmap: {0}")]
    BadSection(roadmap::BadKey),
    #[error("`needs:` lists more than {MOST_NEEDS} issues")]
    TooManyNeeds,
    #[error("the front matter gives `{0}` twice")]
    RepeatedKey(String),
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
    once_each(front_matter)?;
    let status = status(front_matter)?;
    let needs = match value_of(front_matter, "needs:") {
        None => Vec::new(),
        Some(list) => needs(list)?,
    };
    let goal = value_of(front_matter, "goal:").map(goal).transpose()?;
    let roadmap = value_of(front_matter, "roadmap:").map(str::parse);
    let roadmap = roadmap.transpose().map_err(Problem::BadSection)?;
    let (title, body) = title_and_body(body).ok_or(Problem::NoTitle)?;
    Ok(Issue {
        number,
        status,
        title: title.to_owned(),
        body: body.to_owned(),
        needs,
        goal,
        roadmap,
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
    if inner.split(',').nth(MOST_NEEDS).is_some() {
        return Err(Problem::TooManyNeeds);
    }
    let mut needs: Vec<Need> = Vec::new();
    let mut seen = BTreeSet::new();
    for item in inner.split(',') {
        let need: Need = item.trim().parse()?;
        if !seen.insert(need.clone()) {
            return Err(Problem::NeededTwice(need.to_string()));
        }
        needs.push(need);
    }
    Ok(needs)
}

/// Each key, the text before a line's first `:`, on one line at most.
fn once_each(front_matter: &str) -> Result<(), Problem> {
    let mut keys = BTreeSet::new();
    let keys_of = front_matter.lines().filter_map(|line| line.split_once(':'));
    for (key, _) in keys_of {
        if !keys.insert(key) {
            return Err(Problem::RepeatedKey(key.to_owned()));
        }
    }
    Ok(())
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
                    goal: None,
                    roadmap: None,
                },
                Issue {
                    number: IssueNumber(3),
                    status: Status::Open,
                    title: "Hooks".into(),
                    body: String::new(),
                    needs: vec![],
                    goal: None,
                    roadmap: None,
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
        let long = "r".repeat(LONGEST_REPO);
        assert!(needs(&format!("[{long}#1]")).is_ok());
        let longer = format!("{long}x#1");
        assert_eq!(
            needs(&format!("[{longer}]")),
            Err(Problem::BadNeed(longer.clone()))
        );
        for hidden in [
            "a\u{202e}b#1",
            "a\u{200b}#1",
            "\u{feff}a#1",
            "a\u{e0041}#1",
            "a\u{7}#1",
        ] {
            assert_eq!(
                needs(&format!("[{hidden}]")),
                Err(Problem::BadNeed(hidden.into())),
                "{hidden:?}"
            );
        }
        let error = parse_all([("0001-a.md", "---\nstatus: open\nneeds: [x]\n---\n# T\n")]);
        assert_eq!(
            error.unwrap_err().to_string(),
            "0001-a.md: `x` in `needs:` is neither a number, such as 12, nor repo#N, such as ludwig#30"
        );
    }

    #[test]
    fn needs_lists_at_most_so_many() {
        let list = |n: u32| {
            let items: Vec<_> = (1..=n).map(|n| n.to_string()).collect();
            format!("[{}]", items.join(", "))
        };
        let most = u32::try_from(MOST_NEEDS).unwrap();
        assert_eq!(needs(&list(most)).map(|needs| needs.len()), Ok(MOST_NEEDS));
        assert_eq!(needs(&list(most + 1)), Err(Problem::TooManyNeeds));
        let huge = format!("[{}]", ",".repeat(100_000));
        assert_eq!(needs(&huge), Err(Problem::TooManyNeeds));
    }

    fn goal(value: &str) -> Result<Option<String>, Problem> {
        let text = format!("---\nstatus: open\n{value}---\n# T\n");
        let issues = parse_all([("0001-a.md", text)]).map_err(|e| e.problem)?;
        Ok(issues[0].goal.clone())
    }

    #[test]
    fn goal_names_the_goal_it_works_towards() {
        assert_eq!(goal("goal: spec::Right \n"), Ok(Some("spec::Right".into())));
        assert_eq!(goal(""), Ok(None));
        let longest = "g".repeat(LONGEST_GOAL);
        assert_eq!(
            goal(&format!("goal: {longest}\n")),
            Ok(Some(longest.clone()))
        );
        for bad in [
            "",
            "spec::A spec::B",
            "a\u{202e}b",
            "a\u{7}b",
            &format!("{longest}g"),
        ] {
            let value = format!("goal: {bad}\n");
            assert_eq!(goal(&value), Err(Problem::BadGoal(bad.into())), "{bad:?}");
        }
        assert_eq!(
            goal("goal: a\ngoal: b\n"),
            Err(Problem::RepeatedKey("goal".into()))
        );
    }

    fn parsed(front_matter: &str) -> Result<Issue, Problem> {
        let text = format!("---\n{front_matter}---\n# T\n");
        let issues = parse_all([("0001-a.md", text)]).map_err(|e| e.problem)?;
        Ok(issues[0].clone())
    }

    #[test]
    fn a_dropped_issue_says_why_and_is_closed_like_a_done_one() {
        let dropped = parsed("status: dropped\nwhy: serves no section \n").unwrap();
        let why = "serves no section".to_owned();
        assert_eq!(dropped.status, Status::Dropped { why });
        assert_eq!(format!("{:8}|", dropped.status), "dropped |");
        let closed = [Status::Open, Status::Doing, Status::Done, dropped.status]
            .map(|status| status.is_closed());
        assert_eq!(closed, [false, false, true, true]);
        for no_why in ["status: dropped\n", "status: dropped\nwhy:\n"] {
            assert_eq!(parsed(no_why), Err(Problem::NoWhy), "{no_why}");
        }
        for status in ["open", "doing", "done"] {
            let text = format!("status: {status}\nwhy: x\n");
            let problem = Problem::WhyNotDropped(status.into());
            assert_eq!(parsed(&text), Err(problem));
        }
        assert_eq!(
            parsed("status: dropped\nwhy: a\nwhy: b\n"),
            Err(Problem::RepeatedKey("why".into()))
        );
    }

    #[test]
    fn roadmap_names_the_section_it_serves_by_its_key() {
        let issue = parsed("status: open\nroadmap: decks \n").unwrap();
        assert_eq!(issue.roadmap, Some("decks".parse().unwrap()));
        assert_eq!(parsed("status: open\n").unwrap().roadmap, None);
        for bad in ["", "Decks", "decks bus", "#decks"] {
            let text = format!("status: open\nroadmap: {bad}\n");
            let problem = Problem::BadSection(roadmap::BadKey(bad.into()));
            assert_eq!(parsed(&text), Err(problem), "{bad}");
        }
        let problem = parsed("status: open\nroadmap: X\n").unwrap_err();
        assert!(
            problem
                .to_string()
                .starts_with("`roadmap:` must name one section of the roadmap: "),
            "{problem}"
        );
    }

    #[test]
    fn a_key_is_given_once() {
        for (text, key) in [
            (
                "---\nstatus: open\nneeds: [1]\nneeds: [2]\n---\n# T\n",
                "needs",
            ),
            (
                "---\nstatus: open\nneeds: [1]\nneeds: []\n---\n# T\n",
                "needs",
            ),
            ("---\nstatus: open\nstatus: done\n---\n# T\n", "status"),
        ] {
            assert_eq!(
                problem("0001-a.md", text),
                Problem::RepeatedKey(key.into()),
                "{text}"
            );
        }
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
