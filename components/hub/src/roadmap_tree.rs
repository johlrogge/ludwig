//! A repo's roadmap on its deck: its sections in plan order, each with how many of the
//! issues tied to it are done and its issues still open, then the open issues that aren't
//! tied to a section, as hints for the product owner. Derived from the files at each look,
//! never stored.
//!
//! The files are the repo's, so what is shown is bounded: at most
//! [`roadmap::MOST_SECTIONS`] sections and [`MOST_ISSUES`] issues, saying so when cut, and
//! every title at most [`LONGEST_TEXT`](crate::LONGEST_TEXT) characters. The counts are
//! never cut.

use std::collections::HashMap;

use issue::{Issue, IssueNumber, Shelf, Status};
use roadmap::Plan;
use serde::Serialize;

use crate::decks::Stage;
use crate::goal_tree::short;

/// The most issues that a deck's roadmap lists, in its sections and hints together.
pub const MOST_ISSUES: usize = 200;

/// What is known of a repo's roadmap: with the issues as a look finds them, `Tied`, or as
/// its deck shows them, with their cards' stages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Roadmap<I = Staged> {
    /// It has none to read: "not on the list", "no roadmap".
    None { why: String },
    /// Before the first look.
    Unread,
    /// Names the file.
    Bad { problem: String },
    /// Its sections, in plan order, but nothing of its issues: they can't be read, so
    /// what is tied to what can't be told. The deck names the problem with them.
    IssuesBad { sections: Vec<Heading> },
    #[serde(rename_all = "camelCase")]
    Read {
        /// In plan order.
        sections: Vec<Section<I>>,
        /// Of the issues tied to its sections, those done, of all but the dropped ones.
        done: usize,
        total: usize,
        /// How many open issues name no section, or one it doesn't have.
        not_tied: usize,
        /// The open issues that name a section it doesn't have: shown, never dropped.
        unknown: Vec<Misnamed<I>>,
        /// The open issues that name no section.
        untied: Vec<I>,
        /// Why not every open issue is listed, such as "more than 200 issues".
        cut: Option<String>,
    },
}

/// A section of the roadmap, without its issues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Heading {
    pub key: String,
    pub title: String,
}

/// A section of the roadmap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Section<I> {
    pub key: String,
    pub title: String,
    /// Of the issues tied to it, those done, of all but the dropped ones.
    pub done: usize,
    pub total: usize,
    pub dropped: usize,
    /// Its open issues, by number.
    pub issues: Vec<I>,
}

/// An open issue that names a section the roadmap doesn't have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Misnamed<I> {
    /// The key it names.
    pub section: String,
    #[serde(flatten)]
    pub issue: I,
}

/// An open issue, as a look finds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tied {
    pub number: IssueNumber,
    pub title: String,
}

/// An open issue on a deck, with the stage of its card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Staged {
    pub number: IssueNumber,
    pub title: String,
    pub stage: Stage,
}

/// What a look found, as the deck shows it but for the stages. Once per look: the deck
/// keeps this, never the plan.
pub fn fold(plan: &Plan, issues: &Shelf) -> Roadmap<Tied> {
    let sections = match plan {
        Plan::NoFile => {
            let why = "no roadmap".into();
            return Roadmap::None { why };
        }
        Plan::Bad(problem) => {
            let problem = problem.clone();
            return Roadmap::Bad { problem };
        }
        Plan::Read(sections) => &sections[..sections.len().min(roadmap::MOST_SECTIONS)],
    };
    let issues = match issues {
        Shelf::Read(issues) => issues.as_slice(),
        Shelf::NoDir => &[],
        Shelf::Bad(_) => {
            let sections = sections.iter().map(|section| Heading {
                key: section.key.to_string(),
                title: short(&section.title),
            });
            let sections = sections.collect();
            return Roadmap::IssuesBad { sections };
        }
    };
    let places: HashMap<&str, usize> = sections
        .iter()
        .enumerate()
        .map(|(place, section)| (section.key.as_str(), place))
        .collect();
    let mut tied: Vec<Vec<&Issue>> = vec![Vec::new(); sections.len()];
    let mut unknown = Vec::new();
    let mut untied = Vec::new();
    for issue in issues {
        let key = issue.roadmap.as_ref().map(|key| key.as_str());
        match (key, key.and_then(|key| places.get(key))) {
            (_, Some(&place)) => tied[place].push(issue),
            _ if issue.status.is_closed() => {}
            (Some(key), None) => unknown.push((key, issue)),
            (None, None) => untied.push(issue),
        }
    }
    let mut budget = Budget {
        left: MOST_ISSUES,
        cut: false,
    };
    let shown: Vec<Section<Tied>> = sections
        .iter()
        .zip(&tied)
        .map(|(section, tied)| {
            let count = |of: fn(&Status) -> bool| tied.iter().filter(|i| of(&i.status)).count();
            let dropped = count(|s| matches!(s, Status::Dropped { .. }));
            let open = tied.iter().filter(|issue| !issue.status.is_closed());
            Section {
                key: section.key.to_string(),
                title: short(&section.title),
                done: count(|s| *s == Status::Done),
                total: tied.len() - dropped,
                dropped,
                issues: open.filter_map(|issue| budget.take(issue)).collect(),
            }
        })
        .collect();
    let not_tied = unknown.len() + untied.len();
    let unknown: Vec<_> = unknown
        .into_iter()
        .filter_map(|(key, issue)| {
            let issue = budget.take(issue)?;
            let section = short(key);
            Some(Misnamed { section, issue })
        })
        .collect();
    let untied: Vec<_> = untied.into_iter().filter_map(|i| budget.take(i)).collect();
    let cut = budget
        .cut
        .then(|| format!("more than {MOST_ISSUES} issues"));
    Roadmap::Read {
        done: shown.iter().map(|section| section.done).sum(),
        total: shown.iter().map(|section| section.total).sum(),
        sections: shown,
        not_tied,
        unknown,
        untied,
        cut,
    }
}

