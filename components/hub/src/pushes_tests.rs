//! What the listed repos have to push: in memory, with refs that the tests move.

use std::path::Path;

use super::*;
use ::pushes::{Commits, MemoryRefs, Oid, RefsError};
use fact_log::MemoryLog;
use file_store::MemoryStorage;
use issue::MemoryFiles;
use repos::{Bytes, Repo};
use runner::MemoryUnits;

fn name(name: &str) -> RepoName {
    name.parse().unwrap()
}

fn now() -> DateTime<Utc> {
    "2026-12-29T10:00:00Z".parse().unwrap()
}

const MDMA: &str = "/projects/mdma";

/// A hub that lists ludwig and mdma, whose refs are `refs`. mdma's develop and master
/// are on origin at its first commit; ludwig has pushed all.
struct Pushing {
    hub: Hub,
    refs: Arc<MemoryRefs>,
    base: Oid,
}

impl Pushing {
    fn open() -> Self {
        let repo = |of: &str| Repo {
            name: name(of),
            dir: format!("/projects/{of}").into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        };
        let runner = Runner::new(vec![repo("ludwig"), repo("mdma")], MemoryUnits::new(now));
        let refs = Arc::new(MemoryRefs::default());
        let mut base = None;
        for dir in ["/projects/ludwig", MDMA].map(Path::new) {
            let first = refs.commit(dir, &[]);
            refs.remote(dir, "origin");
            for branch in ["develop", "master"] {
                refs.head(dir, branch, &first, None);
                refs.tracking(dir, format!("origin/{branch}"), &first);
            }
            base = Some(first);
        }
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            runner,
            Watch::new(::sessions::MemorySessions::default(), |_| Ok(None)),
            crate::Files::memory(MemoryFiles::default()),
            crate::Stores::in_memory(),
            vec![],
        )
        .unwrap()
        .with_pushes(refs.clone());
        Self {
            hub,
            refs,
            base: base.unwrap(),
        }
    }

    fn mdma(&self) -> &Path {
        Path::new(MDMA)
    }

    /// mdma has a release: master +1, tagged 0.69.1, and develop +2. The new tips of
    /// develop and master.
    fn release(&self) -> [Oid; 2] {
        let develop = self.refs.commits(self.mdma(), &self.base, Commits(2));
        let master = self.refs.commit(self.mdma(), &[&self.base]);
        self.refs.head(self.mdma(), "develop", &develop, None);
        self.refs.head(self.mdma(), "master", &master, None);
        self.refs.tag(self.mdma(), "0.69.1", &master);
        [develop, master]
    }

    fn view(&self) -> Arc<View> {
        self.hub.subscribe().unwrap().borrow().clone()
    }

    fn to_push(&self) -> Vec<Option<String>> {
        let view = self.view();
        let decks = view.decks.iter();
        decks
            .map(|deck| deck.to_push.clone().map(String::from))
            .collect()
    }

    fn problem(&self) -> Option<String> {
        self.view().problem.clone()
    }

    /// What Ludwig told mdma, oldest first.
    fn told(&self) -> Vec<String> {
        let view = self.view();
        let messages = view.bus.messages.iter().rev();
        let messages = messages.filter(|m| m.ludwig && m.to == name("mdma"));
        messages.map(|m| m.text.clone()).collect()
    }
}

#[test]
fn nothing_is_shown_before_the_first_look() {
    let pushing = Pushing::open();
    pushing.release();
    assert_eq!(pushing.to_push(), [None, None]);
    assert_eq!(pushing.view().pushes, []);
    assert_eq!(pushing.problem(), None);
}

#[test]
fn a_release_to_push_is_on_the_deck_and_waits_for_the_operator() {
    let pushing = Pushing::open();
    pushing.release();
    pushing.hub.refresh_pushes();
    assert_eq!(
        pushing.to_push(),
        [
            None,
            Some("to push: develop +2, master +1, tag 0.69.1".into())
        ]
    );
    let view = pushing.view();
    let [push] = &view.pushes[..] else {
        panic!("one push waits: {:?}", view.pushes);
    };
    assert_eq!(push.repo, name("mdma"));
    let shown = serde_json::to_value(push).unwrap();
    assert_eq!(
        shown,
        serde_json::json!({
            "repo": "mdma",
            "color": shown["color"],
            "text": "To push to origin: master +1, tag 0.69.1",
            "command": "git -C /projects/mdma push origin master 0.69.1",
            "url": "git@example.com:origin.git",
            "warning": null,
        })
    );
    assert_eq!(pushing.problem(), None);
    let for_you = view.decks.iter().map(|deck| deck.for_you);
    assert_eq!(
        for_you.collect::<Vec<_>>(),
        [0, 1],
        "mdma's push is for him"
    );
}

