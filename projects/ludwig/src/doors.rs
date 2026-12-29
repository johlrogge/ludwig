//! The repos' own doors: a socket for each repo that Ludwig starts sessions for, which only
//! that repo's sandbox has. What comes through it is proven to be from that repo.

use std::thread::{self, JoinHandle};

use bus::{Door, RepoName};
use hub::Hub;
use ipc::{Server, ServerError, Stopper};
use runner::Instance;

use crate::serve::respond;

/// The doors that are open. Dropping them closes them; their directories stay, for the
/// sandboxes that have one mounted.
pub struct Doors {
    hub: Hub,
    instance: Instance,
    open: Vec<OpenDoor>,
}

struct OpenDoor {
    repo: RepoName,
    stopper: Stopper,
    /// `None` once it has ended.
    serving: Option<JoinHandle<Result<(), ServerError>>>,
}

impl Doors {
    pub fn new(hub: Hub, instance: Instance) -> Self {
        Self {
            hub,
            instance,
            open: Vec::new(),
        }
    }

    /// Open the doors that are needed now, and close the others. The page shows what stands
    /// in the way, until the next time that all goes well.
    pub fn keep(&mut self) {
        let needed = self.hub.need_doors();
        self.open.retain(|door| needed.contains(&door.repo));
        let mut problems = Vec::new();
        for ended in self.open.extract_if(.., |door| door.has_ended()) {
            let (repo, why) = (ended.repo.clone(), ended.why());
            problems.push(format!(
                "the socket of {repo} failed, and opens again: {why}"
            ));
        }
        for repo in needed {
            if self.open.iter().any(|door| door.repo == repo) {
                continue;
            }
            match OpenDoor::open(&self.hub, &self.instance, &repo) {
                Ok(door) => self.open.push(door),
                Err(why) => problems.push(format!("{repo} has no socket of its own: {why}")),
            }
        }
        self.hub.doors_have(problems);
    }
}

impl OpenDoor {
    fn open(hub: &Hub, instance: &Instance, repo: &RepoName) -> Result<Self, String> {
        let socket = instance.make_door(repo).map_err(|e| e.to_string())?;
        let address = format!("ipc://{}", socket.display());
        let server = Server::listen(&address).map_err(|e| e.to_string())?;
        let stopper = server.stopper();
        let (hub, door) = (hub.clone(), Door::Of(repo.clone()));
        let serving = thread::Builder::new()
            .name(format!("door of {repo}"))
            .spawn(move || server.run(|call, responder| respond(&hub, &door, call, responder)))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            repo: repo.clone(),
            stopper,
            serving: Some(serving),
        })
    }

    fn has_ended(&self) -> bool {
        self.serving.as_ref().is_none_or(JoinHandle::is_finished)
    }

    fn why(mut self) -> String {
        match self.serving.take().map(JoinHandle::join) {
            Some(Ok(Err(error))) => error.to_string(),
            Some(Err(_)) => "it panicked".to_owned(),
            Some(Ok(Ok(()))) | None => "it was closed".to_owned(),
        }
    }
}

