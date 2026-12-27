//! What a run leaves behind in files, so that Ludwig can tell how it ended, also after a
//! restart of its own. They are next to the terminal's socket.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

use crate::{Begun, Conversation, Memory, Run, Why, last_lines};

/// The unit's own process, which runs dtach. `$0` is where the files are. dtach ends with 1
/// whatever happened, so this ends well only if the run's end was recorded or asked for.
/// Then systemd forgets the unit; otherwise it keeps it as failed, with the time.
pub const UNIT: &str = r#": >|"$0.started"
trap 'if [ -e "$0.asked" ]; then exit 0; else exit 1; fi' TERM
"$@"
[ -e "$0.ended" ] || [ -e "$0.asked" ]
"#;

/// Runs in the terminal, around the sandbox: what it writes is out of the session's reach,
/// and so are the control groups that it reads. Its arguments are `script` and [`RELAY`],
/// then what to run. That runs under `script`, which relays what it shows to a fifo, of
/// which `tail` keeps the end, and it records how that ended, with what the kernel says
/// about memory: of this unit, and of the slice around it, before and after. Both records
/// appear complete or not at all, the end of the output first.
///
/// The shell holds the fifo open while `script` runs, so `tail` sees its end also when
/// `script` never opened it, and `script` never waits for a reader. A `tail` that can't
/// write drains the fifo instead, so the session never waits for it. Without a fifo the
/// session runs all the same, as it is worth more than its last lines, and keeps none.
const SESSION: &str = r#"ludwig_group=/sys/fs/cgroup$(cut -d: -f3- /proc/self/cgroup)
cat "${ludwig_group%/*}/memory.events.local" >|"$0.begun" 2>/dev/null
ludwig_script=$1
ludwig_relay=$2
shift 2
ludwig_code=
ludwig_tail=
rm -f "$0.out"
if mkfifo -m 600 "$0.out"; then
  {
    export LUDWIG_ARGS=$#
    ludwig_n=0
    for ludwig_arg; do
      ludwig_n=$((ludwig_n + 1))
      export "LUDWIG_ARG_$ludwig_n=$ludwig_arg"
    done
    {
      if tail -c 65536 >|"$0.last.new"; then
        mv -f "$0.last.new" "$0.last"
      else
        cat >/dev/null
      fi
    } <"$0.out" 3>&- &
    ludwig_tail=$!
    SHELL=/bin/sh "$ludwig_script" -q -f -e -E never -O "$0.out" -c "$ludwig_relay" 3>&-
    ludwig_code=$?
  } 3<>"$0.out"
  [ -z "$ludwig_tail" ] || wait "$ludwig_tail"
  rm -f "$0.out"
fi
if [ -z "$ludwig_code" ]; then
  "$@"
  ludwig_code=$?
fi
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

/// What `script` runs, as a command for a shell: the arguments that [`SESSION`] gave it in
/// the environment, as `script` takes no arguments for its command. They are never part of
/// a script, and gone from the environment before they run.
const RELAY: &str = r#"ludwig_i=1
set --
while [ "$ludwig_i" -le "$LUDWIG_ARGS" ]; do
  eval "set -- \"\$@\" \"\$LUDWIG_ARG_$ludwig_i\""
  unset "LUDWIG_ARG_$ludwig_i"
  ludwig_i=$((ludwig_i + 1))
done
unset LUDWIG_ARGS ludwig_i
exec "$@"
"#;

/// What runs in a run's terminal: `command`, under the `script` at that path, recorded in
/// the trace whose files begin with `base`.
pub fn relayed(base: &Path, script: &Path, command: Vec<OsString>) -> Vec<OsString> {
    let around = [OsStr::new("/bin/sh"), "-c".as_ref(), SESSION.as_ref()];
    let around = around
        .into_iter()
        .chain([base.as_os_str(), script.as_os_str()]);
    let around = around.chain([OsStr::new(RELAY)]).map(OsStr::to_owned);
    around.chain(command).collect()
}

