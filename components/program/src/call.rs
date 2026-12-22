use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};
use zeroize::Zeroizing;

/// The most that is kept of what a program prints.
pub const CAP: usize = 1 << 20;

/// How much of what comes right after the cap is kept as well, to look at and never to
/// give: a secret that the cut splits is whole in it.
pub const MARGIN: usize = 64 << 10;

/// Why a call to another program gave nothing.
#[derive(Debug, thiserror::Error)]
pub enum CallError {
    #[error("cannot run {name}: {cause}")]
    NotRun { name: String, cause: io::Error },
    /// `why` is what it said, or else its exit status.
    #[error("{name} failed: {why}")]
    Failed {
        name: String,
        why: String,
        status: ExitStatus,
    },
    /// What was asked for may have been done, or may still be.
    #[error("{name} did not answer within {} seconds", .limit.as_secs())]
    TimedOut { name: String, limit: Duration },
    /// It printed more than [`CAP`] bytes, on its output or its errors.
    #[error("{name} printed more than {CAP} bytes")]
    TooLong { name: String },
}

/// What a program that was [run] did.
pub struct Ran {
    pub status: ExitStatus,
    /// What it printed, its errors too, as they came, up to [`CAP`] bytes. It is wiped from
    /// memory when it is dropped.
    pub output: Zeroizing<Vec<u8>>,
    /// Whether it printed more, which was read and dropped.
    pub truncated: bool,
    /// What came right after the cap, up to [`MARGIN`] bytes: only to look at, never to
    /// give. Wiped from memory when it is dropped.
    pub beyond: Zeroizing<Vec<u8>>,
}

/// Never what it printed, which may be a secret.
impl std::fmt::Debug for Ran {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ran")
            .field("status", &self.status)
            .field("output", &format_args!("{} bytes", self.output.len()))
            .field("truncated", &self.truncated)
            .field("beyond", &format_args!("{} bytes", self.beyond.len()))
            .finish()
    }
}

/// Run a program and return what it printed. When it takes too long it is killed, with
/// the processes it started, unless those left its process group.
///
/// Starting it is not in the limit, so don't give it a [directory](Command::current_dir):
/// entering one on a disk that doesn't answer takes for ever.
pub fn call(command: &mut Command, limit: Duration) -> Result<String, CallError> {
    let output = call_with(command, &[], limit)?;
    Ok(String::from_utf8_lossy(&output).into_owned())
}

/// The same with `input` on the program's standard input, and what it printed as it was.
/// The input is written before the limit counts, so it must fit in a pipe: a few
/// kilobytes. What it printed is never in an error, so it may be a secret: it is wiped
/// from memory when it is dropped, and so is every copy that was made on the way. More
/// than [`CAP`] bytes is an error.
pub fn call_with(
    command: &mut Command,
    input: &[u8],
    limit: Duration,
) -> Result<Zeroizing<Vec<u8>>, CallError> {
    let name = name(command);
    let deadline = Instant::now() + limit;
    let mut child = spawn(command, &name, input, Stdio::piped(), Stdio::piped())?;
    let output = read_all(child.stdout.take());
    let errors = read_all(child.stderr.take());
    if let Some(mut stdin) = child.stdin.take() {
        // A program that doesn't read it says so itself.
        let _ = stdin.write_all(input);
    }
    let (status, [output, errors]) = wait(child, [output, errors], deadline, &name, limit)?;
    if output.truncated || errors.truncated {
        return Err(CallError::TooLong { name });
    }
    if status.success() {
        return Ok(output.bytes);
    }
    let errors = String::from_utf8_lossy(&errors.bytes);
    let why = match errors.trim() {
        "" => status.to_string(),
        errors => errors.to_owned(),
    };
    Err(CallError::Failed { name, why, status })
}

/// Run a program, with nothing on its input, and return what it did, whether it succeeded
/// or not, with what it printed on its output and its errors together, as one pipe gets
/// them. Killed as [`call`] kills it when it takes too long.
pub fn run(command: &mut Command, limit: Duration) -> Result<Ran, CallError> {
    let name = name(command);
    let deadline = Instant::now() + limit;
    let not_run = |cause| CallError::NotRun {
        name: name.clone(),
        cause,
    };
    let (reader, writer) = io::pipe().map_err(not_run)?;
    let errors = writer.try_clone().map_err(not_run)?;
    let spawned = spawn(command, &name, &[], writer.into(), errors.into());
    // The command holds the other end until then, and nobody would see the pipe end.
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let child = spawned?;
    let output = read_all(Some(reader));
    let (status, [output]) = wait(child, [output], deadline, &name, limit)?;
    Ok(Ran {
        status,
        output: output.bytes,
        truncated: output.truncated,
        beyond: output.beyond,
    })
}

fn name(command: &Command) -> String {
    let program = command.get_program();
    let name = std::path::Path::new(program).file_name();
    name.unwrap_or(program).display().to_string()
}

