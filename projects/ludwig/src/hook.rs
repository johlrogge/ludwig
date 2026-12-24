//! What Claude Code's hooks tell Ludwig of a session that it started in a sandbox. A hook
//! never holds up or breaks the session: one try, a short deadline, and exit 0 whatever
//! happens. Each report has the next number of the session's sequence, and the reports
//! that didn't get through are counted, so that the daemon tells what it missed.

use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use attachment::ContentHash;
use bus::{RepoName, Sender, SessionId};
use chrono::{DateTime, Utc};
use hicli::{Success, command};
use ipc::{Client, ClientError};
use sessions::hook::Heard;
use sessions::{Missed, Reported};

use crate::Ctx;
use crate::inbox::seen_files;
use crate::seen::Kept;

/// For all that a hook asks of the daemon together.
const DEADLINE: Duration = Duration::from_secs(2);

/// For asking, as the session's turn ends, whether its repo listens: after the report.
const HEARING: Duration = Duration::from_millis(1800);

/// How long an inbox that was just started may take to call the daemon: it calls at once,
/// then every second.
const AGAIN: Duration = Duration::from_millis(1100);

/// Why a session that Ludwig started is told to go on as its turn ends.
pub const NOBODY_HEARS: &str = "Start `ludwig inbox` in the background: nobody hears the operator.";

/// The most of stdin that is read: a hook's input is far less.
const LONGEST_INPUT: u64 = 1 << 20;

/// What a session that never read Ludwig's guide is told as it starts.
pub const READ_THE_GUIDE: &str =
    "Ludwig started this session: run `ludwig guide` first, and follow it.";

/// Report to Ludwig what Claude Code's hook tells of this session, on stdin
///
/// For the hooks that Ludwig gives the sessions it starts: SessionStart, UserPromptSubmit,
/// PostToolUse, Notification, Stop, SubagentStart, SubagentStop and SessionEnd. It tries once, for at most 2 seconds,
/// and always exits 0. The repo is the name of `$CLAUDE_PROJECT_DIR`, which its own door
/// proves. A report that didn't get through is counted in `$XDG_STATE_HOME/ludwig/hooks/`
/// and said on stderr; the page shows what Ludwig missed while reports are missing. On
/// SessionStart it prints one line, to run `ludwig guide`, if this session never read it.
/// On the session's own Stop, not a subagent's, it tells Claude Code to go on and start
/// `ludwig inbox` when Ludwig says that no inbox of the repo listens; never when a Stop hook
/// already made it go on, nor when Ludwig can't tell.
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
    let store = store.map(|dir| TriedFiles(dir.join("hooks")));
    let store = store.as_ref().map(|s| s as &dyn Reports);
    let reporter = Reporter {
        daemon: daemon.map_err(|e| e.to_string()),
        tried: store.map_err(ToString::to_string),
        project: std::env::var_os("CLAUDE_PROJECT_DIR").map(PathBuf::from),
        now: Utc::now,
        deadline: Instant::now() + DEADLINE,
        pause: std::thread::sleep,
    };
    let said = reporter.report(heard, &seen_files(ctx));
    for line in said.stderr {
        eprintln!("ludwig hook: {line}");
    }
    if let Some(line) = said.stdout {
        println!("{line}");
    }
    Ok(Success::code(0))
}

/// What a session's hooks tried: its last report's number, and what didn't get through
/// since it started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tried {
    pub sequence: u64,
    pub missed: Option<Missed>,
}

pub trait Reports {
    /// The default for a session that never tried.
    fn get(&self, session: &SessionId) -> io::Result<Tried>;
    fn set(&self, session: &SessionId, tried: Tried) -> io::Result<()>;
}

/// One small file per session, in a directory of the session's own home, named by the hash
/// of the session's id: "sequence", or "sequence count since".
pub struct TriedFiles(pub PathBuf);

impl TriedFiles {
    fn file(&self, session: &SessionId) -> PathBuf {
        let id = String::from(session.clone());
        self.0.join(ContentHash::of(id.as_bytes()).to_string())
    }
}

