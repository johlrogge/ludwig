//! A repo's goals on its deck: the open ones as a tree, the done ones as a count, and the
//! goal of the issue its session is doing. Derived from the files at each look, never
//! stored.

use std::collections::BTreeSet;

use goals::{Fresh, Goal, Ledger, State, Target};
use issue::{Shelf, Status};
use serde::Serialize;

/// How many of a goal's next nodes are shown.
pub const NEXT_SHOWN: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Goals {
    /// It has none to read: "not on the list", "no goals file".
    None { why: String },
    /// Before the first look.
    Unread,
    /// Names the file.
    Bad { problem: String },
    Read {
        fresh: Freshness,
        /// Its goals that are done, of all.
        done: usize,
        total: usize,
        /// Its open goals that no open goal names, each with the open goals it names.
        open: Vec<GoalNode>,
        /// The goal of the issue that it is doing, if that names one.
        marked: Option<Marked>,
    },
}

/// Whether the goals come from the run that each target's findings record is of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Freshness {
    Fresh,
    /// Why not, for each target that isn't, such as "no source (tests/spec.goals)".
    NotFresh {
        why: String,
    },
}

/// An open goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalNode {
    pub name: String,
    pub title: String,
    pub rank: u32,
    /// How many nodes under it don't pass.
    pub open: u32,
    /// The failing nodes behind it.
    pub failing: Vec<String>,
    /// Its first [`NEXT_SHOWN`] next nodes, hottest first.
    pub next: Vec<NextNode>,
    /// Whether it is the marked goal.
    pub marked: bool,
    /// Whether it is shown, with its subgoals, earlier in the tree: several goals name it.
    pub again: bool,
    /// The open goals it names, in its order; none when `again`.
    pub subgoals: Vec<GoalNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NextNode {
    pub name: String,
    pub title: String,
    pub kind: String,
    pub state: String,
    pub rank: u32,
}

/// The goal that the repo's work is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Marked {
    /// One of its goals, open or done.
    Known { name: String, title: String },
    /// A name that none of its goals has: shown, never dropped.
    Unknown { name: String },
}

/// From the latest look: `None` if the repo isn't listed, `Some(None)` before a look.
pub fn goals_of(ledger: Option<Option<&Ledger>>, issues: Option<&Shelf>) -> Goals {
    let targets = match ledger {
        None => {
            let why = "not on the list".into();
            return Goals::None { why };
        }
        Some(None) => return Goals::Unread,
        Some(Some(Ledger::NoFile)) => {
            let why = "no goals file".into();
            return Goals::None { why };
        }
        Some(Some(Ledger::Bad(problem))) => {
            let problem = problem.clone();
            return Goals::Bad { problem };
        }
        Some(Some(Ledger::Read(targets))) => targets,
    };
    let all = || targets.iter().flat_map(|target| &target.goals);
    let marked = doing_goal(issues).map(|name| match all().find(|goal| goal.name == name) {
        Some(goal) => Marked::Known {
            name: name.to_owned(),
            title: goal.title.clone(),
        },
        None => Marked::Unknown {
            name: name.to_owned(),
        },
    });
    let marked_name = marked.as_ref().map(|marked| match marked {
        Marked::Known { name, .. } | Marked::Unknown { name } => name.as_str(),
    });
    let open = targets.iter().flat_map(|target| tree(target, marked_name));
    Goals::Read {
        fresh: freshness(targets),
        done: all().filter(|goal| goal.state == State::Done).count(),
        total: all().count(),
        open: open.collect(),
        marked,
    }
}

/// The goal of the first issue, by number, that is being done and names one.
fn doing_goal(issues: Option<&Shelf>) -> Option<&str> {
    let Some(Shelf::Read(issues)) = issues else {
        return None;
    };
    let mut doing = issues.iter().filter(|issue| issue.status == Status::Doing);
    doing.find_map(|issue| issue.goal.as_deref())
}

fn freshness(targets: &[Target]) -> Freshness {
    let stale: Vec<_> = targets
        .iter()
        .filter_map(|target| match target.fresh {
            Fresh::Fresh => None,
            Fresh::NotFresh(why) => Some(format!("{why} (tests/{}.goals)", target.name)),
        })
        .collect();
    if stale.is_empty() {
        Freshness::Fresh
    } else {
        let why = stale.join("; ");
        Freshness::NotFresh { why }
    }
}

