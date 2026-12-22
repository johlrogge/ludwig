//! A repo's goals, as mikado-test leaves them committed in its `tests/` directory: for each
//! spec target, `<target>.goals`, the output of `--emit goals-json` (version 1), next to
//! `<target>.findings`, the record of its latest run. Nothing is run: [`parse_goals`] and
//! [`parse_record`] read text, and [`read`] reads a repo's files through [`GoalFiles`].
//!
//! The goals are fresh only while they come from the run that the record is of: their
//! header's `source` is the record's `source`. Whether either matches the code is not told.

mod files;

use std::fmt;

use serde::Deserialize;
use serde_json::Value;

pub use files::{DirFiles, GoalFiles, MOST, MOST_FILES, MemoryFiles, Named, read};

/// What is known of a repo's goals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ledger {
    /// No `tests/<target>.goals` file.
    NoFile,
    /// What can't be read or parsed, naming the file, such as `tests/spec.goals: …`.
    Bad(String),
    /// Its targets with goals, by name.
    Read(Vec<Target>),
}

/// A spec target's goals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    /// In the goals' order.
    pub goals: Vec<Goal>,
    pub fresh: Fresh,
}

/// Whether a target's goals come from the run that its findings record is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fresh {
    Fresh,
    NotFresh(Stale),
}

/// Why goals are not fresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stale {
    /// The record is of the target named, or names none: it was copied or renamed, and
    /// doesn't tell of this target's run (mikado-test's ADR-026).
    OtherTarget(Option<String>),
    /// The goals and the record name different sources.
    OtherRun,
    /// There is no `<target>.findings`.
    NoRecord,
    /// The goals, or the record, name no source.
    NoSource,
}

impl fmt::Display for Stale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stale::OtherTarget(Some(other)) => write!(f, "the record is of target `{other}`"),
            Stale::OtherTarget(None) => f.write_str("the record names no target"),
            Stale::OtherRun => f.write_str("another run than the record"),
            Stale::NoRecord => f.write_str("no record"),
            Stale::NoSource => f.write_str("no source"),
        }
    }
}

/// Whether the goals of `target` come from the run that `record` is of; `None` if there
/// is no record. As mikado-test reads a record: whether there is one, its target, then its
/// source.
pub fn freshness(goals: &Goals, record: Option<&Record>, target: &str) -> Fresh {
    let Some(record) = record else {
        return Fresh::NotFresh(Stale::NoRecord);
    };
    if record.target.as_deref() != Some(target) {
        return Fresh::NotFresh(Stale::OtherTarget(record.target.clone()));
    }
    let stale = match (&goals.source, &record.source) {
        (Some(goals), Some(record)) if goals == record => return Fresh::Fresh,
        (Some(_), Some(_)) => Stale::OtherRun,
        (None, _) | (_, None) => Stale::NoSource,
    };
    Fresh::NotFresh(stale)
}

/// A goal line of version 1.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Goal {
    /// Its full module path, such as `spec::Right`.
    pub name: String,
    pub title: String,
    /// Its place in the goals' order, from 1.
    pub rank: u32,
    pub parents: Vec<String>,
    pub subgoals: Vec<String>,
    pub state: State,
    /// How many nodes under it don't pass.
    pub open: u32,
    /// The failing nodes behind it, sorted.
    pub failing: Vec<String>,
    pub prose: String,
    /// The frontier nodes it is the nearest goal of, hottest first.
    pub next: Vec<Next>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Done,
    Open,
}

/// A node that ran and didn't pass.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Next {
    pub name: String,
    pub title: String,
    /// `goal`, `example`, `claim`, `case` or `foreign`.
    pub kind: String,
    /// `failing` or `todo`.
    pub state: String,
    /// Its place among all frontier nodes, from 1.
    pub rank: u32,
}

/// What a `<target>.goals` file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goals {
    /// The fingerprint of the source that the run was of, if the header names one.
    pub source: Option<String>,
    pub goals: Vec<Goal>,
}

/// The format and version of the goals lines that are read.
const FORMAT: &str = "mikado-test goals";
const VERSION: u64 = 1;

