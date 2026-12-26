---
status: done
---

# Report sessions through Claude Code hooks

Sessions show up in Ludwig without anyone remembering to report them. Builds on #1 (kick bike bus).

## Done when

- Hooks in `.claude/settings.json` call the `ludwig` CLI on session start, session stop, and when a session waits for Joakim.
- The page shows which sessions are running and which are waiting for him.
- A hook never blocks or breaks a session when the daemon is down, and the missed report is visible rather than silently dropped.
- Ludwig's own sessions use the hooks.

## Plan (2026-12-22, Joakim's messages 280/281)

What holds today: sessions opened by hand show running/idle through `claude agents --json`. Sandboxed sessions don't: their own home and pid namespace hide them, so they show "unknown", and their `doing` never clears on idle.

- Ludwig passes the hooks on the command line of the sessions it starts (`claude --settings '<json>'`, only the `hooks` key, pinned by a test). Nothing goes into a repo's `.claude/settings.json` or the sandbox's home; repos change nothing.
- One command, `ludwig hook`, for every event: SessionStart → started; UserPromptSubmit, PostToolUse → working; Notification permission prompt → waiting (with its one-line message); Notification idle, Stop → idle; SessionEnd → ended. Never PreToolUse or PermissionRequest: Ludwig is never in the path that allows or denies.
- It never blocks or breaks a session: one try with a 2 s deadline, always exit 0, nothing on stdout except, on SessionStart when the session hasn't read the guide, one line saying to run `ludwig guide`.
- A missed report is counted in the session's own state dir and said on stderr; the next report that gets through carries the count, and the page shows it as a problem ("mdma: 3 reports missed since 14:02") until the session ends.
- Reports are memory, not facts, and are accepted only through a repo's own door (never the shared socket). The hub takes whichever is newer, a look or a report.

Slices: S1 sandboxed sessions show working, idle, waiting and ended, and `doing` clears on idle there; missed reports show as problems. S2 SessionStart points at the guide. S3 is #22 (the deck shows busy vs listening). Left out: hooks in sessions opened by hand (looks cover them), answering permission prompts from the page.

Done (sweep 2026-12-26): built; `ludwig hook` on every session Ludwig starts, missed reports shown as problems. Its third slice was #22.
