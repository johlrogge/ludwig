//! What each session says it does now, with `ludwig doing`. Never a fact: it only tells
//! what goes on, and is gone when the daemon restarts. A status or a block from the session
//! ends it, and so does the end of the session.
//!
//! Which local issue a session, or one of its subagents, works on is held here too, with
//! `ludwig doing --issue`. Idle doesn't end it: naming another issue does, the issue's
//! being done in the repo's issues, and the end of the session.

use std::collections::BTreeMap;

use bus::text::{LONGEST_LINE, shows};
use bus::{RepoName, SessionId, Speaker};
use chrono::{DateTime, TimeDelta, Utc};
use issue::IssueNumber;

/// The most characters it may have.
pub const LONGEST_DOING: usize = LONGEST_LINE;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DoingError {
    #[error("the text is empty")]
    Empty,
    #[error("the text is {0} characters, longer than {LONGEST_DOING}")]
    TooLong(usize),
    #[error(
        "a session that came through its repo's own door said what it does; only that \
         door may change it"
    )]
    Proven,
    #[error(
        "only a session in a sandbox reports through Claude Code's hooks, through its repo's \
         own door; this came through the shared socket"
    )]
    NotOwnDoor,
    #[error("the text must be one line, without control or format characters: {0:?}")]
    Unprintable(String),
    #[error("a subagent's id must be 1 to {LONGEST_AGENT_ID} bytes of printable characters")]
    BadAgentId,
    #[error(
        "the hooks of {0} sessions of this repo report already, the most that are kept while \
         its run runs"
    )]
    TooManySessions(usize),
    #[error(
        "Ludwig can't tell: the hooks of this session don't report during a run of its repo \
         that Ludwig started"
    )]
    UnknownSession,
}

/// Why an issue can't be the one that a session works on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OnIssueError {
    #[error(
        "{0} is not on the list of repos that Ludwig starts sessions for, so its issues aren't read"
    )]
    NotListed(RepoName),
    #[error("{repo} has no issue {issue} among the issues that can be read now")]
    Unknown { repo: RepoName, issue: IssueNumber },
    #[error("{issue} of {repo} is {status}")]
    Closed {
        repo: RepoName,
        issue: IssueNumber,
        status: issue::Status,
    },
    #[error(
        "{0} sessions and subagents of this repo name an issue already, the most that are kept"
    )]
    TooMany(usize),
    #[error(transparent)]
    Doing(#[from] DoingError),
}

/// The most sessions and subagents of one repo whose issue is kept: anyone may claim a
/// session.
pub const MOST_NAMING: usize = 32;

/// The longest id of a subagent, in bytes.
pub const LONGEST_AGENT_ID: usize = 64;

/// Whether it can be the id of a subagent: short, and nothing in it that doesn't show.
pub fn check_agent_id(id: &str) -> Result<(), DoingError> {
    let fits = !id.is_empty() && id.len() <= LONGEST_AGENT_ID;
    let shows = id.chars().all(|c| shows(c) && !c.is_whitespace());
    if fits && shows {
        Ok(())
    } else {
        Err(DoingError::BadAgentId)
    }
}

/// What a session does, as it may be shown: trimmed, one line of at most
/// [`LONGEST_DOING`] characters, nothing in it that moves the cursor or hides.
pub fn check_doing(text: &str) -> Result<String, DoingError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(DoingError::Empty);
    }
    if !text.chars().all(shows) {
        return Err(DoingError::Unprintable(text.to_owned()));
    }
    let length = text.chars().count();
    if length > LONGEST_DOING {
        return Err(DoingError::TooLong(length));
    }
    Ok(text.to_owned())
}

/// What a session said it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    pub at: DateTime<Utc>,
    /// Whether it came through its repo's own door.
    pub proven: bool,
}

/// A session of a repo: the same id may be claimed for another repo.
pub type Key = (RepoName, SessionId);

/// Who works on an issue: a session, or one of its subagents by its id.
pub type Who = (Key, Option<String>);

/// The issue that a session or a subagent said it works on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub issue: IssueNumber,
    pub at: DateTime<Utc>,
    /// Whether it came through its repo's own door.
    pub proven: bool,
}

/// For how long what a session said stands without a word from it, unless its repo's own
/// door proves the session: anyone may claim a session, and none has to end it.
pub const UNHEARD: TimeDelta = TimeDelta::minutes(30);

#[derive(Default)]
pub struct Progress {
    said: BTreeMap<Key, Said>,
    /// The issue that each session or subagent works on.
    named: BTreeMap<Who, Named>,
    /// When each session that said what it does, or that names an issue, last asked for its
    /// next message or an answer.
    polled: BTreeMap<Key, DateTime<Utc>>,
}

fn key(speaker: &Speaker) -> Key {
    (speaker.repo().clone(), speaker.session().clone())
}

impl Progress {
    /// It replaces what the session said before, unless only its own word says that it is
    /// of the repo and the session proved that before.
    pub fn set(
        &mut self,
        speaker: &Speaker,
        text: String,
        at: DateTime<Utc>,
    ) -> Result<(), DoingError> {
        let key = key(speaker);
        if !self.may_change(&key, speaker) {
            return Err(DoingError::Proven);
        }
        let proven = speaker.is_proven();
        self.said.insert(key, Said { text, at, proven });
        Ok(())
    }

