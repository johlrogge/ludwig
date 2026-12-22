//! What Claude Code's hooks tell Ludwig of a session that it started in a sandbox. A hook
//! never holds up or breaks the session: one try, a short deadline, and exit 0 whatever
//! happens. A report that didn't get through is counted, and the next one that does
//! carries the count.

use std::error::Error;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use attachment::ContentHash;
use bus::{RepoName, Sender, SessionId};
use chrono::{DateTime, Utc};
use hicli::{Success, command};
use ipc::{Client, ClientError};
use repos::repo_of;
use sessions::hook::Heard;
use sessions::{Missed, Reported};

use crate::Ctx;
use crate::inbox::seen_files;
use crate::seen::Kept;

/// For all that a hook asks of the daemon together.
const DEADLINE: Duration = Duration::from_secs(2);

/// The most of stdin that is read: a hook's input is far less.
const LONGEST_INPUT: u64 = 1 << 20;

/// What a session that never read Ludwig's guide is told as it starts.
pub const READ_THE_GUIDE: &str =
    "Ludwig started this session: run `ludwig guide` first, and follow it.";

/// Report to Ludwig what Claude Code's hook tells of this session, on stdin
///
/// For the hooks that Ludwig gives the sessions it starts: SessionStart, UserPromptSubmit,
/// PostToolUse, Notification, Stop and SessionEnd. It tries once, for at most 2 seconds,
/// and always exits 0. A report that didn't get through is counted in
/// `$XDG_STATE_HOME/ludwig/hooks/` and said on stderr; the next one that does carries the
/// count, and the page shows it until the session ends. On SessionStart it prints one line,
/// to run `ludwig guide`, if this session never read the guide.
#[command]
pub fn hook(ctx: &Ctx) -> Result<Success, Box<dyn Error>> {
    let mut input = String::new();
    let read = io::stdin().take(LONGEST_INPUT).read_to_string(&mut input);
    if let Err(error) = read {
        eprintln!("ludwig hook: cannot read what Claude Code told: {error}");
        return Ok(Success::code(0));
    }
    let Some(heard) = sessions::hook::read(&input) else {
        return Ok(Success::code(0));
    };
    let daemon = ctx.paths.socket_address();
    let store = ctx.paths.state_dir();
    let store = store.map(|dir| MissedFiles(dir.join("hooks")));
    let store = store.as_ref().map(|s| s as &dyn MissedReports);
    let store = store.map_err(ToString::to_string);
    let reporter = Reporter {
        daemon: daemon.map_err(|e| e.to_string()),
        missed: store,
        now: Utc::now,
        deadline: Instant::now() + DEADLINE,
    };
    let seen = seen_files(ctx);
    let said = reporter.report(heard, |dir| repo_of(dir).map_err(|e| e.to_string()), &seen);
    for line in said.stderr {
        eprintln!("ludwig hook: {line}");
    }
    if let Some(line) = said.stdout {
        println!("{line}");
    }
    Ok(Success::code(0))
}

/// How many reports of each session didn't get through, and since when.
pub trait MissedReports {
    /// `None` if none were missed since the last one that got through.
    fn get(&self, session: &SessionId) -> io::Result<Option<Missed>>;
    fn set(&self, session: &SessionId, missed: Option<Missed>) -> io::Result<()>;
}

/// One small file per session that missed reports, in a directory of the session's own
/// home, named by the hash of the session's id.
pub struct MissedFiles(pub PathBuf);

impl MissedFiles {
    fn file(&self, session: &SessionId) -> PathBuf {
        let id = String::from(session.clone());
        self.0.join(ContentHash::of(id.as_bytes()).to_string())
    }
}

impl MissedReports for MissedFiles {
    fn get(&self, session: &SessionId) -> io::Result<Option<Missed>> {
        let text = match fs::read_to_string(self.file(session)) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let bad = || io::Error::new(io::ErrorKind::InvalidData, format!("{text:?}"));
        let (count, since) = text.trim().split_once(' ').ok_or_else(bad)?;
        Ok(Some(Missed {
            count: count.parse().map_err(|_| bad())?,
            since: since.parse().map_err(|_| bad())?,
        }))
    }