/// How many more issues may be listed, in the order they are shown.
struct Budget {
    left: usize,
    /// Whether one didn't fit.
    cut: bool,
}

impl Budget {
    /// `None` once none fits.
    fn take(&mut self, issue: &Issue) -> Option<Tied> {
        if self.left == 0 {
            self.cut = true;
            return None;
        }
        self.left -= 1;
        Some(Tied {
            number: issue.number,
            title: short(&issue.title),
        })
    }
}

impl Roadmap<Tied> {
    /// As the deck shows it: each open issue with the stage of its card, which every open
    /// issue has.
    pub fn staged(&self, stage: impl Fn(IssueNumber) -> Option<Stage>) -> Roadmap<Staged> {
        let staged = |tied: &Tied| {
            Some(Staged {
                number: tied.number,
                title: tied.title.clone(),
                stage: stage(tied.number)?,
            })
        };
        match self {
            Roadmap::None { why } => Roadmap::None { why: why.clone() },
            Roadmap::Unread => Roadmap::Unread,
            Roadmap::Bad { problem } => Roadmap::Bad {
                problem: problem.clone(),
            },
            Roadmap::IssuesBad { sections } => Roadmap::IssuesBad {
                sections: sections.clone(),
            },
            Roadmap::Read {
                sections,
                done,
                total,
                not_tied,
                unknown,
                untied,
                cut,
            } => Roadmap::Read {
                sections: sections
                    .iter()
                    .map(|section| Section {
                        key: section.key.clone(),
                        title: section.title.clone(),
                        done: section.done,
                        total: section.total,
                        dropped: section.dropped,
                        issues: section.issues.iter().filter_map(staged).collect(),
                    })
                    .collect(),
                done: *done,
                total: *total,
                not_tied: *not_tied,
                unknown: unknown
                    .iter()
                    .filter_map(|misnamed| {
                        let section = misnamed.section.clone();
                        let issue = staged(&misnamed.issue)?;
                        Some(Misnamed { section, issue })
                    })
                    .collect(),
                untied: untied.iter().filter_map(staged).collect(),
                cut: cut.clone(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "# Plan\n\n## Decks show work {#decks}\n\n## The bus {#bus}\n";

    fn plan(text: &str) -> Plan {
        Plan::Read(roadmap::parse(text).unwrap())
    }

    /// Issues as `(number, front matter after status, title)`.
    fn shelf(issues: &[(u32, &str, &str)]) -> Shelf {
        let files: Vec<_> = issues
            .iter()
            .map(|(n, front, title)| {
                let text = format!("---\nstatus: {front}\n---\n# {title}\n");
                (format!("{n:04}-x.md"), text)
            })
            .collect();
        Shelf::Read(issue::parse_all(files).unwrap())
    }

    fn tied(n: u32, title: &str) -> Tied {
        Tied {
            number: n.to_string().parse().unwrap(),
            title: title.into(),
        }
    }

    #[test]
    fn sections_come_in_plan_order_with_their_open_issues_and_counts() {
        let issues = shelf(&[
            (1, "done\nroadmap: bus", "Kick bike bus"),
            (2, "open\nroadmap: decks", "Cards"),
            (3, "doing\nroadmap: decks", "Goals"),
            (4, "done\nroadmap: decks", "Decks"),
            (5, "dropped\nwhy: stale\nroadmap: decks", "Old"),
            (6, "open\nroadmap: gone", "Orphan"),
            (7, "open", "Loose"),
            (8, "done", "Old loose"),
            (9, "dropped\nwhy: x\nroadmap: gone", "Old orphan"),
        ]);
        let Roadmap::Read {
            sections,
            done,
            total,
            not_tied,
            unknown,
            untied,
            cut,
        } = fold(&plan(PLAN), &issues)
        else {
            panic!("not read");
        };
        let counts: Vec<_> = sections
            .iter()
            .map(|s| (s.key.as_str(), s.title.as_str(), s.done, s.total, s.dropped))
            .collect();
        assert_eq!(
            counts,
            [
                ("decks", "Decks show work", 1, 3, 1),
                ("bus", "The bus", 1, 1, 0)
            ]
        );
        assert_eq!(sections[0].issues, [tied(2, "Cards"), tied(3, "Goals")]);
        assert_eq!(sections[1].issues, []);
        assert_eq!((done, total, not_tied), (2, 4, 2));
        let orphan = Misnamed {
            section: "gone".into(),
            issue: tied(6, "Orphan"),
        };
        assert_eq!(unknown, [orphan], "closed ones give no hint");
        assert_eq!(untied, [tied(7, "Loose")]);
        assert_eq!(cut, None);
    }

    #[test]
    fn no_roadmap_shows_nothing_and_a_bad_one_is_named() {
        let issues = shelf(&[(1, "open", "Loose")]);
        let why = "no roadmap".into();
        assert_eq!(fold(&Plan::NoFile, &issues), Roadmap::None { why });
        let problem = "ROADMAP.md: line 1: x".to_owned();
        assert_eq!(
            fold(&Plan::Bad(problem.clone()), &issues),
            Roadmap::Bad { problem }
        );
        let Roadmap::Read { sections, .. } = fold(&plan(PLAN), &Shelf::NoDir) else {
            panic!("not read");
        };
        assert_eq!(sections.len(), 2, "a roadmap without issues still shows");
        let bad = Shelf::Bad("issues/0007-x.md: missing the title".into());
        let heading = |key: &str, title: &str| Heading {
            key: key.into(),
            title: title.into(),
        };
        assert_eq!(
            fold(&plan(PLAN), &bad),
            Roadmap::IssuesBad {
                sections: vec![
                    heading("decks", "Decks show work"),
                    heading("bus", "The bus")
                ]
            },
            "no counts, as if nothing were tied"
        );
        let json = serde_json::to_value(fold(&plan(PLAN), &bad).staged(|_| None)).unwrap();
        assert_eq!(json["state"], "issuesBad");
    }

    #[test]
    fn at_most_200_issues_are_listed_and_the_counts_are_never_cut() {
        let mut many: Vec<(u32, String, String)> = (1..=150)
            .map(|n| (n, "open\nroadmap: decks".into(), format!("I{n}")))
            .collect();
        many.extend((151..=260).map(|n| (n, "open".into(), "t".repeat(300))));
        let many: Vec<_> = many
            .iter()
            .map(|(n, f, t)| (*n, f.as_str(), t.as_str()))
            .collect();
        let Roadmap::Read {
            sections,
            not_tied,
            untied,
            cut,
            ..
        } = fold(&plan(PLAN), &shelf(&many))
        else {
            panic!("not read");
        };
        assert_eq!(sections[0].issues.len(), 150);
        assert_eq!(untied.len(), 50);
        assert_eq!(not_tied, 110);
        assert_eq!(cut.as_deref(), Some("more than 200 issues"));
        assert_eq!(untied[0].title.chars().count(), crate::LONGEST_TEXT + 1);
        assert!(untied[0].title.ends_with('…'));

        let exactly: Vec<_> = many.into_iter().take(200).collect();
        let Roadmap::Read { cut, .. } = fold(&plan(PLAN), &shelf(&exactly)) else {
            panic!("not read");
        };
        assert_eq!(cut, None, "200 is not more than 200");
    }

    #[test]
    fn the_deck_shows_each_open_issue_with_the_stage_of_its_card() {
        let issues = shelf(&[(2, "open\nroadmap: decks", "Cards"), (7, "open", "Loose")]);
        let staged = fold(&plan(PLAN), &issues).staged(|_| Some(Stage::Next));
        let Roadmap::Read {
            sections, untied, ..
        } = staged
        else {
            panic!("not read");
        };
        assert_eq!(sections[0].issues[0].stage, Stage::Next);
        assert_eq!(untied[0].title, "Loose");
        let json = serde_json::to_value(&untied[0]).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"number": 7, "title": "Loose", "stage": {"state": "next"}})
        );
    }
}
