//! What sessions ask the daemon for again and again while they wait: the next message to
//! their repo, and the answer to a question. Never a fact: it only tells what they do now.
//! Through a repo's own door the repo is proven; through the shared socket it is what the
//! caller claims.

use std::collections::BTreeMap;

use bus::{MessageId, RepoName};
use chrono::{DateTime, TimeDelta, Utc};

/// For how long a call tells that a session still waits. Waiting sessions call every
/// second.
const CURRENT: TimeDelta = TimeDelta::seconds(5);

#[derive(Default)]
pub struct Calls {
    /// The latest call for the next message, per repo.
    listening: BTreeMap<RepoName, DateTime<Utc>>,
    /// The latest call for an answer, per repo and item.
    asking: BTreeMap<(RepoName, MessageId), DateTime<Utc>>,
}

impl Calls {
    pub fn next_message(&mut self, repo: &RepoName, now: DateTime<Utc>) {
        self.forget(now);
        self.listening.insert(repo.clone(), now);
    }

    pub fn answer_to(&mut self, repo: &RepoName, item: MessageId, now: DateTime<Utc>) {
        self.forget(now);
        self.asking.insert((repo.clone(), item), now);
    }

    /// Whether a session of the repo waits for its next message now.
    pub fn listening(&self, repo: &RepoName, now: DateTime<Utc>) -> bool {
        self.listening.get(repo).is_some_and(|at| current(*at, now))
    }

    /// The items that a session of the repo waits for an answer to now, by id.
    pub fn asking(&self, repo: &RepoName, now: DateTime<Utc>) -> Vec<MessageId> {
        let calls = self
            .asking
            .iter()
            .filter(|((of, _), at)| of == repo && current(**at, now));
        calls.map(|((_, item), _)| *item).collect()
    }

    /// What is no longer current never is again.
    fn forget(&mut self, now: DateTime<Utc>) {
        self.listening.retain(|_, at| current(*at, now));
        self.asking.retain(|_, at| current(*at, now));
    }
}

/// A call from the future was made before the clock was set back.
fn current(at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    at <= now && now - at <= CURRENT
}
