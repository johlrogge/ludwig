//! What a run leaves behind in files, so that Ludwig can tell how it ended, also after a
//! restart of its own. They are next to the terminal's socket.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

use crate::{Memory, Run, Why};

/// The unit's own process, which runs dtach. `$0` is where the files are. dtach ends with 1
/// whatever happened, so this ends well only if the run's end was recorded or asked for.
/// Then systemd forgets the unit; otherwise it keeps it as failed, with the time.
pub const UNIT: &str = r#": >|"$0.started"
trap 'if [ -e "$0.asked" ]; then exit 0; else exit 1; fi' TERM
"$@"
[ -e "$0.ended" ] || [ -e "$0.asked" ]
"#;

/// Runs in the terminal, in a login shell of the operator: a unit gets hardly any
/// environment by itself, and must not get the daemon's. It runs its arguments and records
/// how that ended, with what the kernel says about memory: of this unit, and of the slice
/// around it, before and after. The record appears complete or not at all.
pub const SESSION: &str = r#"ludwig_group=/sys/fs/cgroup$(cut -d: -f3- /proc/self/cgroup)
cat "${ludwig_group%/*}/memory.events.local" >|"$0.begun" 2>/dev/null
"$@"
ludwig_code=$?
{
  echo "$ludwig_code"
  cat "$ludwig_group/memory.events"
  echo before
  cat "$0.begun"
  echo after
  cat "${ludwig_group%/*}/memory.events.local"
  echo end
} >|"$0.ended.new" 2>/dev/null && mv -f "$0.ended.new" "$0.ended"
"#;

const STARTED: &str = ".started";
const BEGUN: &str = ".begun";
const ENDED: &str = ".ended";
const ENDED_NEW: &str = ".ended.new";
/// Ludwig writes it before it asks systemd to stop the run.
const ASKED: &str = ".asked";

/// What a program ends with that was killed, by SIGKILL.
const KILLED: u8 = 128 + 9;

/// The files of a repo's latest run.
pub struct Trace {
    base: PathBuf,
}

impl Trace {
    /// `base` is their path up to the endings.
    pub fn new(base: PathBuf) -> Self {
        Self { base }
    }

    fn file(&self, ending: &str) -> PathBuf {
        with_ending(&self.base, ending)
    }

    pub fn clear(&self) -> io::Result<()> {
        for ending in [STARTED, BEGUN, ENDED, ENDED_NEW, ASKED] {
            unless_missing(fs::remove_file(self.file(ending)))?;
        }
        Ok(())
    }

    pub fn ask(&self) -> io::Result<()> {
        fs::write(self.file(ASKED), "")
    }

    pub fn take_back(&self) -> io::Result<()> {
        unless_missing(fs::remove_file(self.file(ASKED))).map(drop)
    }

    /// What became of a run without a process. `unit` is what systemd says of a unit that
    /// failed; it knows nothing of one that ended well, or never was.
    pub fn outcome(&self, unit: Option<FailedUnit>) -> io::Result<Run> {
        if self.file(ASKED).try_exists()? {
            return Ok(Run::Stopped);
        }
        let failed_at = unit.as_ref().map(|unit| unit.at);
        let file = self.file(ENDED);
        if let Some(text) = unless_missing(fs::read(&file)).transpose() {
            let at = fs::metadata(&file).and_then(|m| m.modified()).ok();
            let at = at.map(DateTime::<Utc>::from).or(failed_at);
            let ending = text.ok().and_then(|text| ending(&text));
            return Ok(match ending {
                Some(None) => Run::Stopped,
                Some(Some(why)) => Run::Failed { at, why },
                None => Run::Failed {
                    at,
                    why: Why::Unreadable,
                },
            });
        }
        if unit.is_none() && !self.file(STARTED).try_exists()? {
            return Ok(Run::Stopped);
        }
        let begun = self.file(BEGUN).try_exists()?;
        let why = match unit {
            Some(unit) if unit.result == "oom-kill" => Why::OutOfMemory(Memory::Unsure),
            _ if !begun => Why::NeverBegan,
            _ => Why::Lost,
        };
        Ok(Run::Failed { at: failed_at, why })
    }
}

