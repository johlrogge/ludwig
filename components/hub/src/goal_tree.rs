//! A repo's goals on its deck: the open ones as a tree, the done ones as a count, and the
//! goal of the issue its session is doing. Derived from the files at each look, never
//! stored.
//!
//! The files are the repo's, so the tree is bounded by what is shown, never by what they
//! say: each goal is shown in full once, a subgoal named twice once, and the tree is cut at
//! [`MOST_DEPTH`] levels, [`MOST_NODES`] goals or [`MOST_TEXT`] bytes of text, saying so.
//! Nothing here recurses deeper than [`MOST_DEPTH`].

use std::collections::{HashMap, HashSet};
use std::fmt;

use goals::{Fresh, Goal, Ledger, State, Target};
use issue::{Shelf, Status};
use serde::Serialize;

/// How many of a goal's next nodes are shown.
pub const NEXT_SHOWN: usize = 3;
/// How many of the failing nodes behind a goal are named.
pub const FAILING_SHOWN: usize = 5;
/// The most levels of goals that a tree shows.
pub const MOST_DEPTH: usize = 16;
/// The most goals that a deck's tree shows, those shown again included.
pub const MOST_NODES: usize = 300;
/// The most bytes of text that a deck's tree shows.
pub const MOST_TEXT: usize = 64 * 1024;
/// The most characters of any one text; a longer one ends in "…".
pub const LONGEST_TEXT: usize = 200;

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
        /// Its open goals that no open goal names, each with the open goals it names; then
        /// those that none of these reach.
        open: Vec<GoalNode>,
        /// Why the tree doesn't show every open goal, such as "more than 300 goals".
        cut: Option<String>,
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

/// An open goal in the tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum GoalNode {
    /// The first time it is shown.
    Goal(Shown),
    /// Shown with its subgoals earlier in the tree: several goals name it.
    Again { name: String, title: String },
}

/// An open goal, shown in full.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    pub name: String,
    pub title: String,
    pub rank: u32,
    /// How many nodes under it don't pass.
    pub open: u32,
    /// The first [`FAILING_SHOWN`] failing nodes behind it.
    pub failing: Vec<String>,
    /// How many more fail behind it.
    pub failing_more: usize,
    /// Its first [`NEXT_SHOWN`] next nodes, hottest first.
    pub next: Vec<NextNode>,
    /// Whether it is the marked goal.
    pub marked: bool,
    /// The open goals it names, each once, in its order.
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
            name: short(name),
            title: short(&goal.title),
        },
        None => Marked::Unknown { name: short(name) },
    });
    let mut budget = Budget::default();
    let mut open = Vec::new();
    for target in targets {
        open.extend(Tree::of(target, doing_goal(issues), &mut budget).nodes());
    }
    let cut: Vec<_> = budget.cuts().map(|cut| cut.to_string()).collect();
    Goals::Read {
        fresh: freshness(targets),
        done: all().filter(|goal| goal.state == State::Done).count(),
        total: all().count(),
        open,
        cut: (!cut.is_empty()).then(|| cut.join("; ")),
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
        .filter_map(|target| match &target.fresh {
            Fresh::Fresh => None,
            Fresh::NotFresh(why) => Some(format!("{why} (tests/{}.goals)", short(&target.name))),
        })
        .collect();
    if stale.is_empty() {
        Freshness::Fresh
    } else {
        let why = stale.join("; ");
        Freshness::NotFresh { why }
    }
}

/// At most [`LONGEST_TEXT`] characters of it.
fn short(text: &str) -> String {
    match text.char_indices().nth(LONGEST_TEXT) {
        None => text.to_owned(),
        Some((end, _)) => format!("{}…", &text[..end]),
    }
}

/// Why a tree doesn't show every open goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    Depth,
    Nodes,
    Text,
}

impl fmt::Display for Cut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Cut::Depth => write!(f, "deeper than {MOST_DEPTH} levels"),
            Cut::Nodes => write!(f, "more than {MOST_NODES} goals"),
            Cut::Text => write!(f, "more than {} KiB of text", MOST_TEXT / 1024),
        }
    }
}

/// What a deck's tree may still show.
struct Budget {
    nodes: usize,
    text: usize,
    /// What ran out first; then nothing more is shown.
    spent: Option<Cut>,
    /// Whether goals are hidden below the deepest level.
    deeper: bool,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            nodes: MOST_NODES,
            text: MOST_TEXT,
            spent: None,
            deeper: false,
        }
    }
}

