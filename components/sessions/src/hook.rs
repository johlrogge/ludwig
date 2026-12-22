//! What Claude Code tells a hook, on its stdin, as [`Reported`]. Claude Code 2.1.353
//! gives every hook `session_id`, `cwd` and `hook_event_name`; a notification also has
//! `notification_type` and `message`. What isn't known here tells nothing.

use std::path::PathBuf;

use bus::SessionId;
use bus::text::{is_format, is_unprintable};
use serde::Deserialize;

use crate::{Doing, Reported};

/// The most characters of what a session waits for.
pub const LONGEST_WAIT: usize = 200;

/// What a hook heard of its session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard {
    pub session: SessionId,
    /// Where the session runs; `None` unless it is absolute.
    pub dir: Option<PathBuf>,
    pub reported: Reported,
}

#[derive(Deserialize)]
struct Input {
    session_id: String,
    #[serde(default)]
    cwd: Option<String>,
    hook_event_name: String,
    #[serde(default)]
    notification_type: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

/// `None` for an event that tells nothing of what the session does, or for what isn't the
/// input of a hook.
pub fn read(stdin: &str) -> Option<Heard> {
    let input: Input = serde_json::from_str(stdin).ok()?;
    let reported = match input.hook_event_name.as_str() {
        "SessionStart" => Reported::Started,
        "UserPromptSubmit" | "PostToolUse" => Reported::Doing(Doing::Working),
        "Notification" => Reported::Doing(match input.notification_type.as_deref()? {
            "permission_prompt" | "elicitation_dialog" => Doing::Waiting {
                what: input.message.as_deref().and_then(one_line),
            },
            "idle_prompt" => Doing::Idle,
            _ => return None,
        }),
        "Stop" => Reported::Doing(Doing::Idle),
        "SessionEnd" => Reported::Ended,
        _ => return None,
    };
    Some(Heard {
        session: input.session_id.parse().ok()?,
        dir: input.cwd.map(PathBuf::from).filter(|dir| dir.is_absolute()),
        reported,
    })
}

/// The text as one line that may be shown: nothing in it that moves the cursor or hides,
/// at most [`LONGEST_WAIT`] characters; `None` if nothing is left.
fn one_line(text: &str) -> Option<String> {
    let shown: String = text
        .chars()
        .map(|c| {
            if is_unprintable(c) || is_format(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let words: Vec<_> = shown.split_whitespace().collect();
    let line = words.join(" ");
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= LONGEST_WAIT {
        return Some(line);
    }
    let cut: String = line.chars().take(LONGEST_WAIT - 1).collect();
    Some(format!("{}…", cut.trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shaped as Claude Code's documentation of hooks has them, with fields that are not
    /// used here.
    fn input(event: &str, rest: &str) -> String {
        format!(
            r#"{{"session_id": "60cd5cb2-023a-4604-b729-d6c0b7da2594",
                "transcript_path": "/home/a/.claude/projects/-projects-utsikt/60cd5cb2.jsonl",
                "cwd": "/projects/utsikt", "permission_mode": "auto",
                "hook_event_name": "{event}"{rest}}}"#
        )
    }

    fn reported(event: &str, rest: &str) -> Option<Reported> {
        read(&input(event, rest)).map(|heard| heard.reported)
    }

    fn doing(doing: Doing) -> Option<Reported> {
        Some(Reported::Doing(doing))
    }

    #[test]
    fn each_event_tells_what_the_session_does() {
        let waiting = |what: &str| {
            doing(Doing::Waiting {
                what: Some(what.into()),
            })
        };
        for (event, rest, expected) in [
            (
                "SessionStart",
                r#", "source": "startup", "model": "claude-opus-5-5""#,
                Some(Reported::Started),
            ),
            (
                "SessionStart",
                r#", "source": "resume""#,
                Some(Reported::Started),
            ),
            (
                "UserPromptSubmit",
                r#", "prompt": "Read CLAUDE.md""#,
                doing(Doing::Working),
            ),
            (
                "PostToolUse",
                r#", "tool_name": "Bash", "tool_input": {"command": "just test"},
                   "tool_response": {"stdout": ""}, "tool_use_id": "toolu_01""#,
                doing(Doing::Working),
            ),
            (
                "Notification",
                r#", "message": "Claude needs your permission to use Bash",
                   "notification_type": "permission_prompt""#,
                waiting("Claude needs your permission to use Bash"),
            ),
            (
                "Notification",
                r#", "message": "Claude wants to know: which port?",
                   "notification_type": "elicitation_dialog""#,
                waiting("Claude wants to know: which port?"),
            ),
            (
                "Notification",
                r#", "notification_type": "permission_prompt""#,
                doing(Doing::Waiting { what: None }),
            ),
            (
                "Notification",
                r#", "message": "Claude is waiting for your input",
                   "notification_type": "idle_prompt""#,
                doing(Doing::Idle),
            ),
            ("Stop", r#", "stop_hook_active": false"#, doing(Doing::Idle)),
            (
                "SessionEnd",
                r#", "reason": "prompt_input_exit""#,
                Some(Reported::Ended),
            ),
        ] {
            assert_eq!(reported(event, rest), expected, "{event}{rest}");
        }
    }

    #[test]
    fn what_tells_nothing_is_nothing() {
        for (event, rest) in [
            ("PreToolUse", r#", "tool_name": "Bash""#),
            ("PermissionRequest", r#", "tool_name": "Bash""#),
            ("SubagentStop", ""),
            ("PreCompact", r#", "trigger": "auto""#),
            (
                "Notification",
                r#", "message": "Logged in", "notification_type": "auth_success""#,
            ),
            ("Notification", r#", "message": "Something""#),
            ("SomethingNew", ""),
        ] {
            assert_eq!(reported(event, rest), None, "{event}{rest}");
        }
        for rubbish in [
            "",
            "{}",
            r#"{"hook_event_name": "Stop"}"#,
            r#"{"session_id": " ", "hook_event_name": "Stop"}"#,
            r#"{"session_id": 3, "hook_event_name": "Stop"}"#,
        ] {
            assert_eq!(read(rubbish), None, "{rubbish}");
        }
    }

    #[test]
    fn the_session_and_its_directory_come_with_it() {
        let heard = read(&input("Stop", "")).unwrap();
        assert_eq!(
            String::from(heard.session),
            "60cd5cb2-023a-4604-b729-d6c0b7da2594"
        );
        assert_eq!(heard.dir, Some("/projects/utsikt".into()));
        let relative = r#"{"session_id": "a", "cwd": "utsikt", "hook_event_name": "Stop"}"#;
        assert_eq!(read(relative).unwrap().dir, None);
    }

    #[test]
    fn what_a_session_waits_for_is_one_line_that_may_be_shown() {
        assert_eq!(
            one_line("  Allow\n  Bash?\t").as_deref(),
            Some("Allow Bash?")
        );
        assert_eq!(one_line("a\u{1b}[2Jb").as_deref(), Some("a [2Jb"));
        assert_eq!(one_line("a\u{202e}b\u{200b}c").as_deref(), Some("a b c"));
        assert_eq!(one_line(" \n\u{200b}"), None);
        let long = one_line(&"ä".repeat(LONGEST_WAIT + 1)).unwrap();
        assert_eq!(long.chars().count(), LONGEST_WAIT);
        assert!(long.ends_with('…'));
        let exact = "a".repeat(LONGEST_WAIT);
        assert_eq!(one_line(&exact), Some(exact));
    }
}
