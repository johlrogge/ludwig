---
status: doing
---

# The card shows the issue being worked on

Joakim, message 812: "I want to see which issue agents are working on in the overview. And make sure issues are closed when done." Plan approved in question 823.

Design:

- `ludwig doing --issue N [TEXT]`, with `--agent ID` for a subagent: the session, or one of its subagents, says which local issue it works on. TEXT is optional with `--issue`. Held in memory next to what the session does, per session and subagent; never a fact.
- Unlike the text, going idle doesn't end it. It ends when the same session or subagent names another issue, when the repo's `issues/`, as the deck fold reads them, have it done or don't have it, or when the session ends: its run ends, Claude Code shows it ended, or, for a session that only claims its repo, half an hour without a word from it, as for the text.
- An issue that the repo's issues don't have, or have done, is refused with an error that says so; so is a repo that isn't listed. A claim never replaces the issue of a session proven by its repo's own door. At most 32 sessions and subagents per repo are kept.
- The deck shows, next to whether the repo works, "#N title" for each distinct issue named, the latest first, with who ("session …", "agent …") when more than one names one; at most 4, then "N more". The server derives it; the page renders it.
- Stale: an issue marked `doing` in the repo's checkout (develop) that no live session or subagent names is shown on the deck with "(stale)", and its card says so.
- The guide tells sessions to run `ludwig doing --issue N` when they start an issue, to set `status: doing` on develop then, and that the merge finishing an issue sets `status: done` in the same branch. The prompt of a resumed session says to name the issue again.

Done when the overview shows which issue each repo works on, and an issue left `doing` without anyone on it stands out.