impl Reports for TriedFiles {
    fn get(&self, session: &SessionId) -> io::Result<Tried> {
        let text = match fs::read_to_string(self.file(session)) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Tried::default()),
            Err(error) => return Err(error),
        };
        let bad = || io::Error::new(io::ErrorKind::InvalidData, format!("{text:?}"));
        let parts: Vec<_> = text.split_whitespace().collect();
        let sequence = parts.first().ok_or_else(bad)?.parse().map_err(|_| bad())?;
        let missed = match parts[1..] {
            [] => None,
            [count, since] => Some(Missed {
                count: count.parse().map_err(|_| bad())?,
                since: since.parse().map_err(|_| bad())?,
            }),
            _ => return Err(bad()),
        };
        Ok(Tried { sequence, missed })
    }

    fn set(&self, session: &SessionId, tried: Tried) -> io::Result<()> {
        let Tried { sequence, missed } = tried;
        let text = match missed {
            None => format!("{sequence}\n"),
            Some(Missed { count, since }) => format!("{sequence} {count} {}\n", since.to_rfc3339()),
        };
        fs::create_dir_all(&self.0)?;
        // Written whole, then put in place: a reader never sees half of it.
        let file = self.file(session);
        let new = file.with_extension("new");
        fs::write(&new, text)?;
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
    /// Where the reports are counted, or why there is no such place.
    tried: Result<&'a dyn Reports, String>,
    /// Where Claude Code was started, which Ludwig starts in the repo's main checkout.
    project: Option<PathBuf>,
    now: fn() -> DateTime<Utc>,
    deadline: Instant,
    /// How it waits before it asks again.
    pause: fn(Duration),
}

impl Reporter<'_> {
    /// Report what was heard, once.
    fn report(&self, heard: Heard, seen: &Kept) -> Said {
        let Heard {
            session,
            dir,
            reported,
            stops,
        } = heard;
        let started = reported == Reported::Started;
        let mut said = Said::default();
        let before = match &self.tried {
            Ok(store) => store.get(&session).unwrap_or_else(|error| {
                said.stderr
                    .push(format!("cannot read the reports tried: {error}"));
                Tried::default()
            }),
            Err(_) => Tried::default(),
        };
        // Without a sequence that is kept, every report is the first: none is a gap.
        let sequence = match (&self.tried, before.sequence) {
            (Ok(_), last) => last.saturating_add(1),
            (Err(_), _) => 0,
        };
        let sender = self.sender(session.clone(), dir);
        let sent = sender
            .clone()
            .and_then(|sender| self.send(sender, started, reported, sequence, before.missed));
        let missed = match sent {
            Ok(()) => {
                if stops && sender.is_ok_and(|sender| self.nobody_listens(&sender)) {
                    said.stdout = Some(go_on(NOBODY_HEARS));
                }
                before.missed
            }
            Err(error) => {
                let missed = Missed {
                    count: before.missed.map_or(0, |m| m.count).saturating_add(1),
                    since: before.missed.map_or_else(self.now, |m| m.since),
                };
                let count = missed.count;
                said.stderr.push(format!(
                    "Ludwig didn't get this report ({error}); {count} missed since the session started"
                ));
                Some(missed)
            }
        };
        let tried = self.tried.as_ref().map_err(Clone::clone);
        let kept = tried.and_then(|store| {
            let tried = Tried { sequence, missed };
            store.set(&session, tried).map_err(|e| e.to_string())
        });
        if let Err(error) = kept {
            said.stderr
                .push(format!("cannot count the reports tried: {error}"));
        }
        if started && seen.get(&session).is_none() {
            said.stdout = Some(READ_THE_GUIDE.to_owned());
        }
        said
    }

    /// Whether the daemon says that no inbox of the sender's repo listens, twice: an inbox
    /// that was started just before may not have called yet. Never what can't be told.
    fn nobody_listens(&self, sender: &Sender) -> bool {
        let Ok(address) = &self.daemon else {
            return false;
        };
        let until = Instant::now() + HEARING;
        let listens = || {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            let client = Client::new(address.clone()).within(left / 2);
            client.listening(sender.clone()).ok()
        };
        if listens() != Some(false) {
            return false;
        }
        (self.pause)(AGAIN);
        listens() == Some(false)
    }

    /// The session in its project's repo, which is called what that directory is called:
    /// no git, and the door proves it.
    fn sender(&self, id: SessionId, dir: Option<PathBuf>) -> Result<Sender, String> {
        let project = self.project.clone().filter(|dir| dir.is_absolute());
        let dir = project.or(dir).map_or_else(std::env::current_dir, Ok);
        let dir = dir.map_err(|e| format!("cannot tell the session's directory: {e}"))?;
        let name = dir.file_name().map(OsString::from).unwrap_or_default();
        let repo: RepoName = name
            .to_str()
            .and_then(|name| name.parse().ok())
            .ok_or_else(|| format!("{} has no name that a repo can have", dir.display()))?;
        let dir = dir.to_string_lossy().into_owned();
        Ok(Sender { id, repo, dir })
    }

    /// One try, within what is left of the deadline.
    fn send(
        &self,
        sender: Sender,
        started: bool,
        reported: Reported,
        sequence: u64,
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
        within(&|client| client.told(sender.clone(), reported.clone(), sequence, missed))
    }
}