const STARTED: &str = ".started";
const BEGUN: &str = ".begun";
const ENDED: &str = ".ended";
const ENDED_NEW: &str = ".ended.new";
/// Ludwig writes it before it asks systemd to stop the run.
const ASKED: &str = ".asked";
/// Ludwig writes how the run begins, before it is started.
const CONVERSATION: &str = ".conversation";
/// The fifo that `script` writes to, while the run goes on.
const OUT: &str = ".out";
/// The end of what the run showed in its terminal, once that has ended.
const LAST: &str = ".last";
const LAST_NEW: &str = ".last.new";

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
        let endings = [STARTED, BEGUN, ENDED, ENDED_NEW, ASKED];
        let endings = endings
            .into_iter()
            .chain([CONVERSATION, OUT, LAST, LAST_NEW]);
        for ending in endings {
            unless_missing(fs::remove_file(self.file(ending)))?;
        }
        Ok(())
    }

    /// Note how the run that is about to start begins.
    pub fn begin(&self, conversation: Conversation) -> io::Result<()> {
        let word = match conversation {
            Conversation::New => "new",
            Conversation::Latest => "latest",
        };
        fs::write(self.file(CONVERSATION), word)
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
            return match ending {
                Some(None) => Ok(Run::Stopped),
                Some(Some(why)) => self.failed(at, why),
                None => self.failed(at, Why::Unreadable),
            };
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
        self.failed(failed_at, why)
    }

    /// A run that failed, with how it began and what its terminal showed last.
    fn failed(&self, at: Option<DateTime<Utc>>, why: Why) -> io::Result<Run> {
        let last = unless_missing(fs::read(self.file(LAST)))?;
        Ok(Run::Failed {
            at,
            why,
            begun: self.begun()?,
            last: last.map(|bytes| last_lines(&bytes)).unwrap_or_default(),
        })
    }

    /// How the run began, as Ludwig noted it, from when its unit started.
    fn begun(&self) -> io::Result<Option<Begun>> {
        let Some(word) = unless_missing(fs::read(self.file(CONVERSATION)))? else {
            return Ok(None);
        };
        let conversation = match &word[..] {
            b"new" => Conversation::New,
            b"latest" => Conversation::Latest,
            _ => return Ok(None),
        };
        let started = [STARTED, CONVERSATION].into_iter().find_map(|ending| {
            let modified = fs::metadata(self.file(ending)).and_then(|m| m.modified());
            modified.ok()
        });
        Ok(started.map(|at| Begun {
            conversation,
            at: at.into(),
        }))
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
    use crate::Last;
    use std::process::{Command, ExitStatus, Stdio};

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
        unit.stdin(Stdio::null()).stdout(Stdio::null());
        unit.status().unwrap()
    }

    /// The same, with a terminal that works and this session in it, under the `script` on
    /// the PATH.
    fn session(trace: &Trace, session: &[&str]) -> ExitStatus {
        under(trace, "script", session)
    }

    /// The same, under this program in the place of `script`.
    fn under(trace: &Trace, script: &str, session: &[&str]) -> ExitStatus {
        let session = session.iter().map(OsString::from).collect();
        let relayed = relayed(&trace.base, Path::new(script), session);
        let relayed: Vec<_> = relayed.iter().map(|arg| arg.to_str().unwrap()).collect();
        unit(trace, &relayed)
    }

    fn last(run: &Run) -> Vec<String> {
        match run {
            Run::Failed { last, .. } => last.0.clone(),
            other => panic!("{other:?}"),
        }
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
        // Its parent is `script`, whose parent records how the session ended.
        let killed = "kill -9 \"$(cut -d' ' -f4 /proc/$PPID/stat)\"";
        let status = session(&trace, &["sh", "-c", killed]);
        assert_eq!(status.code(), Some(1), "systemd keeps the unit as failed");
        for unit in [failed("exit-code"), None] {
            let at = unit.as_ref().map(|_| at());
            let why = Why::Lost;
            let (begun, last) = (None, Last::default());
            let lost = Run::Failed {
                at,
                why,
                begun,
                last,
            };
            assert_eq!(trace.outcome(unit).unwrap(), lost);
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
                why,
                begun: None,
                last: Last::default(),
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

    #[test]
    fn a_failed_run_keeps_the_last_lines_of_its_terminal() {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("it's $HOME"));
        let failing = ["sh", "-c", "printf 'No conversation found\\n'; exit 1"];
        assert!(session(&trace, &failing).success());
        let run = trace.outcome(None).unwrap();
        assert_eq!(why(run.clone()), Why::ExitCode(1));
        assert_eq!(last(&run), ["No conversation found"]);
        assert!(!trace.file(OUT).exists(), "no fifo is left");
        assert!(!trace.file(LAST_NEW).exists());

        let silent = ["sh", "-c", "exit 1"];
        assert!(session(&trace, &silent).success());
        assert_eq!(last(&trace.outcome(None).unwrap()), Vec::<String>::new());

        assert!(session(&trace, &["sh", "-c", "echo fine"]).success());
        assert_eq!(trace.outcome(None).unwrap(), Run::Stopped);
    }

    #[test]
    fn a_script_that_ends_before_it_opens_the_fifo_is_a_failure_and_no_hang() {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("utsikt"));
        // It takes no options, never opens its log, and ends with 1.
        assert!(under(&trace, "false", &["echo", "never"]).success());
        let run = trace.outcome(None).unwrap();
        assert_eq!(why(run.clone()), Why::ExitCode(1));
        assert_eq!(last(&run), Vec::<String>::new());
        assert!(!trace.file(OUT).exists());
        assert!(under(&trace, "/no/such/script", &["true"]).success());
        assert_eq!(why(trace.outcome(None).unwrap()), Why::ExitCode(127));
    }

    #[test]
    fn without_a_fifo_the_session_runs_and_keeps_no_lines() {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("utsikt"));
        // Where the fifo goes, a directory that can't be removed.
        fs::create_dir(trace.file(OUT)).unwrap();
        fs::write(trace.file(OUT).join("file"), "").unwrap();
        let failing = ["sh", "-c", "echo 'the reason'; exit 5"];
        assert!(session(&trace, &failing).success());
        let run = trace.outcome(None).unwrap();
        assert_eq!(why(run.clone()), Why::ExitCode(5));
        assert_eq!(last(&run), Vec::<String>::new());
    }

    #[test]
    fn a_tail_that_cannot_write_never_holds_the_session_up() {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("utsikt"));
        fs::create_dir(trace.file(LAST_NEW)).unwrap();
        // More than a pipe holds, which nothing would read.
        let long = ["sh", "-c", "seq 1 200000; exit 3"];
        assert!(session(&trace, &long).success());
        let run = trace.outcome(None).unwrap();
        assert_eq!(why(run.clone()), Why::ExitCode(3));
        assert_eq!(last(&run), Vec::<String>::new());
        assert!(!trace.file(OUT).exists());
    }

    #[test]
    fn only_the_end_of_a_long_output_is_kept() {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("utsikt"));
        let long = ["sh", "-c", "seq 1 200000; echo end; exit 3"];
        assert!(session(&trace, &long).success());
        assert_eq!(fs::metadata(trace.file(LAST)).unwrap().len(), 65536);
        let lines = last(&trace.outcome(None).unwrap());
        let mut expected: Vec<_> = (199_982..=200_000).map(|n| n.to_string()).collect();
        expected.push("end".into());
        assert_eq!(lines, expected);
    }

    #[test]
    fn what_runs_under_script_gets_its_arguments_as_they_are_and_nothing_else() {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("utsikt"));
        let odd = ["$(echo no)", "`echo no`", "'q' \"d\" \\", "a  b", "%s"];
        // Each argument on a line, then how many of the trace's files it has open, and how
        // many of the variables that brought the arguments it still has.
        let shown = r#"printf '<%s>\n' "$@"