impl Budget {
    /// Whether one more node with this much text fits; once one doesn't, none does.
    fn take(&mut self, text: usize) -> bool {
        if self.spent.is_some() {
            return false;
        }
        if self.nodes == 0 {
            self.spent = Some(Cut::Nodes);
        } else if text > self.text {
            self.spent = Some(Cut::Text);
        } else {
            self.nodes -= 1;
            self.text -= text;
            return true;
        }
        false
    }

    /// Why the tree is cut, each reason once.
    fn cuts(&self) -> impl Iterator<Item = Cut> {
        let deeper = self.deeper.then_some(Cut::Depth);
        deeper.into_iter().chain(self.spent)
    }
}

/// The open goals of a target, and what is shown of them so far.
struct Tree<'a, 'b> {
    target: &'a Target,
    open: HashMap<&'a str, &'a Goal>,
    marked: Option<&'a str>,
    shown: HashSet<&'a str>,
    /// The subgoals left out below the deepest level: hidden unless shown elsewhere.
    below: Vec<&'a str>,
    budget: &'b mut Budget,
}

impl<'a, 'b> Tree<'a, 'b> {
    fn of(target: &'a Target, marked: Option<&'a str>, budget: &'b mut Budget) -> Self {
        let open = target.goals.iter().filter(|goal| goal.state == State::Open);
        Self {
            target,
            open: open.map(|goal| (goal.name.as_str(), goal)).collect(),
            marked,
            shown: HashSet::new(),
            below: Vec::new(),
            budget,
        }
    }

    /// The open goals that no open goal names, in the goals' order; then each that none of
    /// those reaches, such as one in a cycle.
    fn nodes(mut self) -> Vec<GoalNode> {
        let open = || {
            self.target
                .goals
                .iter()
                .filter(|goal| goal.state == State::Open)
        };
        let is_root = |goal: &Goal| {
            !goal
                .parents
                .iter()
                .any(|p| self.open.contains_key(p.as_str()))
        };
        let mut roots: Vec<&Goal> = open().filter(|goal| is_root(goal)).collect();
        let mut reached = HashSet::new();
        roots.iter().for_each(|root| self.reach(root, &mut reached));
        for goal in open() {
            if !reached.contains(goal.name.as_str()) {
                roots.push(goal);
                self.reach(goal, &mut reached);
            }
        }
        let mut nodes = Vec::new();
        for root in roots {
            match self.node(root, 1) {
                Some(node) => nodes.push(node),
                None => break,
            }
        }
        if self.below.iter().any(|name| !self.shown.contains(name)) {
            self.budget.deeper = true;
        }
        nodes
    }

    /// Every open goal under `start`, without recursion.
    fn reach(&self, start: &'a Goal, reached: &mut HashSet<&'a str>) {
        let mut stack = vec![start];
        while let Some(goal) = stack.pop() {
            if reached.insert(&goal.name) {
                stack.extend(self.subgoals(goal));
            }
        }
    }

