//! What Claude Code tells a hook, on its stdin, as [`Reported`]. Claude Code 2.1.353
//! gives every hook `session_id`, `cwd` and `hook_event_name`; a notification also has
//! `notification_type` and `message`; SubagentStart and SubagentStop have `agent_id`, and so
//! may a tool's result inside a subagent, which then tells that the subagent still runs;
//! Stop has `stop_hook_active`, true when the session goes on because a Stop hook told it
//! to. What isn't known here tells nothing.

use std::path::PathBuf;

use bus::SessionId;
use bus::text::one_line;
use serde::Deserialize;

use crate::{Doing, Reported};

/// What a hook heard of its session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard {
    pub session: SessionId,
    /// Where the session runs; `None` unless it is absolute.
    pub dir: Option<PathBuf>,
    pub reported: Reported,
    /// Whether the session's own turn ends here, and a hook may still tell it to go on: a
    /// Stop of the session, never of a subagent, unless a Stop hook already made it go on.
    pub stops: bool,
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
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    stop_hook_active: bool,
}

/// `None` for an event that tells nothing of what the session does, or for what isn't the
/// input of a hook.
pub fn read(stdin: &str) -> Option<Heard> {
    let input: Input = serde_json::from_str(stdin).ok()?;
    let reported = match input.hook_event_name.as_str() {
        "SessionStart" => Reported::Started,
        "PostToolUse" if input.agent_id.is_some() => Reported::Agent {
            id: input.agent_id.filter(|id| !id.trim().is_empty())?,
            runs: true,
        },
        "UserPromptSubmit" | "PostToolUse" => Reported::Doing(Doing::Working),
        "Notification" => Reported::Doing(match input.notification_type.as_deref()? {
            "permission_prompt" | "elicitation_dialog" => Doing::Waiting {
                what: input.message.as_deref().and_then(one_line),
            },
            "idle_prompt" => Doing::Idle,
            _ => return None,
        }),
        "Stop" => Reported::Doing(Doing::Idle),
        "SubagentStart" | "SubagentStop" => Reported::Agent {
            id: input.agent_id.filter(|id| !id.trim().is_empty())?,
            runs: input.hook_event_name == "SubagentStart",
        },
        "SessionEnd" => Reported::Ended,
        _ => return None,
    };
    let stops = input.hook_event_name == "Stop" && !input.stop_hook_active;
    Some(Heard {
        session: input.session_id.parse().ok()?,
        dir: input.cwd.map(PathBuf::from).filter(|dir| dir.is_absolute()),
        reported,
        stops,
    })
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
                r#", "message": "Allow\n\u001b[2J  Bash?", "notification_type": "permission_prompt""#,
                waiting("Allow [2J Bash?"),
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
                "PostToolUse",
                r#", "tool_name": "Bash", "tool_input": {"command": "just test"},
                   "agent_id": "a1f3", "agent_type": "minion""#,
                Some(Reported::Agent {
                    id: "a1f3".into(),
                    runs: true,
                }),
            ),
            (
                "SubagentStart",
                r#", "agent_id": "a1f3", "agent_type": "minion""#,
                Some(Reported::Agent {
                    id: "a1f3".into(),
                    runs: true,
                }),
            ),
            (
                "SubagentStop",
                r#", "agent_id": "a1f3", "agent_type": "minion",
                   "agent_transcript_path": "/home/a/.claude/a1f3.jsonl",
                   "stop_hook_active": false"#,
                Some(Reported::Agent {
                    id: "a1f3".into(),
                    runs: false,
                }),
            ),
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
            ("SubagentStart", r#", "agent_type": "minion""#),
            ("SubagentStart", r#", "agent_id": " ""#),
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
    fn only_a_stop_that_no_stop_hook_made_go_on_stops() {
        let stops = |event: &str, rest: &str| read(&input(event, rest)).map(|heard| heard.stops);
        assert_eq!(stops("Stop", r#", "stop_hook_active": false"#), Some(true));
        assert_eq!(stops("Stop", ""), Some(true));
        assert_eq!(stops("Stop", r#", "stop_hook_active": true"#), Some(false));
        let agent = r#", "agent_id": "a1f3", "stop_hook_active": false"#;
        assert_eq!(stops("SubagentStop", agent), Some(false));
        let idle = r#", "notification_type": "idle_prompt""#;
        assert_eq!(stops("Notification", idle), Some(false));
        assert_eq!(stops("UserPromptSubmit", ""), Some(false));
    }
}
