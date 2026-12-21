use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// Why a call to another program gave nothing.
#[derive(Debug, thiserror::Error)]
pub enum CallError {
    #[error("cannot run {name}: {cause}")]
    NotRun { name: String, cause: io::Error },
    #[error("{name} failed: {why}")]
    Failed { name: String, why: String },
    /// What was asked for may have been done, or may still be.
    #[error("{name} did not answer within {} seconds", .limit.as_secs())]
    TimedOut { name: String, limit: Duration },
}

/// Run a program and return what it printed. It is killed when it takes too long.
pub fn call(command: &mut Command, limit: Duration) -> Result<String, CallError> {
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
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(not_run)?;
    let output = read_all(child.stdout.take());
    let errors = read_all(child.stderr.take());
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
        // It is of no use any more, and if this fails it is gone already.
        let _ = child.kill();
        let _ = child.wait();
        return Err(CallError::TimedOut { name, limit });
    };
    let (status, output, errors) = answer.map_err(not_run)?;
    if status.success() {
        return Ok(output);
    }
    let why = match errors.trim() {
        "" => status.to_string(),
        errors => errors.to_owned(),
    };
    Err(CallError::Failed { name, why })
}

/// On a thread of its own, because a process that the program left behind can hold the
/// output open.
fn read_all(from: Option<impl Read + Send + 'static>) -> Receiver<String> {
    let (all, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut from) = from {
            // What came before an error is all there is.
            let _ = from.read_to_end(&mut bytes);
        }
        let _ = all.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    receiver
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
    fn a_program_that_hangs_is_given_up() {
        for script in ["exec sleep 600", "exec >&- 2>&-; exec sleep 600"] {
            let error = sh(script, Duration::ZERO).unwrap_err();
            assert!(matches!(error, CallError::TimedOut { .. }), "{error}");
        }
    }
}