    /// Its open subgoals, each once, in its order.
    fn subgoals(&self, goal: &'a Goal) -> Vec<&'a Goal> {
        let mut seen = HashSet::new();
        let named = goal
            .subgoals
            .iter()
            .filter(|name| seen.insert(name.as_str()));
        let named: Vec<_> = named.collect();
        named
            .into_iter()
            .filter_map(|name| self.open.get(name.as_str()).copied())
            .collect()
    }

    /// `None` once the budget is spent: then nothing more is shown.
    fn node(&mut self, goal: &'a Goal, depth: usize) -> Option<GoalNode> {
        if self.shown.contains(goal.name.as_str()) {
            let (name, title) = (short(&goal.name), short(&goal.title));
            return self
                .budget
                .take(name.len() + title.len())
                .then_some(GoalNode::Again { name, title });
        }
        let next = goal.next.iter().take(NEXT_SHOWN).map(|next| NextNode {
            name: short(&next.name),
            title: short(&next.title),
            kind: short(&next.kind),
            state: short(&next.state),
            rank: next.rank,
        });
        let next: Vec<_> = next.collect();
        let failing: Vec<_> = goal
            .failing
            .iter()
            .take(FAILING_SHOWN)
            .map(|f| short(f))
            .collect();
        let mut shown = Shown {
            name: short(&goal.name),
            title: short(&goal.title),
            rank: goal.rank,
            open: goal.open,
            failing_more: goal.failing.len() - failing.len(),
            failing,
            next,
            marked: self.marked == Some(goal.name.as_str()),
            subgoals: Vec::new(),
        };
        let next_text = shown
            .next
            .iter()
            .map(|n| n.name.len() + n.title.len() + n.kind.len() + n.state.len());
        let text = shown.name.len()
            + shown.title.len()
            + shown.failing.iter().map(String::len).sum::<usize>()
            + next_text.sum::<usize>();
        if !self.budget.take(text) {
            return None;
        }
        self.shown.insert(&goal.name);
        let subgoals = self.subgoals(goal);
        if depth == MOST_DEPTH {
            self.below
                .extend(subgoals.iter().map(|sub| sub.name.as_str()));
        } else {
            for sub in subgoals {
                match self.node(sub, depth + 1) {
                    Some(node) => shown.subgoals.push(node),
                    None => break,
                }
            }
        }
        Some(GoalNode::Goal(shown))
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
            match node {
                GoalNode::Again { title, .. } => names.push(format!("{title}+")),
                GoalNode::Goal(shown) => {
                    let mark = if shown.marked { "*" } else { "" };
                    names.push(format!("{}{mark}", shown.title));
                    names.extend(names_of(&shown.subgoals));
                }
            }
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
                ..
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
        let GoalNode::Goal(top) = &open[0] else {
            panic!("shown again");
        };
        let next: Vec<_> = top.next.iter().map(|n| n.title.as_str()).collect();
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

    fn open_goal(name: &str, subgoals: Vec<String>) -> Goal {
        let mut goal = goal(name, Open, &[], &[]);
        goal.subgoals = subgoals;
        goal
    }

    fn one(goals: Vec<Goal>) -> Ledger {
        let name = "spec".into();
        let fresh = Fresh::Fresh;
        Ledger::Read(vec![Target { name, goals, fresh }])
    }

    /// The tree's open goals and why it is cut.
    fn shown(ledger: &Ledger) -> (Vec<GoalNode>, Option<String>) {
        match goals_of(Some(Some(ledger)), None) {
            Goals::Read { open, cut, .. } => (open, cut),
            other => panic!("{other:?}"),
        }
    }

    fn count(nodes: &[GoalNode]) -> usize {
        let under = |node: &GoalNode| match node {
            GoalNode::Goal(shown) => count(&shown.subgoals),
            GoalNode::Again { .. } => 0,
        };
        nodes.iter().map(|node| 1 + under(node)).sum()
    }

    fn depth(nodes: &[GoalNode]) -> usize {
        let under = |node: &GoalNode| match node {
            GoalNode::Goal(shown) => depth(&shown.subgoals),
            GoalNode::Again { .. } => 0,
        };
        nodes.iter().map(|node| 1 + under(node)).max().unwrap_or(0)
    }

    #[test]
    fn a_subgoal_named_50_000_times_is_shown_once() {
        let top = open_goal("Top", vec!["spec::X".into(); 50_000]);
        let ledger = one(vec![top, goal("X", Open, &["Top"], &[])]);
        let (open, cut) = shown(&ledger);
        assert_eq!((names(&open), cut), (vec!["Top".into(), "-X".into()], None));
    }

    #[test]
    fn a_goal_with_50_000_open_subgoals_is_cut_at_the_most_goals() {
        let names: Vec<_> = (0..50_000).map(|n| format!("spec::G{n}")).collect();
        let mut goals = vec![open_goal("Top", names)];
        goals.extend((0..50_000).map(|n| goal(&format!("G{n}"), Open, &["Top"], &[])));
        let (open, cut) = shown(&one(goals));
        assert_eq!(count(&open), MOST_NODES);
        assert_eq!(cut.as_deref(), Some("more than 300 goals"));
    }

    #[test]
    fn a_chain_10_000_deep_is_cut_at_the_most_depth_on_a_small_stack() {
        let chain = (0..10_000).map(|n| {
            let mut goal = open_goal(&format!("G{n}"), vec![format!("spec::G{}", n + 1)]);
            goal.parents = (n > 0)
                .then(|| format!("spec::G{}", n - 1))
                .into_iter()
                .collect();
            goal
        });
        let ledger = one(chain.collect());
        let shown = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                let (open, cut) = shown(&ledger);
                let json = serde_json::to_string(&open).unwrap();
                (depth(&open), count(&open), cut, json.len())
            })
            .unwrap()
            .join()
            .unwrap();
        let (deep, nodes, cut, _) = shown;
        assert_eq!((deep, nodes), (MOST_DEPTH, MOST_DEPTH));
        assert_eq!(cut.as_deref(), Some("deeper than 16 levels"));
    }