    fn set(&self, session: &SessionId, missed: Option<Missed>) -> io::Result<()> {
        let file = self.file(session);
        let Some(Missed { count, since }) = missed else {
            return match fs::remove_file(file) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                removed => removed,
            };
        };
        fs::create_dir_all(&self.0)?;
        // Written whole, then put in place: a reader never sees half of it.
        let new = file.with_extension("new");
        fs::write(&new, format!("{count} {}\n", since.to_rfc3339()))?;
        fs::rename(new, file)
    }
}

/// What a hook says, on stdout and on stderr.
#[derive(Debug, Default, PartialEq, Eq)]
struct Said {
    stdout: Option<String>,
    stderr: Vec<String>,
}

struct Reporter<'a> {
    /// The daemon's address, or why it isn't known.
    daemon: Result<String, String>,
    /// Where missed reports are counted, or why there is no such place.
    missed: Result<&'a dyn MissedReports, String>,
    now: fn() -> DateTime<Utc>,
    deadline: Instant,
}

impl Reporter<'_> {
    /// Report what was heard, once; `repo_in` tells the repo of the session's directory.
    fn report(
        &self,
        heard: Heard,
        repo_in: impl FnOnce(&Path) -> Result<RepoName, String>,
        seen: &Kept,
    ) -> Said {
        let Heard {
            session,
            dir,
            reported,
        } = heard;
        let started = reported == Reported::Started;
        let mut said = Said::default();
        let before = match &self.missed {
            Ok(store) => store.get(&session).unwrap_or_else(|error| {
                said.stderr
                    .push(format!("cannot read the missed reports: {error}"));
                None
            }),
            Err(_) => None,
        };
        let dir = dir.map_or_else(std::env::current_dir, Ok);
        let sent = dir
            .map_err(|e| format!("cannot tell the session's directory: {e}"))
            .and_then(|dir| {
                Ok(Sender {
                    id: session.clone(),
                    repo: repo_in(&dir)?,
                    dir: dir.to_string_lossy().into_owned(),
                })
            })
            .and_then(|sender| self.send(sender, started, reported, before));
        let after = match sent {
            Ok(()) => None,
            Err(error) => {
                let missed = Missed {
                    count: before.map_or(0, |before| before.count).saturating_add(1),
                    since: before.map_or_else(self.now, |before| before.since),
                };
                let count = missed.count;
                said.stderr.push(format!(
                    "Ludwig didn't get this report ({error}); {count} missed so far"
                ));
                Some(missed)
            }
        };
        if after != before {
            let kept = self.missed.as_ref().map_err(Clone::clone);
            let kept = kept.and_then(|store| store.set(&session, after).map_err(|e| e.to_string()));
            if let Err(error) = kept {
                said.stderr
                    .push(format!("cannot count the missed reports: {error}"));
            }
        }
        if started && seen.get(&session).is_none() {
            said.stdout = Some(READ_THE_GUIDE.to_owned());
        }
        said
    }

    /// One try, within what is left of the deadline.
    fn send(
        &self,
        sender: Sender,
        started: bool,
        reported: Reported,
        missed: Option<Missed>,
    ) -> Result<(), String> {
        let address = self.daemon.as_ref().map_err(Clone::clone)?;
        let within = |call: &dyn Fn(Client) -> Result<(), ClientError>| {
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("no time was left".to_owned());
            }
            // Sending and the reply each have half of it.
            let client = Client::new(address.clone()).within(left / 2);
            call(client).map_err(|e| e.to_string())
        };
        if started {
            within(&|client| client.arrive(sender.clone()))?;
        }
        within(&|client| client.told(sender.clone(), reported.clone(), missed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seen::{GuideSeen, MemorySeen};
    use ipc::{Call, Reply, Request, Server};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use std::thread;

    #[derive(Default)]
    struct MemoryMissed(Mutex<BTreeMap<SessionId, Missed>>);

    impl MissedReports for MemoryMissed {
        fn get(&self, session: &SessionId) -> io::Result<Option<Missed>> {
            Ok(self.0.lock().unwrap().get(session).copied())
        }

        fn set(&self, session: &SessionId, missed: Option<Missed>) -> io::Result<()> {
            let mut all = self.0.lock().unwrap();
            match missed {
                Some(missed) => all.insert(session.clone(), missed),
                None => all.remove(session),
            };
            Ok(())
        }
    }

    /// Fails to read and to write.
    struct Broken;

    impl MissedReports for Broken {
        fn get(&self, _: &SessionId) -> io::Result<Option<Missed>> {
            Err(io::ErrorKind::PermissionDenied.into())
        }

        fn set(&self, _: &SessionId, _: Option<Missed>) -> io::Result<()> {
            Err(io::ErrorKind::ReadOnlyFilesystem.into())
        }
    }

    fn at(time: &str) -> DateTime<Utc> {
        format!("2026-12-22T{time}:00Z").parse().unwrap()
    }

    fn two() -> DateTime<Utc> {
        at("14:02")
    }

    fn session() -> SessionId {
        "a".parse().unwrap()
    }

    fn heard(reported: Reported) -> Heard {
        Heard {
            session: session(),
            dir: Some("/projects/utsikt".into()),
            reported,
        }
    }

    fn utsikt(dir: &Path) -> Result<RepoName, String> {
        assert_eq!(dir, Path::new("/projects/utsikt"));
        Ok("utsikt".parse().unwrap())
    }

    /// A daemon that takes every report and keeps what it got, or refuses them all.
    fn daemon(address: &str, refuse: bool) -> (Arc<Mutex<Vec<Request>>>, impl FnOnce()) {
        let server = Server::listen(address).unwrap();
        let stopper = server.stopper();
        let got = Arc::new(Mutex::new(Vec::new()));
        let kept = got.clone();
        let serving = thread::spawn(move || {
            server.run(|call, responder| {
                let Call::Session { from, what } = call else {
                    panic!("{call:?}");
                };
                assert_eq!(String::from(from.id), "a");
                assert_eq!(from.repo.to_string(), "utsikt");
                kept.lock().unwrap().push(what);
                let reply = if refuse {
                    Reply::Refused("no".into())
                } else {
                    Reply::Done
                };
                responder.reply(&reply);
            })
        });
        let stop = move || {
            stopper.stop();
            serving.join().unwrap().unwrap();
        };
        (got, stop)
    }

    fn reporter<'a>(address: &str, missed: &'a dyn MissedReports) -> Reporter<'a> {
        Reporter {
            daemon: Ok(address.to_owned()),
            missed: Ok(missed),
            now: two,
            deadline: Instant::now() + DEADLINE,
        }
    }

    fn quiet<'a>(seen: &'a MemorySeen) -> Kept<'a> {
        Kept::new(Ok(Box::new(seen)), "memory".into(), |line| panic!("{line}"))
    }

    #[test]
    fn a_report_that_gets_through_carries_those_that_did_not() {
        let missed = MemoryMissed::default();
        let seen = MemorySeen::default();
        let working = || Reported::Doing(sessions::Doing::Working);
        let down = reporter("inproc://hook-nobody", &missed);
        for count in 1..=2 {
            let said = down.report(heard(working()), utsikt, &quiet(&seen));
            assert_eq!(said.stdout, None);
            let [line] = &said.stderr[..] else {
                panic!("{said:?}");
            };
            assert!(
                line.starts_with("Ludwig didn't get this report (the ludwig daemon isn't running")
            );
            assert!(
                line.ends_with(&format!("; {count} missed so far")),
                "{line}"
            );
        }
        let since = two();
        assert_eq!(
            missed.get(&session()).unwrap(),
            Some(Missed { count: 2, since })
        );

        let address = "inproc://hook-up";
        let (got, stop) = daemon(address, false);
        let up = Reporter {
            now: || at("14:09"),
            ..reporter(address, &missed)
        };
        assert_eq!(
            up.report(heard(working()), utsikt, &quiet(&seen)),
            Said::default()
        );
        assert_eq!(
            up.report(heard(Reported::Ended), utsikt, &quiet(&seen)),
            Said::default()
        );
        stop();
        let reported = |reported, missed| Request::Told { reported, missed };
        let carried = Some(Missed { count: 2, since });
        assert_eq!(
            *got.lock().unwrap(),
            [
                reported(working(), carried),
                reported(Reported::Ended, None)
            ]
        );
        assert_eq!(missed.get(&session()).unwrap(), None);
    }

    #[test]
    fn a_refused_report_is_missed_too() {
        let missed = MemoryMissed::default();
        let address = "inproc://hook-refusing";
        let (_, stop) = daemon(address, true);
        let seen = MemorySeen::default();
        let reported = heard(Reported::Doing(sessions::Doing::Idle));
        let said = reporter(address, &missed).report(reported, utsikt, &quiet(&seen));
        stop();
        assert_eq!(
            said.stderr,
            ["Ludwig didn't get this report (no); 1 missed so far"]
        );
        assert_eq!(missed.get(&session()).unwrap().map(|m| m.count), Some(1));
    }

    #[test]
    fn a_session_that_starts_arrives_and_is_told_to_read_the_guide_once_it_never_did() {
        let address = "inproc://hook-start";
        let (got, stop) = daemon(address, false);
        let missed = MemoryMissed::default();
        let seen = MemorySeen::default();
        let reporter = reporter(address, &missed);
        let said = reporter.report(heard(Reported::Started), utsikt, &quiet(&seen));
        assert_eq!(said.stdout.as_deref(), Some(READ_THE_GUIDE));
        assert!(said.stderr.is_empty());
        seen.set(&session(), "1").unwrap();
        let said = reporter.report(heard(Reported::Started), utsikt, &quiet(&seen));
        assert_eq!(said, Said::default());
        let idle = heard(Reported::Doing(sessions::Doing::Idle));
        let said = reporter.report(idle, utsikt, &quiet(&seen));
        assert_eq!(said, Said::default(), "only as it starts");
        stop();
        let started = Request::Told {
            reported: Reported::Started,
            missed: None,
        };
        let got = got.lock().unwrap().clone();
        assert_eq!(got[..2], [Request::Arrive, started]);
        assert_eq!(got.len(), 5);

        let down = Reporter {
            daemon: Err("set XDG_RUNTIME_DIR".into()),
            ..reporter
        };
        let said = down.report(
            heard(Reported::Started),
            utsikt,
            &quiet(&MemorySeen::default()),
        );
        assert_eq!(said.stdout.as_deref(), Some(READ_THE_GUIDE), "even then");
    }

    #[test]
    fn a_report_that_cannot_be_counted_is_still_said() {
        let seen = MemorySeen::default();
        let working = || heard(Reported::Doing(sessions::Doing::Working));
        let broken = reporter("inproc://hook-broken", &Broken);
        let said = broken.report(working(), utsikt, &quiet(&seen));
        let [read, missed, counted] = &said.stderr[..] else {
            panic!("{said:?}");
        };
        assert!(
            read.starts_with("cannot read the missed reports: "),
            "{read}"
        );
        assert!(missed.ends_with("; 1 missed so far"), "{missed}");
        assert!(
            counted.starts_with("cannot count the missed reports: "),
            "{counted}"
        );

        let nowhere = Reporter {
            missed: Err("set XDG_STATE_HOME".into()),
            ..broken
        };
        let said = nowhere.report(working(), utsikt, &quiet(&seen));
        assert_eq!(said.stderr.len(), 2, "{said:?}");
        assert!(said.stderr[1].ends_with("set XDG_STATE_HOME"), "{said:?}");
        let no_repo = |_: &Path| Err("not a repo".to_owned());
        let said = nowhere.report(working(), no_repo, &quiet(&seen));
        assert!(said.stderr[0].starts_with("Ludwig didn't get this report (not a repo)"));
    }

    #[test]
    fn missed_reports_are_counted_in_a_file_of_each_session() {
        let dir = tempfile::tempdir().unwrap();
        let files = MissedFiles(dir.path().join("hooks"));
        let memory = MemoryMissed::default();
        let [a, b, slashed] = ["a", "b", "../../a"].map(|id| id.parse().unwrap());
        let three = Some(Missed {
            count: 3,
            since: two(),
        });
        for missed in [&memory as &dyn MissedReports, &files] {
            assert_eq!(missed.get(&a).unwrap(), None);
            missed.set(&a, three).unwrap();
            missed.set(&slashed, three).unwrap();
            assert_eq!(missed.get(&a).unwrap(), three);
            assert_eq!(missed.get(&b).unwrap(), None);
            missed.set(&a, None).unwrap();
            missed.set(&b, None).unwrap();
            assert_eq!(missed.get(&a).unwrap(), None);
            assert_eq!(missed.get(&slashed).unwrap(), three);
        }
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            1,
            "all in its dir"
        );
        let file = files.file(&slashed);
        fs::write(&file, "three\n").unwrap();
        assert!(files.get(&slashed).is_err());
    }
}