fn spawn(
    command: &mut Command,
    name: &str,
    input: &[u8],
    stdout: Stdio,
    stderr: Stdio,
) -> Result<Child, CallError> {
    let stdin = if input.is_empty() {
        Stdio::null()
    } else {
        Stdio::piped()
    };
    let spawned = command
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0)
        .spawn();
    spawned.map_err(|cause| CallError::NotRun {
        name: name.to_owned(),
        cause,
    })
}

/// Until the program is gone and has closed all its outputs, or the deadline. Then it is
/// killed.
fn wait<const N: usize>(
    mut child: Child,
    outputs: [Receiver<Printed>; N],
    deadline: Instant,
    name: &str,
    limit: Duration,
) -> Result<(ExitStatus, [Printed; N]), CallError> {
    /// How often to look whether a program is gone that has closed its output.
    const PAUSE: Duration = Duration::from_millis(5);

    let left = || deadline.saturating_duration_since(Instant::now());
    let mut answer = || {
        let mut printed = Vec::with_capacity(N);
        for output in &outputs {
            printed.push(output.recv_timeout(left()).ok()?);
        }
        let printed: [Printed; N] = printed.try_into().ok()?;
        loop {
            match child.try_wait() {
                Ok(None) if left().is_zero() => return None,
                Ok(None) => thread::sleep(PAUSE),
                Ok(Some(status)) => return Some(Ok((status, printed))),
                Err(e) => return Some(Err(e)),
            }
        }
    };
    let Some(answer) = answer() else {
        end(child);
        let name = name.to_owned();
        return Err(CallError::TimedOut { name, limit });
    };
    answer.map_err(|cause| CallError::NotRun {
        name: name.to_owned(),
        cause,
    })
}

/// Kill the program and what it started. It wasn't waited for yet, so its id is still its
/// own. On a disk that doesn't answer even a killed process stays, so nobody waits here.
fn end(mut child: Child) {
    // If this fails they are gone already.
    let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
    thread::spawn(move || child.wait());
}

/// What came out of one pipe.
#[derive(Default)]
struct Printed {
    bytes: Zeroizing<Vec<u8>>,
    truncated: bool,
    /// What came right after `bytes`, up to [`MARGIN`].
    beyond: Zeroizing<Vec<u8>>,
}

/// On a thread of its own, because a process that the program left behind can hold the
/// output open.
fn read_all(from: Option<impl Read + Send + 'static>) -> Receiver<Printed> {
    let (all, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut printed = Printed::default();
        if let Some(mut from) = from {
            // What came before an error is all there is.
            let _ = read_wiped(&mut from, &mut printed, CAP);
        }
        let _ = all.send(printed);
    });
    receiver
}