impl Drop for OpenDoor {
    fn drop(&mut self) {
        self.stopper.stop();
        if let Some(serving) = self.serving.take() {
            // Whatever it ended with, nobody needs it any more.
            let _ = serving.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::talk::send_key;
    use bus::{Ask, Sender, Source};
    use chrono::{DateTime, Utc};
    use fact_log::{Log, MemoryLog};
    use file_store::{FileStore, MemoryStorage};
    use ipc::{Client, ClientError};
    use repos::{Bytes, Repo};
    use runner::{Conversation, MemoryUnits, Runner};
    use sessions::{MemorySessions, Watch};
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    fn now() -> DateTime<Utc> {
        "2026-12-21T11:03:00Z".parse().unwrap()
    }

    fn name(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn runner(listed: &[&str], units: &MemoryUnits) -> Runner {
        let repos = listed.iter().map(|listed| Repo {
            name: name(listed),
            dir: format!("/projects/{listed}").into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        });
        Runner::new(repos.collect(), units.clone())
    }

    fn hub(log: &MemoryLog, listed: &[&str], units: &MemoryUnits) -> Hub {
        Hub::open(
            log.clone(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            runner(listed, units),
            Watch::new(MemorySessions::default(), |_| Ok(None)),
            hub::Files::memory(issue::MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap()
    }

    fn instance(root: &Path) -> Instance {
        Instance::new(Path::new("/data"), root)
    }

    fn through(root: &Path, door: &str) -> Client {
        let socket = instance(root).door(&name(door)).join("ludwig.sock");
        Client::new(format!("ipc://{}", socket.display()))
    }

    fn sender(repo: &str) -> Sender {
        Sender {
            id: format!("session of {repo}").parse().unwrap(),
            dir: format!("/projects/{repo}"),
            repo: name(repo),
        }
    }

    fn problem(hub: &Hub) -> Option<String> {
        hub.subscribe().unwrap().borrow().problem.clone()
    }

    #[test]
    fn every_listed_repo_has_a_private_door_that_a_restart_finds_again() {
        let root = tempfile::tempdir().unwrap();
        let (log, units) = (MemoryLog::default(), MemoryUnits::new(now));
        let door = instance(root.path()).door(&name("utsikt"));
        for _restart in 0..2 {
            let hub = hub(&log, &["ludwig", "utsikt"], &units);
            let mut doors = Doors::new(hub.clone(), instance(root.path()));
            doors.keep();
            assert_eq!(problem(&hub), None);
            let mode = std::fs::metadata(&door).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
            let say = |repo| {
                through(root.path(), repo).say(sender(repo), None, "Up".into(), None, send_key())
            };
            say("utsikt").unwrap();
            say("ludwig").unwrap();
            let utsikt = through(root.path(), "utsikt");
            utsikt
                .blocked(
                    sender("utsikt"),
                    "Stuck".into(),
                    None,
                    Default::default(),
                    send_key(),
                )
                .unwrap();
            utsikt
                .unblocked(sender("utsikt"), None, send_key())
                .unwrap();
            drop(doors);
            assert!(door.is_dir(), "a sandbox may have it mounted");
            assert!(matches!(say("utsikt"), Err(ClientError::NotRunning)));
        }
        let facts = log.read().unwrap();
        assert!(facts.iter().all(|fact| *fact.source() == Source::Started));
    }

    #[test]
    fn nothing_gets_through_a_repos_door_in_anothers_name() {
        let root = tempfile::tempdir().unwrap();
        let (log, units) = (MemoryLog::default(), MemoryUnits::new(now));
        let hub = hub(&log, &["utsikt"], &units);
        let mut doors = Doors::new(hub.clone(), instance(root.path()));
        doors.keep();
        let shared = |repo| hub.admit(&Door::Shared, sender(repo)).unwrap();
        let (ludwig, mdma) = (shared("ludwig"), shared("mdma"));
        let file = attachment::File {
            name: "plan.md".into(),
            contents: b"plan".into(),
        };
        let ask = hub.ask(
            &ludwig,
            Ask::new(Some(name("mdma")), "Which?"),
            vec![file],
            None,
        );
        let id = ask.unwrap();
        let answered = hub.ask(&ludwig, Ask::new(Some(name("mdma")), "And?"), vec![], None);
        let answered = answered.unwrap();
        hub.reply_from(&mdma, answered, "80".into(), None).unwrap();
        let before = log.read().unwrap();

        let client = through(root.path(), "utsikt");
        let known = Sender {
            id: sender("ludwig").id,
            ..sender("utsikt")
        };
        let own = || sender("utsikt");
        let posed = [sender("mdma"), sender("ludwig"), known].into_iter();
        let posed = posed.flat_map(|as_other| {
            let who = || as_other.clone();
            [
                client
                    .say(who(), None, "Hi".into(), None, send_key())
                    .map(drop),
                client.blocked(who(), "Stuck".into(), None, Default::default(), send_key()),
                client.unblocked(who(), None, send_key()).map(drop),
                client
                    .ask(who(), Ask::new(None, "?"), vec![], send_key())
                    .map(drop),
                client.arrive(who()),
                client.next_message(who()).map(drop),
                client.unanswered(who()).map(drop),
                client.take(who(), id),
                client.reply(who(), id, "Yes".into(), send_key()),
                client.answer_to(who(), answered).map(drop),
                client.files(who(), id).map(drop),
            ]
        });
        let as_itself = [
            client.take(own(), id),
            client.reply(own(), id, "Yes".into(), send_key()),
            client.answer_to(own(), answered).map(drop),
            client.files(own(), id).map(drop),
            client.start(name("utsikt"), Conversation::New),
            client.run(name("ludwig")).map(drop),
        ];
        for refused in posed.chain(as_itself) {
            assert!(
                matches!(refused, Err(ClientError::Refused(_))),
                "{refused:?}"
            );
        }
        assert_eq!(log.read().unwrap(), before);
        assert_eq!(units.started(), []);
        assert_eq!(hub.next_message(&mdma).unwrap().id, id, "it still waits");
    }

    #[test]
    fn a_repo_off_the_list_keeps_its_door_until_its_session_ends() {
        let root = tempfile::tempdir().unwrap();
        let (log, units) = (MemoryLog::default(), MemoryUnits::new(now));
        let before = runner(&["mdma"], &units);
        before.start(&name("mdma"), Conversation::New).unwrap();
        let hub = hub(&log, &["utsikt"], &units);
        let mut doors = Doors::new(hub.clone(), instance(root.path()));
        let mut arrive = || {
            hub.refresh();
            doors.keep();
            through(root.path(), "mdma").arrive(sender("mdma"))
        };
        arrive().unwrap();
        units.fail(Some(runner::UnitsError("no systemd".into())));
        arrive().unwrap();
        units.fail(None);
        units.becomes(&name("mdma"), runner::Run::Stopped);
        assert!(matches!(arrive(), Err(ClientError::NotRunning)));
    }

    #[test]
    fn a_door_that_cannot_open_is_shown_and_the_others_open() {
        let root = tempfile::tempdir().unwrap();
        let (log, units) = (MemoryLog::default(), MemoryUnits::new(now));
        let long = "x".repeat(100);
        let hub = hub(&log, &[&long, "utsikt"], &units);
        let mut doors = Doors::new(hub.clone(), instance(root.path()));
        doors.keep();
        let why = problem(&hub).unwrap();
        assert!(why.starts_with(&format!("{long} has no socket of its own: ")));
        assert!(why.ends_with("is too long for a socket"), "{why}");
        let utsikt = through(root.path(), "utsikt");
        utsikt.arrive(sender("utsikt")).unwrap();
    }
}
