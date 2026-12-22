//! Who speaks. A request only claims it; the door that it came through turns the claim into
//! a [`Speaker`], the only thing that the [`Bus`] listens to.

use crate::view::session_name;
use crate::{Bus, Refusal, RepoName, Sender, SessionId, Source};

/// A way in for sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Door {
    /// Every session outside a sandbox has it, so what comes through it is believed.
    Shared,
    /// Only the isolated session of this repo has it.
    Of(RepoName),
}

/// A session that a door let in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speaker {
    who: Sender,
    proven: bool,
}

impl Speaker {
    pub fn repo(&self) -> &RepoName {
        &self.who.repo
    }

    pub fn session(&self) -> &SessionId {
        &self.who.id
    }

    /// Whether it came through its repo's own door, so that the repo is proven.
    pub fn is_proven(&self) -> bool {
        self.proven
    }

    pub(crate) fn who(&self) -> &Sender {
        &self.who
    }

    pub(crate) fn source(&self) -> Source {
        if self.proven {
            Source::Started
        } else {
            Source::Session
        }
    }
}

impl Door {
    pub fn admit(&self, claim: Sender, bus: &Bus) -> Result<Speaker, Refusal> {
        let proven = match self {
            Self::Shared => false,
            Self::Of(door) => {
                if claim.repo != *door {
                    return Err(Refusal::AnotherRepo {
                        door: door.clone(),
                        claimed: claim.repo,
                    });
                }
                if let Some(session) = bus.session(&claim.id)
                    && session.known_repo() != Some(door)
                {
                    return Err(Refusal::AnothersSession {
                        door: door.clone(),
                        known: session_name(session.known_repo(), &session.place.dir),
                    });
                }
                true
            }
        };
        Ok(Speaker { who: claim, proven })
    }

    /// For what only the operator does, from a terminal.
    pub fn admit_operator(&self) -> Result<(), Refusal> {
        match self {
            Self::Shared => Ok(()),
            Self::Of(door) => Err(Refusal::OperatorOnly(door.clone())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Utc};

    fn at() -> DateTime<Utc> {
        "2026-12-21T11:03:00Z".parse().unwrap()
    }

    fn repo(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn claim(id: &str, of: &str) -> Sender {
        Sender {
            id: id.parse().unwrap(),
            dir: format!("/projects/{of}"),
            repo: repo(of),
        }
    }

    /// `a` was heard from in the repo utsikt, through this door.
    fn heard(door: &Door) -> Bus {
        let mut bus = Bus::default();
        let speaker = door.admit(claim("a", "utsikt"), &bus).unwrap();
        bus.apply(bus.arrive(&speaker, at()));
        bus
    }

    #[test]
    fn the_shared_door_believes_every_claim() {
        let bus = heard(&Door::Shared);
        for claim in [claim("a", "utsikt"), claim("a", "mdma"), claim("b", "x")] {
            let speaker = Door::Shared.admit(claim.clone(), &bus).unwrap();
            assert_eq!((&speaker.who, speaker.source()), (&claim, Source::Session));
        }
        assert_eq!(Door::Shared.admit_operator(), Ok(()));
    }

    #[test]
    fn a_repos_own_door_proves_its_repo_and_refuses_every_other() {
        let bus = heard(&Door::Shared);
        let door = Door::Of(repo("utsikt"));
        for id in ["a", "new"] {
            let speaker = door.admit(claim(id, "utsikt"), &bus).unwrap();
            assert_eq!(speaker.source(), Source::Started);
        }
        assert_eq!(
            door.admit(claim("a", "mdma"), &bus)
                .unwrap_err()
                .to_string(),
            "this socket is only for the repo utsikt, so it takes nothing in the name of the repo mdma"
        );
        assert_eq!(
            Door::Of(repo("mdma"))
                .admit(claim("a", "mdma"), &bus)
                .unwrap_err()
                .to_string(),
            "this session id is known from utsikt, so it can't speak for the repo mdma"
        );
        assert_eq!(
            door.admit_operator().unwrap_err().to_string(),
            "only the operator starts, stops and looks at sessions, so the repo utsikt can't"
        );
    }

    #[test]
    fn a_session_from_before_repos_belongs_to_no_door() {
        let line = r#"["a",{"t":"Directory","v":"/projects/ludwig"},"2026-12-21T11:01:00Z","session","Assert"]"#;
        let bus = Bus::replay([crate::Fact::from_line(line).unwrap()]);
        let refused = Door::Of(repo("utsikt")).admit(claim("a", "utsikt"), &bus);
        assert_eq!(
            refused.unwrap_err().to_string(),
            "this session id is known from ludwig, so it can't speak for the repo utsikt"
        );
    }

    #[test]
    fn a_claim_does_not_lock_a_proven_session_out() {
        let door = Door::Of(repo("utsikt"));
        let mut bus = heard(&door);
        let posing = Door::Shared.admit(claim("a", "mdma"), &bus).unwrap();
        bus.apply(bus.arrive(&posing, at()));
        assert!(door.admit(claim("a", "utsikt"), &bus).is_ok());
        let other = Door::Of(repo("mdma"));
        assert!(other.admit(claim("a", "mdma"), &bus).is_err());
    }
}