    #[test]
    fn a_huge_failing_list_or_title_is_cut_and_counted() {
        let mut top = goal("Top", Open, &[], &[]);
        top.failing = (0..100_000).map(|n| format!("spec::f{n}")).collect();
        top.title = "t".repeat(1 << 20);
        let (open, _) = shown(&one(vec![top]));
        let GoalNode::Goal(top) = &open[0] else {
            panic!("shown again");
        };
        assert_eq!(top.failing.len(), FAILING_SHOWN);
        assert_eq!(top.failing_more, 100_000 - FAILING_SHOWN);
        assert_eq!(top.title.chars().count(), LONGEST_TEXT + 1);
        assert!(top.title.ends_with('…'));
    }

    #[test]
    fn the_text_of_a_tree_is_cut_at_the_most_bytes() {
        let long = |n: usize| {
            let mut goal = goal(&format!("G{n}"), Open, &[], &[]);
            goal.title = "t".repeat(LONGEST_TEXT);
            goal.failing = (0..FAILING_SHOWN)
                .map(|f| format!("{f}{}", "f".repeat(LONGEST_TEXT)))
                .collect();
            goal
        };
        let (open, cut) = shown(&one((0..MOST_NODES).map(long).collect()));
        let json = serde_json::to_string(&open).unwrap();
        assert!(count(&open) < MOST_NODES, "{}", count(&open));
        assert!(json.len() < 2 * MOST_TEXT, "{}", json.len());
        assert_eq!(cut.as_deref(), Some("more than 64 KiB of text"));
    }

    #[test]
    fn a_tree_cut_inside_a_subtree_names_only_what_ran_out() {
        let big = |name: &str, subgoals: Vec<String>| {
            let mut goal = open_goal(name, subgoals);
            goal.title = "t".repeat(LONGEST_TEXT);
            goal.failing = (0..FAILING_SHOWN)
                .map(|f| format!("{f}{}", "f".repeat(LONGEST_TEXT)))
                .collect();
            goal
        };
        let children: Vec<_> = (0..200).map(|n| format!("spec::C{n}")).collect();
        let mut goals = vec![
            open_goal("Top", vec!["spec::A".into(), "spec::B".into()]),
            big("A", children),
            open_goal("B", vec![]),
        ];
        goals.extend((0..200).map(|n| big(&format!("C{n}"), vec![])));
        let (open, cut) = shown(&one(goals));
        assert_eq!(cut.as_deref(), Some("more than 64 KiB of text"));
        let tree = names(&open);
        assert!(tree[0] == "Top" && tree[1].starts_with("-ttt"), "{tree:?}");
        assert!(!tree.contains(&"-B".to_owned()), "{tree:?}");
    }

    #[test]
    fn a_tree_is_cut_by_depth_only_where_a_goal_would_be_hidden() {
        let chain = |names: &[&str]| -> Vec<Goal> {
            let mut goals: Vec<_> = names
                .windows(2)
                .map(|pair| open_goal(pair[0], vec![format!("spec::{}", pair[1])]))
                .collect();
            goals.push(open_goal(names[names.len() - 1], vec![]));
            for (goal, parent) in goals.iter_mut().skip(1).zip(names) {
                goal.parents = vec![format!("spec::{parent}")];
            }
            goals
        };
        let levels: Vec<String> = (1..=MOST_DEPTH).map(|n| format!("L{n}")).collect();
        let mut names: Vec<&str> = levels.iter().map(String::as_str).collect();
        // The deepest level names the top: shown already, nothing is hidden.
        let mut goals = chain(&names);
        goals[MOST_DEPTH - 1].subgoals = vec!["spec::L1".into()];
        goals[0].parents = vec![format!("spec::L{MOST_DEPTH}")];
        let (open, cut) = shown(&one(goals));
        assert_eq!((depth(&open), cut), (MOST_DEPTH, None));
        // One more level is hidden.
        names.push("Deeper");
        let (open, cut) = shown(&one(chain(&names)));
        assert_eq!(depth(&open), MOST_DEPTH);
        assert_eq!(cut.as_deref(), Some("deeper than 16 levels"));
    }
}