pub struct FailedUnit<'a> {
    pub at: DateTime<Utc>,
    /// systemd's word for how it failed.
    pub result: &'a str,
}

/// How a run ended, from what [`SESSION`] wrote: `None` if that can't be read, and
/// `Some(None)` if it ended well.
fn ending(text: &[u8]) -> Option<Option<Why>> {
    let text = std::str::from_utf8(text).ok()?.strip_suffix("\nend\n")?;
    let (own, slice) = text.split_once("\nbefore\n")?;
    let code: u8 = own.lines().next()?.parse().ok()?;
    if code == 0 {
        return Some(None);
    }
    let killed_for_memory = code == KILLED && count(own, "oom_kill") > Some(0);
    Some(Some(if killed_for_memory {
        Why::OutOfMemory(memory(own, slice))
    } else {
        Why::ExitCode(code)
    }))
}

/// Which memory ran out. The kernel counts in `oom` how often a group reached its limit.
fn memory(own: &str, slice: &str) -> Memory {
    let (before, after) = slice.split_once("after").unwrap_or_default();
    let shared = count(after, "oom").zip(count(before, "oom"));
    let shared = shared.map(|(after, before)| after > before);
    match (count(own, "oom").map(|n| n > 0), shared) {
        (Some(true), Some(false)) => Memory::Own,
        (Some(false), Some(true)) => Memory::Shared,
        (Some(false), Some(false)) => Memory::Computer,
        _ => Memory::Unsure,
    }
}

fn count(events: &str, event: &str) -> Option<u64> {
    let lines = events.lines().filter_map(|line| line.split_once(' '));
    let (_, count) = { lines }.find(|(name, _)| *name == event)?;
    count.parse().ok()
}