/// The lines of `--emit goals-json`: a header, then a line per goal. Members and line
/// types that version 1 doesn't have are skipped; another version is refused.
pub fn parse_goals(text: &str) -> Result<Goals, String> {
    let mut lines = text.lines().enumerate().map(|(i, line)| (i + 1, line));
    let (_, first) = lines.next().ok_or("empty, without a header")?;
    let header = object(first).map_err(|e| format!("line 1: {e}"))?;
    let member = |name| header.get(name).and_then(Value::as_str);
    if member("type") != Some("header") || member("format") != Some(FORMAT) {
        return Err(format!("line 1: not a header of {FORMAT}"));
    }
    match header.get("version").and_then(Value::as_u64) {
        Some(VERSION) => {}
        Some(other) => {
            let error = format!("line 1: unknown version {other}: Ludwig reads {VERSION}");
            return Err(error);
        }
        None => return Err("line 1: the header has no version".into()),
    }
    let source = match header.get("source") {
        None => None,
        Some(Value::String(source)) => Some(source.clone()),
        Some(_) => return Err("line 1: `source` is not a string".into()),
    };
    let mut goals = Vec::new();
    for (number, line) in lines {
        let at = |e: String| format!("line {number}: {e}");
        let line = object(line).map_err(at)?;
        if line.get("type").and_then(Value::as_str) == Some("goal") {
            let goal = Goal::deserialize(Value::Object(line));
            goals.push(goal.map_err(|e| at(e.to_string()))?);
        }
    }
    Ok(Goals { source, goals })
}

