use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};
use zeroize::Zeroizing;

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
/// from memory when it is dropped, and so is every copy that was made on the way.
pub fn call_with(
    command: &mut Command,
    input: &[u8],
    limit: Duration,
) -> Result<Zeroizing<Vec<u8>>, CallError> {
    /// How often to look whether a program is gone that has closed its output.
    const PAUSE: Duration = Duration::from_millis(5);

    let program = command.get_program().to_owned();
    let name = std::path::Path::new(&program).file_name();
    let name = name.unwrap_or(&program).display().to_string();
    let deadline = Instant::now() + limit;
    let not_run = |cause| CallError::NotRun {
        name: name.clone(),
        cause,
    };
    let stdin = if input.is_empty() {
        Stdio::null()
    } else {
        Stdio::piped()
    };
    let mut child = command
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(not_run)?;
    let output = read_all(child.stdout.take());
    let errors = read_all(child.stderr.take());
    if let Some(mut stdin) = child.stdin.take() {
        // A program that doesn't read it says so itself.
        let _ = stdin.write_all(input);
    }
    let left = || deadline.saturating_duration_since(Instant::now());
    let mut answer = || {
        let output = output.recv_timeout(left()).ok()?;
        let errors = errors.recv_timeout(left()).ok()?;
        loop {
            match child.try_wait() {
                Ok(None) if left().is_zero() => return None,
                Ok(None) => thread::sleep(PAUSE),
                Ok(Some(status)) => return Some(Ok((status, output, errors))),
                Err(e) => return Some(Err(e)),
            }
        }
    };
    let Some(answer) = answer() else {
        end(child);
        return Err(CallError::TimedOut { name, limit });
    };
    let (status, output, errors) = answer.map_err(not_run)?;
    if status.success() {
        return Ok(output);
    }
    let errors = String::from_utf8_lossy(&errors);
    let why = match errors.trim() {
        "" => status.to_string(),
        errors => errors.to_owned(),
    };
    Err(CallError::Failed { name, why, status })
}

/// Kill the program and what it started. It wasn't waited for yet, so its id is still its
/// own. On a disk that doesn't answer even a killed process stays, so nobody waits here.
fn end(mut child: Child) {
    // If this fails they are gone already.
    let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
    thread::spawn(move || child.wait());
}

/// On a thread of its own, because a process that the program left behind can hold the
/// output open.
fn read_all(from: Option<impl Read + Send + 'static>) -> Receiver<Zeroizing<Vec<u8>>> {
    let (all, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Zeroizing::new(Vec::new());
        if let Some(mut from) = from {
            // What came before an error is all there is.
            let _ = read_wiped(&mut from, &mut bytes);
        }
        let _ = all.send(bytes);
    });
    receiver
}

/// Everything, into room that is wiped: when it is full, what is in it is moved to more
/// room, and the old is wiped, which growing a vector in place would not do.
fn read_wiped(from: &mut impl Read, bytes: &mut Zeroizing<Vec<u8>>) -> io::Result<()> {
    const FIRST: usize = 4096;
    let mut chunk = Zeroizing::new([0; FIRST]);
    loop {
        let read = match from.read(&mut chunk[..]) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if bytes.len() + read > bytes.capacity() {
            let room = (bytes.len() + read).max(FIRST).next_power_of_two();
            let mut more = Zeroizing::new(Vec::with_capacity(room));
            more.extend_from_slice(bytes);
            *bytes = more;
        }
        bytes.extend_from_slice(&chunk[..read]);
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
        let mut bytes = Zeroizing::new(Vec::new());
        read_wiped(&mut &text[..], &mut bytes).unwrap();
        assert_eq!(&bytes[..], &text[..]);
        assert!(bytes.capacity().is_power_of_two());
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
}