    /// The speaker, or its subagent `agent`, works on `issue` now, instead of the one it
    /// named before. A claim never replaces what was proven, nor names an issue for a
    /// subagent of a session that its repo's own door proved. The cap never refuses a
    /// proven speaker: it pushes out the oldest claim of the repo, or, with none, the
    /// oldest naming.
    pub fn name(
        &mut self,
        speaker: &Speaker,
        agent: Option<String>,
        issue: IssueNumber,
        at: DateTime<Utc>,
    ) -> Result<(), OnIssueError> {
        let who = (key(speaker), agent);
        let before = self.named.get(&who);
        if !speaker.is_proven() && self.is_proven(&who.0) {
            return Err(DoingError::Proven.into());
        }
        let proven = speaker.is_proven();
        let naming: Vec<(Who, Named)> = self
            .naming(&who.0.0)
            .map(|(who, named)| (who.clone(), named.clone()))
            .collect();
        if before.is_none() && naming.len() >= MOST_NAMING {
            if !proven {
                return Err(OnIssueError::TooMany(naming.len()));
            }
            let oldest = naming
                .iter()
                .min_by_key(|(_, named)| (named.proven, named.at));
            if let Some((out, _)) = oldest {
                self.named.remove(out);
            }
        }
        self.named.insert(who, Named { issue, at, proven });
        Ok(())
    }

    /// Whether the session's own door proved it: by what it said it does, or an issue that
    /// it or a subagent of it named.
    fn is_proven(&self, key: &Key) -> bool {
        let said = self.said.get(key).is_some_and(|said| said.proven);
        said || self
            .named
            .iter()
            .any(|((of, _), named)| of == key && named.proven)
    }

    /// Who of the repo names an issue, and which.
    pub fn naming<'a>(&'a self, repo: &'a RepoName) -> impl Iterator<Item = (&'a Who, &'a Named)> {
        self.named.iter().filter(move |(who, _)| who.0.0 == *repo)
    }

    /// Who names an issue, of any repo.
    pub fn naming_all(&self) -> impl Iterator<Item = (&Who, &Named)> {
        self.named.iter()
    }

    /// Those that no longer work on the issue they named.
    pub fn forget_named(&mut self, ended: &[Who]) {
        for who in ended {
            self.named.remove(who);
        }
        self.keep_polled();
    }

    /// The session says a status or is blocked: it no longer does what it said. A claim
    /// never ends what was proven.
    pub fn clear(&mut self, speaker: &Speaker) {
        let key = key(speaker);
        if self.may_change(&key, speaker) {
            self.forget(&[key]);
        }
    }

    /// The session asks for its next message or an answer: it is still there.
    pub fn polls(&mut self, speaker: &Speaker, now: DateTime<Utc>) {
        let key = key(speaker);
        if self.said.contains_key(&key) || self.names(&key) {
            self.polled.insert(key, now);
        }
    }

    /// When the session last polled, since it said what it does.
    pub fn polled(&self, key: &Key) -> Option<DateTime<Utc>> {
        self.polled.get(key).copied()
    }

    /// Whether what the speaker says it does would replace what it said before.
    pub fn may_say(&self, speaker: &Speaker) -> bool {
        self.may_change(&key(speaker), speaker)
    }

    fn may_change(&self, key: &Key, speaker: &Speaker) -> bool {
        let proven = self.said.get(key).is_some_and(|said| said.proven);
        speaker.is_proven() || !proven
    }

    /// The sessions that don't go on.
    pub fn not(&self, goes_on: impl Fn(&Key, &Said) -> bool) -> Vec<Key> {
        let gone = self.said.iter().filter(|(key, said)| !goes_on(key, said));
        gone.map(|(key, _)| key.clone()).collect()
    }

    pub fn forget(&mut self, sessions: &[Key]) {
        for key in sessions {
            self.said.remove(key);
        }
        self.keep_polled();
    }

    /// Whether the session or one of its subagents names an issue.
    fn names(&self, key: &Key) -> bool {
        self.named.keys().any(|(of, _)| of == key)
    }

    /// When a session polled is kept while it says what it does or names an issue.
    fn keep_polled(&mut self) {
        let polled = std::mem::take(&mut self.polled);
        let kept = polled
            .into_iter()
            .filter(|(key, _)| self.said.contains_key(key) || self.names(key));
        self.polled = kept.collect();
    }

    /// The latest of a repo's sessions that `goes_on`.
    pub fn of(&self, repo: &RepoName, goes_on: impl Fn(&Key, &Said) -> bool) -> Option<&Said> {
        let said = self.said.iter();
        let said = said.filter(|(key, said)| key.0 == *repo && goes_on(key, said));
        said.map(|(_, said)| said).max_by_key(|said| said.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_of_text_is_what_a_session_does() {
        assert_eq!(
            check_doing("  Writing the guide \n").unwrap(),
            "Writing the guide"
        );
        assert_eq!(check_doing(" \t"), Err(DoingError::Empty));
        assert_eq!(check_doing(&"a".repeat(LONGEST_DOING)).unwrap().len(), 200);
        assert_eq!(check_doing(&"ä".repeat(201)), Err(DoingError::TooLong(201)));
        for trick in [
            "a\nb",
            "a\rb",
            "a\u{1b}[2Jb",
            "a\u{2028}b",
            "a\u{202e}b",
            "a\u{200b}b",
        ] {
            let refused = check_doing(trick);
            assert!(
                matches!(refused, Err(DoingError::Unprintable(_))),
                "{trick:?}"
            );
        }
    }
}
