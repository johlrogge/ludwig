use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use program::{Program, call};
use serde::Deserialize;
use serde_json::Value;

use crate::{Doing, Listed, Session, Sessions, SessionsError};

/// It takes a tenth of a second when all is well.
const ANSWER_LIMIT: Duration = Duration::from_secs(5);

/// The sessions of the operator's own Claude Code, as `claude agents --json` prints them.
/// That only reads: it starts no session and costs nothing.
pub struct ClaudeCode {
    claude: Program,
    limit: Duration,
}

impl ClaudeCode {
    /// `path` is the daemon's `PATH`.
    pub fn find(path: &OsStr) -> Self {
        Self {
            claude: Program::find("claude", path),
            limit: ANSWER_LIMIT,
        }
    }
}

impl Sessions for ClaudeCode {
    fn list(&self) -> Result<Listed, SessionsError> {
        let claude = self.claude.path().map_err(in_words)?;
        let answer = call(Command::new(claude).args(["agents", "--json"]), self.limit);
        read(&answer.map_err(in_words)?)
    }
}

/// On one line, whatever the program had to say.
fn in_words(error: impl ToString) -> SessionsError {
    let error = error.to_string();
    let mut lines = error.lines().map(str::trim).filter(|line| !line.is_empty());
    SessionsError(lines.next().unwrap_or_default().to_owned())
}

/// What is used of an entry. The rest is ignored, and what is missing or of another kind
/// than expected is not known: a new version may print something else.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    session_id: String,
    cwd: String,
    #[serde(default)]
    status: Value,
    #[serde(default)]
    waiting_for: Value,
}

fn read(printed: &str) -> Result<Listed, SessionsError> {
    let not_a_list = |e| in_words(format!("claude did not print a list of sessions: {e}"));
    let entries: Vec<Value> = serde_json::from_str(printed).map_err(not_a_list)?;
    let mut listed = Listed::default();
    for entry in entries {
        match serde_json::from_value(entry).ok().and_then(session) {
            Some(session) => listed.sessions.push(session),
            None => listed.unreadable += 1,
        }
    }
    Ok(listed)
}