/// Everything, into room that is wiped: when it is full, what is in it is moved to more
/// room, and the old is wiped, which growing a vector in place would not do. Beyond `cap`
/// bytes the rest is read to the end and dropped, so that the program isn't kept waiting,
/// and it is marked truncated; the first [`MARGIN`] bytes of it are kept apart, in room
/// made beforehand.
fn read_wiped(from: &mut impl Read, printed: &mut Printed, cap: usize) -> io::Result<()> {
    const FIRST: usize = 4096;
    let mut chunk = Zeroizing::new([0; FIRST]);
    let Printed {
        bytes,
        truncated,
        beyond,
    } = printed;
    loop {
        let read = match from.read(&mut chunk[..]) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let kept = read.min(cap - bytes.len());
        *truncated |= kept < read;
        if bytes.len() + kept > bytes.capacity() {
            let room = (bytes.len() + kept).max(FIRST).next_power_of_two().min(cap);
            let mut more = Zeroizing::new(Vec::with_capacity(room));
            more.extend_from_slice(bytes);
            *bytes = more;
        }
        bytes.extend_from_slice(&chunk[..kept]);
        if kept < read && beyond.capacity() < MARGIN {
            *beyond = Zeroizing::new(Vec::with_capacity(MARGIN));
        }
        let over = (read - kept).min(MARGIN - beyond.len());
        beyond.extend_from_slice(&chunk[kept..kept + over]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(600);

    fn sh(script: &str, limit: Duration) -> Result<String, CallError> {
        call(Command::new("/bin/sh").args(["-c", script]), limit)
    }

    #[test]
    fn an_answer_or_what_went_wrong() {
        assert_eq!(sh("echo yes; echo no >&2", LONG).unwrap(), "yes\n");
        for (script, error) in [
            ("echo no >&2; exit 3", "sh failed: no"),
            ("exit 3", "sh failed: exit status: 3"),
        ] {
            assert_eq!(sh(script, LONG).unwrap_err().to_string(), error);
        }
        let missing = call(&mut Command::new("/no/such/thing"), LONG).unwrap_err();
        assert!(missing.to_string().starts_with("cannot run thing: "));
    }

    #[test]
    fn input_goes_in_and_output_comes_out_as_it_is() {
        let mut cat = Command::new("cat");
        let output = call_with(&mut cat, b"\xffkey\n", LONG).unwrap();
        assert_eq!(&output[..], b"\xffkey\n");
        let mut refuse = Command::new("/bin/sh");
        refuse.args(["-c", "cat; echo no >&2; exit 1"]);
        let error = call_with(&mut refuse, b"secret", LONG).unwrap_err();
        assert_eq!(error.to_string(), "sh failed: no");
    }

    #[test]
    fn output_of_any_size_is_read_whole() {
        let text: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let mut printed = Printed::default();
        read_wiped(&mut &text[..], &mut printed, CAP).unwrap();
        assert!(!printed.truncated);
        assert_eq!(&printed.bytes[..], &text[..]);
        assert!(printed.bytes.capacity().is_power_of_two());
        let mut cat = Command::new("cat");
        let output = call_with(&mut cat, &text[..4000], LONG).unwrap();
        assert_eq!(&output[..], &text[..4000]);
    }

    #[test]
    fn a_failure_has_the_exit_status() {
        let error = sh("echo no >&2; exit 3", LONG).unwrap_err();
        let CallError::Failed { status, .. } = error else {
            panic!("{error}");
        };
        assert_eq!(status.code(), Some(3));
    }

    #[test]
    fn a_program_that_hangs_is_given_up() {
        for script in ["exec sleep 600", "exec >&- 2>&-; exec sleep 600"] {
            let error = sh(script, Duration::ZERO).unwrap_err();
            assert!(matches!(error, CallError::TimedOut { .. }), "{error}");
        }
    }

    #[test]
    fn what_a_program_started_ends_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("fifo");
        let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
        assert!(made.success());
        // Both ignore a polite request, and hold the pipe open for as long as they live.
        let script = r#"trap "" TERM; exec 3<>"$0"; sleep 600 & echo >&3; wait"#;
        let mut stubborn = Command::new("/bin/sh");
        stubborn.args(["-c", script]).arg(&fifo);
        let mut child = stubborn.process_group(0).spawn().unwrap();
        let mut started = std::fs::File::open(&fifo).unwrap();
        started.read_exact(&mut [0]).unwrap();
        assert!(child.try_wait().unwrap().is_none());
        end(child);
        // The end of the pipe comes only when the last of them is gone.
        assert_eq!(started.read_to_end(&mut Vec::new()).unwrap(), 0);
    }

    #[test]
    fn beyond_the_cap_output_is_cut_and_read_to_the_end() {
        let text: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        let mut printed = Printed::default();
        read_wiped(&mut &text[..], &mut printed, 5000).unwrap();
        assert!(printed.truncated);
        assert_eq!(&printed.bytes[..], &text[..5000]);
        assert_eq!(&printed.beyond[..], &text[5000..]);
        let long: Vec<u8> = (0..(3 * MARGIN) as u32).map(|i| (i % 251) as u8).collect();
        let mut cut = Printed::default();
        read_wiped(&mut &long[..], &mut cut, 100).unwrap();
        assert_eq!(&cut.beyond[..], &long[100..100 + MARGIN]);
        let mut exact = Printed::default();
        read_wiped(&mut &text[..5000], &mut exact, 5000).unwrap();
        assert!(!exact.truncated);
        assert_eq!(exact.bytes.len(), 5000);
        assert!(exact.beyond.is_empty());
    }

    #[test]
    fn a_call_that_prints_too_much_fails() {
        let script = format!("head -c {} /dev/zero", CAP + 1);
        let error = sh(&script, LONG).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("sh printed more than {CAP} bytes")
        );
        let fits = format!("head -c {CAP} /dev/zero");
        assert_eq!(sh(&fits, LONG).unwrap().len(), CAP);
        let errors = format!("head -c {} /dev/zero >&2", CAP + 1);
        assert!(matches!(sh(&errors, LONG), Err(CallError::TooLong { .. })));
    }

    #[test]
    fn a_run_has_both_outputs_in_order_and_any_exit() {
        let mut both = Command::new("/bin/sh");
        both.args(["-c", "echo one; echo two >&2; echo three; exit 4"]);
        let ran = run(&mut both, LONG).unwrap();
        assert_eq!(&ran.output[..], b"one\ntwo\nthree\n");
        assert_eq!(ran.status.code(), Some(4));
        assert!(!ran.truncated);
        // The command can be run again: it gave its ends of the pipe up.
        assert_eq!(
            &run(&mut both, LONG).unwrap().output[..],
            b"one\ntwo\nthree\n"
        );
        let missing = run(&mut Command::new("/no/such/thing"), LONG);
        assert!(matches!(missing, Err(CallError::NotRun { .. })));
    }

    #[test]
    fn a_run_is_cut_at_the_cap() {
        let mut much = Command::new("/bin/sh");
        much.args([
            "-c",
            &format!("head -c {} /dev/zero; echo done >&2", 3 * CAP),
        ]);
        let ran = run(&mut much, LONG).unwrap();
        assert!(ran.truncated);
        assert_eq!(ran.output.len(), CAP);
        assert!(ran.status.success());
    }

    #[test]
    fn a_run_that_hangs_is_killed() {
        let mut hangs = Command::new("/bin/sh");
        hangs.args(["-c", "sleep 600"]);
        let error = run(&mut hangs, Duration::from_millis(50)).unwrap_err();
        assert!(matches!(error, CallError::TimedOut { .. }), "{error}");
    }
}