/// The target's open goals that no open goal of it names, in the goals' order; then any
/// open goal not shown under those.
fn tree(target: &Target, marked: Option<&str>) -> Vec<GoalNode> {
    let open = |name: &str| {
        let goal = target.goals.iter().find(|goal| goal.name == name);
        goal.filter(|goal| goal.state == State::Open)
    };
    let roots = target.goals.iter().filter(|goal| {
        goal.state == State::Open && !goal.parents.iter().any(|parent| open(parent).is_some())
    });
    let mut shown = BTreeSet::new();
    let mut nodes = Vec::new();
    for goal in roots {
        nodes.push(node(goal, &open, marked, &mut shown));
    }
    // Those that only open goals name and that aren't shown yet: in a cycle, or named by
    // a goal that doesn't list it.
    let open_goals = target.goals.iter().filter(|goal| goal.state == State::Open);
    for goal in open_goals {
        if !shown.contains(goal.name.as_str()) {
            nodes.push(node(goal, &open, marked, &mut shown));
        }
    }
    nodes
}

/// A goal and, the first time it is shown, its open subgoals: a goal is shown in full once,
/// so neither a cycle nor many paths to it make the tree grow without end.
fn node<'a>(
    goal: &'a Goal,
    open: &impl Fn(&str) -> Option<&'a Goal>,
    marked: Option<&str>,
    shown: &mut BTreeSet<&'a str>,
) -> GoalNode {
    let again = !shown.insert(&goal.name);
    let subgoals = if again {
        Vec::new()
    } else {
        let subgoals = goal.subgoals.iter().filter_map(|name| open(name));
        let subgoals: Vec<_> = subgoals.collect();
        let nodes = subgoals
            .into_iter()
            .map(|sub| node(sub, open, marked, shown));
        nodes.collect()
    };
    let next = goal.next.iter().take(NEXT_SHOWN).map(|next| NextNode {
        name: next.name.clone(),
        title: next.title.clone(),
        kind: next.kind.clone(),
        state: next.state.clone(),
        rank: next.rank,
    });
    GoalNode {
        name: goal.name.clone(),
        title: goal.title.clone(),
        rank: goal.rank,
        open: goal.open,
        failing: goal.failing.clone(),
        next: next.collect(),
        marked: marked == Some(goal.name.as_str()),
        again,
        subgoals,
    }
}

#[cfg(test)]
mod tests {
    use goals::{Next, Stale};

    use super::*;

    fn goal(name: &str, state: State, parents: &[&str], subgoals: &[&str]) -> Goal {
        let names = |names: &[&str]| names.iter().map(|n| format!("spec::{n}")).collect();
        let next = (1..=4).map(|rank| Next {
            name: format!("spec::n{rank}"),
            title: format!("N{rank}"),
            kind: "claim".into(),
            state: "todo".into(),
            rank,
        });
        Goal {
            name: format!("spec::{name}"),
            title: name.into(),
            rank: 0,
            parents: names(parents),
            subgoals: names(subgoals),
            state,
            open: u32::from(state == State::Open),
            failing: vec![],
            prose: String::new(),
            next: next.collect(),
        }
    }

    use State::{Done, Open};

    /// Top names Left and Right, which both name Shared; Old is done.
    fn target(fresh: Fresh) -> Target {
        Target {
            name: "spec".into(),
            goals: vec![
                goal("Top", Open, &[], &["Left", "Right", "Old"]),
                goal("Left", Open, &["Top"], &["Shared"]),
                goal("Right", Open, &["Top"], &["Shared"]),
                goal("Shared", Open, &["Left", "Right"], &[]),
                goal("Old", Done, &["Top"], &[]),
                goal("Alone", Open, &[], &[]),
            ],
            fresh,
        }
    }

    fn issues(goal: Option<&str>) -> Shelf {
        let goal = goal
            .map(|goal| format!("goal: {goal}\n"))
            .unwrap_or_default();
        let doing = format!("---\nstatus: doing\n{goal}---\n# Doing\n");
        let open = "---\nstatus: open\ngoal: spec::Alone\n---\n# Open\n";
        Shelf::Read(issue::parse_all([("0001-a.md", open), ("0002-b.md", &doing)]).unwrap())
    }

    /// The names of the tree, depth first, with `+` for a goal shown again and `*` for the
    /// marked one.
    fn names(nodes: &[GoalNode]) -> Vec<String> {
        let mut names = Vec::new();
        for node in nodes {
            let mark = match (node.again, node.marked) {
                (true, _) => "+",
                (false, true) => "*",
                (false, false) => "",
            };
            names.push(format!("{}{mark}", node.title));
            names.extend(names_of(&node.subgoals));
        }
        names
    }