pub fn unless_missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// `path` with `ending` after it.
pub fn with_ending(path: &Path, ending: &str) -> PathBuf {
    let mut path = OsString::from(path);
    path.push(ending);
    path.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, ExitStatus};

    fn at() -> DateTime<Utc> {
        DateTime::from_timestamp(5, 0).unwrap()
    }

    fn failed(result: &str) -> Option<FailedUnit<'_>> {
        Some(FailedUnit { at: at(), result })
    }

    fn why(run: Run) -> Why {
        match run {
            Run::Failed { why, .. } => why,
            other => panic!("{other:?}"),
        }
    }

    /// Run the unit's script the way systemd does, with this in the place of dtach.
    fn unit(trace: &Trace, terminal: &[&str]) -> ExitStatus {
        let mut unit = Command::new("/bin/sh");
        unit.args(["-c", UNIT]).arg(&trace.base).args(terminal);
        unit.status().unwrap()
    }

    /// The same, with a terminal that works and this session in it.
    fn session(trace: &Trace, session: &[&str]) -> ExitStatus {
        let base = trace.base.to_str().unwrap();
        unit(
            trace,
            &[&["/bin/sh", "-c", SESSION, base], session].concat(),
        )
    }

    #[test]
    fn the_scripts_record_how_a_session_ended() {
        let root = tempfile::tempdir().unwrap();
        for name in ["plain", "a b", "it's $HOME `x` \"q\" %h\\x20;", "å\n*"] {
            let trace = Trace::new(root.path().join(name));
            assert!(session(&trace, &["true"]).success());
            assert_eq!(trace.outcome(None).unwrap(), Run::Stopped, "{name}");
            assert!(session(&trace, &["sh", "-c", "exit \"$1\"", "$0", "7"]).success());
            let run = trace.outcome(None).unwrap();
            assert!(matches!(run, Run::Failed { at: Some(_), .. }));
            assert_eq!(why(run), Why::ExitCode(7), "{name}");
            assert!(session(&trace, &["/no/such/program"]).success());
            assert_eq!(why(trace.outcome(None).unwrap()), Why::ExitCode(127));
            assert!(!trace.file(ENDED_NEW).exists());

            trace.clear().unwrap();
            assert_eq!(trace.outcome(None).unwrap(), Run::Stopped);
        }
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_session_that_is_killed_in_the_middle_is_lost() {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("a b"));
        let status = session(&trace, &["sh", "-c", "kill -9 $PPID"]);
        assert_eq!(status.code(), Some(1), "systemd keeps the unit as failed");
        for unit in [failed("exit-code"), None] {
            let at = unit.as_ref().map(|_| at());
            let why = Why::Lost;
            assert_eq!(trace.outcome(unit).unwrap(), Run::Failed { at, why });
        }
        // Half a record, from a kill while it was written.
        fs::write(trace.file(ENDED_NEW), "7\nlow").unwrap();
        assert_eq!(why(trace.outcome(None).unwrap()), Why::Lost);
    }

    #[test]
    fn a_terminal_that_does_not_start_is_told_apart() {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("utsikt"));
        assert_eq!(unit(&trace, &["false"]).code(), Some(1));
        let run = trace.outcome(failed("exit-code")).unwrap();
        let why = Why::NeverBegan;
        assert_eq!(
            run,
            Run::Failed {
                at: Some(at()),
                why
            }
        );
    }

    #[test]
    fn only_a_stop_that_ludwig_asked_for_ends_well() {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("utsikt"));
        let terminated = ["sh", "-c", "kill -TERM $PPID"];
        assert_eq!(unit(&trace, &terminated).code(), Some(1));
        trace.ask().unwrap();
        assert_eq!(unit(&trace, &terminated).code(), Some(0));
        // Also if it had to be killed, or had another ending first.
        assert_eq!(trace.outcome(failed("timeout")).unwrap(), Run::Stopped);
        fs::write(trace.file(ENDED), "143\nbefore\nafter\nend\n").unwrap();
        assert_eq!(trace.outcome(None).unwrap(), Run::Stopped);
        trace.take_back().unwrap();
        assert_eq!(why(trace.outcome(None).unwrap()), Why::ExitCode(143));
    }

    #[test]
    fn a_broken_record_is_a_failure_of_that_run() {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("utsikt"));
        for text in [&b""[..], b"x\nbefore\nafter\nend\n", b"7\n", b"\xff\nend\n"] {
            fs::write(trace.file(ENDED), text).unwrap();
            assert_eq!(why(trace.outcome(None).unwrap()), Why::Unreadable);
        }
        trace.clear().unwrap();
        fs::create_dir(trace.file(ENDED)).unwrap();
        assert_eq!(why(trace.outcome(None).unwrap()), Why::Unreadable);
    }

    #[test]
    fn a_kill_for_memory_says_whose_limit_it_was() {
        let events = |oom, kills| format!("max 9\noom {oom}\noom_kill {kills}\n");
        let run = |code: u8, own: (u32, u32), slice: (u32, u32)| {
            let (before, after) = (events(slice.0, 0), events(slice.1, 0));
            let own = events(own.0, own.1);
            let text = format!("{code}\n{own}before\n{before}after\n{after}end\n");
            ending(text.as_bytes()).unwrap()
        };
        let memory = |memory| Some(Why::OutOfMemory(memory));
        assert_eq!(run(137, (1, 1), (4, 4)), memory(Memory::Own));
        assert_eq!(run(137, (0, 1), (4, 5)), memory(Memory::Shared));
        assert_eq!(run(137, (1, 1), (4, 5)), memory(Memory::Unsure));
        assert_eq!(run(137, (0, 1), (4, 4)), memory(Memory::Computer));
        assert_eq!(run(137, (0, 0), (4, 4)), Some(Why::ExitCode(137)));
        assert_eq!(run(1, (1, 1), (4, 4)), Some(Why::ExitCode(1)));
        assert_eq!(
            run(0, (3, 3), (4, 5)),
            None,
            "a compiler was killed, not it"
        );

        let silent = b"137\noom_kill 1\nbefore\nafter\nend\n";
        assert_eq!(ending(silent), Some(memory(Memory::Unsure)));
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("utsikt"));
        let killed = trace.outcome(failed("oom-kill")).unwrap();
        assert_eq!(why(killed), Why::OutOfMemory(Memory::Unsure));
    }
}