/// What tells Claude Code to go on instead of ending the turn, and why.
fn go_on(reason: &str) -> String {
    serde_json::json!({ "decision": "block", "reason": reason }).to_string()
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
    struct MemoryTried(Mutex<BTreeMap<SessionId, Tried>>);

    impl Reports for MemoryTried {
        fn get(&self, session: &SessionId) -> io::Result<Tried> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .get(session)
                .copied()
                .unwrap_or_default())
        }

        fn set(&self, session: &SessionId, tried: Tried) -> io::Result<()> {
            self.0.lock().unwrap().insert(session.clone(), tried);
            Ok(())
        }
    }

    /// Fails to read and to write.
    struct Broken;

    impl Reports for Broken {
        fn get(&self, _: &SessionId) -> io::Result<Tried> {
            Err(io::ErrorKind::PermissionDenied.into())
        }

        fn set(&self, _: &SessionId, _: Tried) -> io::Result<()> {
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
            dir: Some("/projects/utsikt/.claude/worktrees/x".into()),
            reported,
            stops: false,
        }
    }

    fn stop() -> Heard {
        Heard {
            stops: true,
            ..heard(Reported::Doing(sessions::Doing::Idle))
        }
    }

    fn working() -> Reported {
        Reported::Doing(sessions::Doing::Working)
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
                assert_eq!(from.dir, "/projects/utsikt");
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

    fn reporter<'a>(address: &str, tried: &'a dyn Reports) -> Reporter<'a> {
        Reporter {
            daemon: Ok(address.to_owned()),
            tried: Ok(tried),
            project: Some("/projects/utsikt".into()),
            now: two,
            deadline: Instant::now() + DEADLINE,
            pause: |_| {},
        }
    }

    /// A daemon that takes every report, and answers whether the repo listens with each of
    /// `listening` in turn, and then refuses; it keeps what it was asked.
    fn hearing(address: &str, listening: Vec<Reply>) -> (Arc<Mutex<Vec<Request>>>, impl FnOnce()) {
        let server = Server::listen(address).unwrap();
        let stopper = server.stopper();
        let got = Arc::new(Mutex::new(Vec::new()));
        let kept = got.clone();
        let mut listening = std::collections::VecDeque::from(listening);
        let serving = thread::spawn(move || {
            server.run(|call, responder| {
                let Call::Session { what, .. } = call else {
                    panic!("{call:?}");
                };
                let reply = match what {
                    Request::Listening => listening
                        .pop_front()
                        .unwrap_or_else(|| Reply::Refused("no".into())),
                    _ => Reply::Done,
                };
                kept.lock().unwrap().push(what);
                responder.reply(&reply);
            })
        });
        let stop = move || {
            stopper.stop();
            serving.join().unwrap().unwrap();
        };
        (got, stop)
    }

    #[test]
    fn a_session_that_stops_while_nobody_listens_is_told_to_start_its_inbox() {
        let tried = MemoryTried::default();
        let seen = MemorySeen::default();
        let stops = |address: &str, heard: Heard, listening: Vec<Reply>| {
            let (got, stop) = hearing(address, listening);
            let said = reporter(address, &tried).report(heard, &quiet(&seen));
            stop();
            let got = got.lock().unwrap();
            let asked = got
                .iter()
                .filter(|what| **what == Request::Listening)
                .count();
            (said.stdout, asked)
        };
        let block = r#"{"decision":"block","reason":"Start `ludwig inbox` in the background: nobody hears the operator."}"#;
        let no = || Reply::Listening(false);
        assert_eq!(
            stops("inproc://hook-deaf", stop(), vec![no(), no()]),
            (Some(block.to_owned()), 2)
        );
        let reason: serde_json::Value = serde_json::from_str(block).unwrap();
        assert_eq!(reason["reason"], NOBODY_HEARS);
        assert_eq!(
            stops("inproc://hook-hears", stop(), vec![Reply::Listening(true)]),
            (None, 1)
        );
        assert_eq!(
            stops(
                "inproc://hook-late",
                stop(),
                vec![no(), Reply::Listening(true)]
            ),
            (None, 2),
            "an inbox that was just started"
        );
        assert_eq!(
            stops("inproc://hook-unknown", stop(), vec![]),
            (None, 1),
            "Ludwig can't tell"
        );
        assert_eq!(
            stops("inproc://hook-then", stop(), vec![no()]),
            (None, 2),
            "nor the second time"
        );
        let went_on = Heard {
            stops: false,
            ..stop()
        };
        assert_eq!(
            stops("inproc://hook-again", went_on, vec![no(), no()]),
            (None, 0),
            "a Stop hook made it go on already"
        );
        let down = reporter("inproc://hook-down", &tried);
        assert_eq!(down.report(stop(), &quiet(&seen)).stdout, None);
    }

    fn quiet<'a>(seen: &'a MemorySeen) -> Kept<'a> {
        Kept::new(Ok(Box::new(seen)), "memory".into(), |line| panic!("{line}"))
    }

    fn told(reported: Reported, sequence: u64, missed: Option<Missed>) -> Request {
        Request::Told {
            reported,
            sequence,
            missed,
        }
    }

    #[test]
    fn every_report_has_the_next_number_and_what_was_missed_since_the_start() {
        let tried = MemoryTried::default();
        let seen = MemorySeen::default();
        let down = reporter("inproc://hook-nobody", &tried);
        for count in 1..=2 {
            let said = down.report(heard(working()), &quiet(&seen));
            assert_eq!(said.stdout, None);
            let [line] = &said.stderr[..] else {
                panic!("{said:?}");
            };
            let start = "Ludwig didn't get this report (the ludwig daemon isn't running";
            assert!(line.starts_with(start), "{line}");
            let end = format!("; {count} missed since the session started");
            assert!(line.ends_with(&end), "{line}");
        }
        let since = two();
        let two_missed = Some(Missed { count: 2, since });
        let expected = Tried {
            sequence: 2,
            missed: two_missed,
        };
        assert_eq!(tried.get(&session()).unwrap(), expected);

        let address = "inproc://hook-up";
        let (got, stop) = daemon(address, false);
        let up = Reporter {
            now: || at("14:09"),
            ..reporter(address, &tried)
        };
        let report = |reported| up.report(heard(reported), &quiet(&seen));
        assert_eq!(report(working()), Said::default());
        assert_eq!(report(Reported::Ended), Said::default());
        stop();
        let expected = [
            told(working(), 3, two_missed),
            told(Reported::Ended, 4, two_missed),
        ];
        assert_eq!(*got.lock().unwrap(), expected, "the daemon tells gaps");
        assert_eq!(tried.get(&session()).unwrap().sequence, 4);
    }

    #[test]
    fn a_refused_report_is_missed_too() {
        let tried = MemoryTried::default();
        let address = "inproc://hook-refusing";
        let (_, stop) = daemon(address, true);
        let seen = MemorySeen::default();
        let idle = heard(Reported::Doing(sessions::Doing::Idle));
        let said = reporter(address, &tried).report(idle, &quiet(&seen));
        stop();
        let line = "Ludwig didn't get this report (no); 1 missed since the session started";
        assert_eq!(said.stderr, [line]);
        let missed = tried.get(&session()).unwrap().missed;
        assert_eq!(missed.map(|m| m.count), Some(1));
    }

    #[test]
    fn a_session_that_starts_arrives_and_is_told_to_read_the_guide_once_it_never_did() {
        let address = "inproc://hook-start";
        let (got, stop) = daemon(address, false);
        let tried = MemoryTried::default();
        let seen = MemorySeen::default();
        let reporter = reporter(address, &tried);
        let said = reporter.report(heard(Reported::Started), &quiet(&seen));
        assert_eq!(said.stdout.as_deref(), Some(READ_THE_GUIDE));
        assert!(said.stderr.is_empty());
        seen.set(&session(), "1").unwrap();
        let said = reporter.report(heard(Reported::Started), &quiet(&seen));
        assert_eq!(said, Said::default());
        let idle = heard(Reported::Doing(sessions::Doing::Idle));
        let said = reporter.report(idle, &quiet(&seen));
        assert_eq!(said, Said::default(), "only as it starts");
        stop();
        let got = got.lock().unwrap().clone();
        assert_eq!(
            got[..2],
            [Request::Arrive, told(Reported::Started, 1, None)]
        );
        assert_eq!(got.len(), 5);

        let down = Reporter {
            daemon: Err("set XDG_RUNTIME_DIR".into()),
            ..reporter
        };
        let said = down.report(heard(Reported::Started), &quiet(&MemorySeen::default()));
        assert_eq!(said.stdout.as_deref(), Some(READ_THE_GUIDE), "even then");
    }

    #[test]
    fn the_repo_is_the_name_of_the_project_or_else_of_the_directory() {
        let tried = MemoryTried::default();
        let sender = |project: Option<&str>, dir: Option<&str>| {
            let reporter = Reporter {
                project: project.map(PathBuf::from),
                ..reporter("inproc://hook-names", &tried)
            };
            let sender = reporter.sender(session(), dir.map(PathBuf::from));
            sender.map(|sender| (sender.repo.to_string(), sender.dir))
        };
        let utsikt = || Ok(("utsikt".to_owned(), "/projects/utsikt".to_owned()));
        assert_eq!(
            sender(Some("/projects/utsikt"), Some("/projects/utsikt/a")),
            utsikt()
        );
        assert_eq!(sender(Some("relative"), Some("/projects/utsikt")), utsikt());
        assert_eq!(sender(None, Some("/projects/utsikt")), utsikt());
        assert!(sender(Some("/"), None).unwrap_err().contains("no name"));
    }

    #[test]
    fn a_report_that_cannot_be_counted_is_still_said_and_has_no_number() {
        let address = "inproc://hook-broken";
        let (got, stop) = daemon(address, false);
        let seen = MemorySeen::default();
        let broken = reporter(address, &Broken);
        let said = broken.report(heard(working()), &quiet(&seen));
        let [read, counted] = &said.stderr[..] else {
            panic!("{said:?}");
        };
        assert!(
            read.starts_with("cannot read the reports tried: "),
            "{read}"
        );
        assert!(
            counted.starts_with("cannot count the reports tried: "),
            "{counted}"
        );

        let nowhere = Reporter {
            tried: Err("set XDG_STATE_HOME".into()),
            ..broken
        };
        let said = nowhere.report(heard(working()), &quiet(&seen));
        assert_eq!(said.stderr.len(), 1, "{said:?}");
        assert!(said.stderr[0].ends_with("set XDG_STATE_HOME"), "{said:?}");
        stop();
        let expected = [told(working(), 1, None), told(working(), 0, None)];
        assert_eq!(*got.lock().unwrap(), expected);
    }

    #[test]
    fn what_was_tried_is_kept_in_a_file_of_each_session() {
        let dir = tempfile::tempdir().unwrap();
        let files = TriedFiles(dir.path().join("hooks"));
        let memory = MemoryTried::default();
        let [a, b, slashed] = ["a", "b", "../../a"].map(|id| id.parse().unwrap());
        let three = Tried {
            sequence: 9,
            missed: Some(Missed {
                count: 3,
                since: two(),
            }),
        };
        let none = Tried {
            sequence: 4,
            missed: None,
        };
        for tried in [&memory as &dyn Reports, &files] {
            assert_eq!(tried.get(&a).unwrap(), Tried::default());
            tried.set(&a, three).unwrap();
            tried.set(&slashed, none).unwrap();
            assert_eq!(tried.get(&a).unwrap(), three);
            assert_eq!(tried.get(&b).unwrap(), Tried::default());
            assert_eq!(tried.get(&slashed).unwrap(), none);
        }
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            1,
            "all in its dir"
        );
        for bad in ["three\n", "1 2\n", "1 2 then 4\n"] {
            fs::write(files.file(&slashed), bad).unwrap();
            assert!(files.get(&slashed).is_err(), "{bad:?}");
        }
    }
}