ls -l /proc/$$/fd | grep -c utsikt
env | grep -c LUDWIG_ARG
exit 9"#;
        let run = [&["sh", "-c", shown, "sh"][..], &odd[..]].concat();
        assert!(session(&trace, &run).success());
        let run = trace.outcome(None).unwrap();
        assert_eq!(why(run.clone()), Why::ExitCode(9));
        let mut expected: Vec<_> = odd.iter().map(|arg| format!("<{arg}>")).collect();
        expected.extend(["0".to_owned(), "0".to_owned()]);
        assert_eq!(last(&run), expected);
    }

    #[test]
    fn a_failed_run_says_how_it_began() {
        let root = tempfile::tempdir().unwrap();
        let trace = Trace::new(root.path().join("utsikt"));
        for conversation in [Conversation::New, Conversation::Latest] {
            trace.clear().unwrap();
            trace.begin(conversation).unwrap();
            assert!(session(&trace, &["false"]).success());
            let Run::Failed { begun, at, .. } = trace.outcome(None).unwrap() else {
                panic!("it failed");
            };
            let begun = begun.unwrap();
            assert_eq!(begun.conversation, conversation);
            assert!(begun.at <= at.unwrap());
        }
        trace.clear().unwrap();
        assert!(!trace.file(CONVERSATION).exists() && !trace.file(LAST).exists());
        assert!(session(&trace, &["false"]).success());
        assert!(matches!(
            trace.outcome(None).unwrap(),
            Run::Failed { begun: None, .. }
        ));
    }
}
