---
status: done
---

# A blocked status, and the coordinator helps unblock

Joakim, 2026-12-22: "I think we need a 'blocked status' and you need to assist in unblocking". Seen that day: MDMA stopped on Claude Code's auto-mode check and said so only in its terminal; earlier it went quiet with work uncommitted, and nobody knew why.

Done when:
- A session says `ludwig blocked "why"` (with `--issue N`) when it can't go on, and `ludwig unblocked` when it can. It is a fact, like a status.
- The repo's deck, and the card if an issue is named, show BLOCKED with the reason, until unblocked.
- The coordinator gets it as a message at once, judges it, and either unblocks it itself (an answer, a task, a restart) or puts one short question to Joakim with what he must do.
- Every repo's CLAUDE.md says to use it instead of waiting silently or asking in the terminal.

Later, with #3 (hooks): a session that waits on its own terminal, such as a permission prompt, counts as blocked without saying so.

Done (sweep 2026-12-26): built; `ludwig blocked`/`unblocked`, BLOCKED on decks and cards, in the guide.
