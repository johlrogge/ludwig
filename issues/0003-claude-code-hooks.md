---
status: open
---

# Report sessions through Claude Code hooks

Sessions show up in Ludwig without anyone remembering to report them. Builds on #1 (kick bike bus).

## Done when

- Hooks in `.claude/settings.json` call the `ludwig` CLI on session start, session stop, and when a session waits for Joakim.
- The page shows which sessions are running and which are waiting for him.
- A hook never blocks or breaks a session when the daemon is down, and the missed report is visible rather than silently dropped.
- Ludwig's own sessions use the hooks.