/// One JSON object.
fn object(line: &str) -> Result<serde_json::Map<String, Value>, String> {
    match serde_json::from_str(line) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err("not a JSON object".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// What the header of a `<target>.findings` record says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// Its `target` line: the spec target that it is the record of, if it names one.
    pub target: Option<String>,
    /// Its `source` line's fingerprint, if it has one.
    pub source: Option<String>,
}

/// The header of a findings record, version 1: the lines up to the first blank one.
pub fn parse_record(text: &str) -> Result<Record, String> {
    let mut header = text.lines().take_while(|line| !line.trim().is_empty());
    match header
        .next()
        .and_then(|first| first.strip_prefix("mikado-test findings "))
    {
        Some("1") => {}
        Some(other) => return Err(format!("line 1: unknown version {other}: Ludwig reads 1")),
        None => return Err("not a record of mikado-test findings".into()),
    }
    let (mut of, mut source) = (None, None);
    for line in header {
        let value = |key| {
            line.strip_prefix(key)
                .map(str::trim)
                .filter(|v| !v.is_empty())
        };
        of = of.or_else(|| value("target "));
        source = source.or_else(|| value("source "));
    }
    Ok(Record {
        target: of.map(str::to_owned),
        source: source.map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = r#"{"type":"header","format":"mikado-test goals","version":1}"#;
    const RIGHT: &str = r#"{"type":"goal","name":"spec::Right","title":"Right","rank":4,"parents":["spec::Top"],"subgoals":["spec::Shared"],"state":"open","open":2,"failing":["spec::breaks"],"prose":"","next":[{"name":"spec::breaks","title":"Breaks","kind":"claim","state":"failing","rank":3}]}"#;

    #[test]
    fn the_readmes_goal_line_is_read() {
        let goals = parse_goals(&format!("{HEADER}\n{RIGHT}\n")).unwrap();
        assert_eq!(goals.source, None);
        assert_eq!(
            goals.goals,
            [Goal {
                name: "spec::Right".into(),
                title: "Right".into(),
                rank: 4,
                parents: vec!["spec::Top".into()],
                subgoals: vec!["spec::Shared".into()],
                state: State::Open,
                open: 2,
                failing: vec!["spec::breaks".into()],
                prose: String::new(),
                next: vec![Next {
                    name: "spec::breaks".into(),
                    title: "Breaks".into(),
                    kind: "claim".into(),
                    state: "failing".into(),
                    rank: 3,
                }],
            }]
        );
    }

    #[test]
    fn a_header_alone_has_no_goals_and_its_source_is_read() {
        let header =
            r#"{"type":"header","format":"mikado-test goals","version":1,"source":"7c9a"}"#;
        let goals = parse_goals(header).unwrap();
        assert_eq!(
            (goals.source.as_deref(), goals.goals.len()),
            (Some("7c9a"), 0)
        );
    }

    #[test]
    fn unknown_members_and_line_types_are_skipped() {
        let header = r#"{"type":"header","format":"mikado-test goals","version":1,"tier":"ci"}"#;
        let goal = RIGHT.replacen("{", r#"{"colour":"red","#, 1);
        let other = r#"{"type":"theme","name":"x"}"#;
        let goals = parse_goals(&format!("{header}\n{other}\n{goal}\n")).unwrap();
        assert_eq!(goals.goals.len(), 1);
    }

    #[test]
    fn another_version_or_format_is_refused() {
        let v2 = HEADER.replace(":1}", ":2}");
        assert_eq!(
            parse_goals(&v2),
            Err("line 1: unknown version 2: Ludwig reads 1".into())
        );
        let other = HEADER.replace("mikado-test goals", "other");
        assert_eq!(
            parse_goals(&other),
            Err("line 1: not a header of mikado-test goals".into())
        );
        assert_eq!(
            parse_goals(&format!("{RIGHT}\n")),
            Err("line 1: not a header of mikado-test goals".into())
        );
        assert_eq!(parse_goals(""), Err("empty, without a header".into()));
    }

    #[test]
    fn a_bad_line_is_named_by_its_number() {
        let missing = RIGHT.replace(r#""rank":4,"#, "");
        let error = parse_goals(&format!("{HEADER}\n{RIGHT}\n{missing}\n")).unwrap_err();
        assert!(error.starts_with("line 3: missing field `rank`"), "{error}");
        let word = RIGHT.replace(r#""state":"open""#, r#""state":"blocked""#);
        let error = parse_goals(&format!("{HEADER}\n{word}\n")).unwrap_err();
        assert!(
            error.starts_with("line 2: unknown variant `blocked`"),
            "{error}"
        );
        let error = parse_goals(&format!("{HEADER}\n[1]\n")).unwrap_err();
        assert_eq!(error, "line 2: not a JSON object");
        assert!(parse_goals(&format!("{HEADER}\n\n")).is_err());
    }

    const RECORD: &str = "mikado-test findings 1\ncrate thermostat 0.1.0\nsource 0123456789abcdef\ntarget spec\ntier quick\n\npassing  example  spec::livable\n";

    #[test]
    fn a_records_header_is_read() {
        let record = parse_record(RECORD).unwrap();
        let want = Record {
            target: Some("spec".into()),
            source: Some("0123456789abcdef".into()),
        };
        assert_eq!(record, want);
        let without = RECORD.replace("source 0123456789abcdef\n", "");
        assert_eq!(parse_record(&without).unwrap().source, None);
        let below = format!("{without}source 0123\n");
        assert_eq!(parse_record(&below).unwrap().source, None);
        assert_eq!(
            parse_record(&RECORD.replace("findings 1", "findings 2")),
            Err("line 1: unknown version 2: Ludwig reads 1".into())
        );
        assert_eq!(
            parse_record("passing  example  spec::livable\n"),
            Err("not a record of mikado-test findings".into())
        );
    }

    #[test]
    fn a_record_of_another_target_or_of_none_tells_nothing_of_this_ones_run() {
        let goals = Goals {
            source: Some("0123456789abcdef".into()),
            goals: vec![],
        };
        let record = parse_record(RECORD).unwrap();
        assert_eq!(freshness(&goals, Some(&record), "spec"), Fresh::Fresh);
        let copied = Stale::OtherTarget(Some("spec".into()));
        assert_eq!(
            freshness(&goals, Some(&record), "roadmap"),
            Fresh::NotFresh(copied.clone())
        );
        assert_eq!(copied.to_string(), "the record is of target `spec`");
        let none = parse_record(&RECORD.replace("target spec\n", "")).unwrap();
        let unnamed = Stale::OtherTarget(None);
        assert_eq!(
            freshness(&goals, Some(&none), "spec"),
            Fresh::NotFresh(unnamed.clone())
        );
        assert_eq!(unnamed.to_string(), "the record names no target");
    }

    #[test]
    fn goals_are_fresh_only_with_the_records_source() {
        let goals = |source: Option<&str>| Goals {
            source: source.map(str::to_owned),
            goals: vec![],
        };
        let record = |source: Option<&str>| Record {
            target: Some("spec".into()),
            source: source.map(str::to_owned),
        };
        let stale = Fresh::NotFresh;
        let a = Some("a");
        assert_eq!(freshness(&goals(a), Some(&record(a)), "spec"), Fresh::Fresh);
        let other = freshness(&goals(a), Some(&record(Some("b"))), "spec");
        assert_eq!(other, stale(Stale::OtherRun));
        assert_eq!(freshness(&goals(a), None, "spec"), stale(Stale::NoRecord));
        let none = freshness(&goals(a), Some(&record(None)), "spec");
        assert_eq!(none, stale(Stale::NoSource));
        let none = freshness(&goals(None), Some(&record(a)), "spec");
        assert_eq!(none, stale(Stale::NoSource));
        assert_eq!(
            freshness(&goals(None), None, "spec"),
            stale(Stale::NoRecord)
        );
        assert_eq!(Stale::OtherRun.to_string(), "another run than the record");
    }
}