fn session(entry: Entry) -> Option<Session> {
    let doing = match entry.status.as_str() {
        Some("busy") => Doing::Working,
        Some("waiting") => {
            let what = entry.waiting_for.as_str().map(str::trim);
            let what = what.filter(|what| !what.is_empty()).map(str::to_owned);
            Doing::Waiting { what }
        }
        Some("idle") => Doing::Idle,
        _ => Doing::Unknown,
    };
    Some(Session {
        id: entry.session_id.parse().ok()?,
        dir: Some(PathBuf::from(entry.cwd)).filter(|dir| dir.is_absolute())?,
        doing,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    /// What Claude Code 2.1.353 printed, and a session that waits, which it wasn't seen to
    /// print.
    const PRINTED: &str = r#"[
  {
    "pid": 3563529,
    "id": "60cd5cb2",
    "cwd": "/projects/ludwig",
    "kind": "background",
    "startedAt": 1797860579231,
    "sessionId": "60cd5cb2-023a-4604-b729-d6c0b7da2594",
    "name": "Coordinator",
    "status": "busy",
    "state": "working"
  },
  {"cwd": "/projects/mdma", "kind": "interactive", "sessionId": "b", "status": "idle"},
  {"cwd": "/a", "sessionId": "c", "status": "waiting", "waitingFor": "permission prompt"}
]"#;

    #[test]
    fn what_claude_code_prints_is_read() {
        let listed = read(PRINTED).unwrap();
        let shown = listed.sessions.into_iter().map(|session| {
            let Session { id, dir, doing } = session;
            (String::from(id), dir.display().to_string(), doing)
        });
        let what = Some("permission prompt".into());
        let expected = [
            (
                "60cd5cb2-023a-4604-b729-d6c0b7da2594",
                "/projects/ludwig",
                Doing::Working,
            ),
            ("b", "/projects/mdma", Doing::Idle),
            ("c", "/a", Doing::Waiting { what }),
        ];
        let expected = expected.map(|(id, dir, doing)| (id.into(), dir.into(), doing));
        assert_eq!(shown.collect::<Vec<_>>(), expected);
        assert_eq!(listed.unreadable, 0);
    }

    #[test]
    fn what_is_new_or_missing_is_not_known_and_no_error() {
        let waiting = Doing::Waiting { what: None };
        for (rest, doing) in [
            ("", Doing::Unknown),
            (r#", "status": "compacting""#, Doing::Unknown),
            (r#", "status": 3"#, Doing::Unknown),
            (r#", "status": "waiting""#, waiting.clone()),
            (
                r#", "status": "waiting", "waitingFor": {}"#,
                waiting.clone(),
            ),
            (r#", "status": "waiting", "waitingFor": " ""#, waiting),
        ] {
            let printed = format!(r#"[{{"sessionId": "a", "cwd": "/a"{rest}}}]"#);
            assert_eq!(read(&printed).unwrap().sessions[0].doing, doing, "{rest}");
        }
    }

    #[test]
    fn a_session_that_cannot_be_told_apart_is_counted() {
        for entry in [
            r#"{"cwd": "/a"}"#,
            r#"{"sessionId": "a"}"#,
            r#"{"sessionId": " ", "cwd": "/a"}"#,
            r#"{"sessionId": "a", "cwd": "a"}"#,
            "3",
        ] {
            let printed = format!(r#"[{entry}, {{"sessionId": "b", "cwd": "/b"}}]"#);
            let Listed {
                sessions,
                unreadable,
            } = read(&printed).unwrap();
            assert_eq!((sessions.len(), unreadable), (1, 1), "{entry}");
        }
    }

    #[test]
    fn rubbish_is_an_error() {
        for printed in ["", "Hello", "{}", r#"[{"sessionId": "a""#, "[] []"] {
            let error = read(printed).unwrap_err().to_string();
            let start = "cannot tell which sessions run: claude did not print a list of sessions: ";
            assert!(error.starts_with(start), "{error}");
        }
    }

    /// The answer of a stand-in for `claude`.
    fn answer(script: &str, limit: Duration) -> Result<Listed, SessionsError> {
        let bin = tempfile::tempdir().unwrap();
        // Not written by this process: a process that another test starts at that moment
        // would hold the file open, and then it can't be run.
        let claude = bin.path().join("claude");
        let written = Command::new("/bin/sh")
            .args([
                "-c",
                r#"printf '#!/bin/sh\n%s\n' "$1" > "$2""#,
                "sh",
                script,
            ])
            .arg(&claude)
            .status()
            .unwrap();
        assert!(written.success());
        fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
        let found = ClaudeCode::find(bin.path().as_os_str());
        ClaudeCode { limit, ..found }.list()
    }

    #[test]
    fn claude_is_asked_or_it_says_why_not() {
        const LONG: Duration = Duration::from_secs(600);
        assert_eq!(answer("echo '[]'", LONG), Ok(Listed::default()));
        let asked = r#"[ "$*" = "agents --json" ] && echo '[]'"#;
        assert_eq!(answer(asked, LONG), Ok(Listed::default()));
        let why = |answer: Result<Listed, SessionsError>| answer.unwrap_err().0;
        assert_eq!(
            why(answer("echo 'no login\n  at main' >&2; exit 1", LONG)),
            "claude failed: no login"
        );
        assert_eq!(
            why(answer("exec sleep 600", Duration::ZERO)),
            "claude did not answer within 0 seconds"
        );
        assert_eq!(
            why(ClaudeCode::find(OsStr::new("/no/such/directory")).list()),
            "claude is not on the PATH of the ludwig daemon"
        );
    }
}