    fn names_of(nodes: &[GoalNode]) -> Vec<String> {
        names(nodes)
            .into_iter()
            .map(|name| format!("-{name}"))
            .collect()
    }

    fn read(
        ledger: &Ledger,
        issues: Option<&Shelf>,
    ) -> (Freshness, usize, usize, Vec<String>, Option<Marked>) {
        match goals_of(Some(Some(ledger)), issues) {
            Goals::Read {
                fresh,
                done,
                total,
                open,
                marked,
            } => (fresh, done, total, names(&open), marked),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_open_goals_are_a_tree_and_the_done_ones_a_count() {
        let ledger = Ledger::Read(vec![target(Fresh::Fresh)]);
        let (fresh, done, total, tree, marked) = read(&ledger, None);
        assert_eq!((fresh, done, total, marked), (Freshness::Fresh, 1, 6, None));
        assert_eq!(
            tree,
            ["Top", "-Left", "--Shared", "-Right", "--Shared+", "Alone"]
        );
    }

    #[test]
    fn a_goal_shows_its_first_next_nodes() {
        let ledger = Ledger::Read(vec![target(Fresh::Fresh)]);
        let Goals::Read { open, .. } = goals_of(Some(Some(&ledger)), None) else {
            panic!("not read");
        };
        let next: Vec<_> = open[0].next.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(next, ["N1", "N2", "N3"]);
    }

    #[test]
    fn the_goal_of_the_issue_being_done_is_marked() {
        let ledger = Ledger::Read(vec![target(Fresh::Fresh)]);
        let shelf = issues(Some("spec::Shared"));
        let (.., tree, marked) = read(&ledger, Some(&shelf));
        let known = Marked::Known {
            name: "spec::Shared".into(),
            title: "Shared".into(),
        };
        assert_eq!(marked, Some(known));
        assert_eq!(tree[2], "--Shared*");

        let (.., marked) = read(&ledger, Some(&issues(Some("spec::Old"))));
        assert!(matches!(marked, Some(Marked::Known { title, .. }) if title == "Old"));
        assert_eq!(read(&ledger, Some(&issues(None))).4, None);
    }

    #[test]
    fn a_goal_that_isnt_there_is_marked_unknown_not_dropped() {
        let ledger = Ledger::Read(vec![target(Fresh::Fresh)]);
        let (.., tree, marked) = read(&ledger, Some(&issues(Some("spec::Gone"))));
        let name = "spec::Gone".into();
        assert_eq!(marked, Some(Marked::Unknown { name }));
        assert!(tree.iter().all(|name| !name.contains('*')), "{tree:?}");
    }

    #[test]
    fn each_target_that_isnt_fresh_says_why() {
        let mut other = target(Fresh::NotFresh(Stale::NoSource));
        other.name = "roadmap".into();
        let ledger = Ledger::Read(vec![other, target(Fresh::NotFresh(Stale::OtherRun))]);
        let (fresh, done, total, ..) = read(&ledger, None);
        let why = "no source (tests/roadmap.goals); another run than the record (tests/spec.goals)";
        assert_eq!(fresh, Freshness::NotFresh { why: why.into() });
        assert_eq!((done, total), (2, 12));
    }

    #[test]
    fn a_cycle_is_shown_once_even_without_a_root() {
        let target = Target {
            name: "spec".into(),
            goals: vec![
                goal("A", Open, &["B"], &["B"]),
                goal("B", Open, &["A"], &["A"]),
                goal("C", Open, &[], &["A"]),
            ],
            fresh: Fresh::Fresh,
        };
        let (.., tree, _) = read(&Ledger::Read(vec![target.clone()]), None);
        assert_eq!(tree, ["C", "-A", "--B", "---A+"]);
        let mut alone = target;
        alone.goals.pop();
        let (.., tree, _) = read(&Ledger::Read(vec![alone]), None);
        assert_eq!(tree, ["A", "-B", "--A+"]);
    }

    #[test]
    fn without_goals_to_read_it_says_why() {
        let none = |why: &str| Goals::None { why: why.into() };
        assert_eq!(goals_of(None, None), none("not on the list"));
        assert_eq!(goals_of(Some(None), None), Goals::Unread);
        assert_eq!(
            goals_of(Some(Some(&Ledger::NoFile)), None),
            none("no goals file")
        );
        let bad = Ledger::Bad("tests/spec.goals: x".into());
        let problem = "tests/spec.goals: x".into();
        assert_eq!(goals_of(Some(Some(&bad)), None), Goals::Bad { problem });
    }
}