#[test]
fn develop_alone_is_not_for_the_operator() {
    let pushing = Pushing::open();
    let develop = pushing.refs.commit(pushing.mdma(), &[&pushing.base]);
    pushing.refs.head(pushing.mdma(), "develop", &develop, None);
    pushing.hub.refresh_pushes();
    let view = pushing.view();
    assert_eq!(
        view.decks[1].to_push.clone().map(String::from).as_deref(),
        Some("to push: develop +1")
    );
    assert_eq!(view.decks[1].for_you, 0);
}

#[test]
fn what_was_pushed_while_a_look_failed_is_told_at_the_next_good_one() {
    for give_up in [false, true] {
        let pushing = Pushing::open();
        let tips = pushing.release();
        pushing.hub.refresh_pushes();
        match give_up {
            true => pushing.hub.give_up_refresh_pushes(),
            false => {
                let why = RefsError("git failed: no".into());
                pushing.refs.fails(pushing.mdma(), Some(why));
                pushing.hub.refresh_pushes();
            }
        }
        assert_eq!(pushing.view().pushes, [], "what it found is not shown");
        for (branch, tip) in ["develop", "master"].iter().zip(&tips) {
            pushing
                .refs
                .tracking(pushing.mdma(), format!("origin/{branch}"), tip);
        }
        pushing.refs.fails(pushing.mdma(), None);
        pushing.hub.refresh_pushes();
        assert_eq!(
            pushing.told(),
            ["Pushed to origin: develop, master, tag 0.69.1."],
            "given up: {give_up}"
        );
    }
}

#[test]
fn once_pushed_the_item_goes_at_the_next_look_and_the_repo_hears_it_once() {
    let pushing = Pushing::open();
    let tips = pushing.release();
    pushing.hub.refresh_pushes();
    assert_eq!(pushing.told(), Vec::<String>::new());
    // What the push left: the remote-tracking refs where the branches are.
    for (branch, tip) in ["develop", "master"].iter().zip(&tips) {
        pushing
            .refs
            .tracking(pushing.mdma(), format!("origin/{branch}"), tip);
    }
    pushing.hub.refresh_pushes();
    assert_eq!(pushing.view().pushes, []);
    assert_eq!(pushing.to_push(), [None, None]);
    assert_eq!(
        pushing.told(),
        ["Pushed to origin: develop, master, tag 0.69.1."]
    );
    pushing.hub.refresh_pushes();
    assert_eq!(pushing.told().len(), 1, "the same refs tell nothing again");
    // It only tells: a session that takes it owes no reply.
    let sender = Sender {
        id: "session-m".parse().unwrap(),
        dir: MDMA.into(),
        repo: name("mdma"),
    };
    let speaker = pushing.hub.admit(&Door::Of(name("mdma")), sender).unwrap();
    let told = pushing.hub.next_message(&speaker).unwrap();
    assert_eq!(told.wants, bus::Wants::Nothing);
    assert_eq!(pushing.hub.unanswered(&speaker), []);
}

#[test]
fn a_failed_look_is_a_problem_and_drops_what_the_last_one_found() {
    let pushing = Pushing::open();
    pushing.release();
    pushing.hub.refresh_pushes();
    let why = RefsError("git failed: no".into());
    pushing.refs.fails(pushing.mdma(), Some(why));
    pushing.hub.refresh_pushes();
    assert_eq!(pushing.view().pushes, []);
    assert_eq!(pushing.to_push(), [None, None]);
    assert_eq!(
        pushing.problem().as_deref(),
        Some("cannot tell what mdma has to push: git failed: no")
    );
    pushing.refs.fails(pushing.mdma(), None);
    pushing.hub.refresh_pushes();
    assert_eq!(pushing.view().pushes.len(), 1);
    assert_eq!(pushing.problem(), None);
    assert_eq!(pushing.told(), Vec::<String>::new(), "nothing was pushed");
}

#[test]
fn a_look_that_takes_too_long_is_a_problem_for_every_repo() {
    let pushing = Pushing::open();
    pushing.release();
    pushing.hub.refresh_pushes();
    pushing.hub.give_up_refresh_pushes();
    assert_eq!(pushing.view().pushes, []);
    assert_eq!(
        pushing.problem().as_deref(),
        Some(
            "cannot tell what ludwig has to push: the look takes too long\n\
             cannot tell what mdma has to push: the look takes too long"
        )
    );
}
