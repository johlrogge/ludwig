---
status: done
---

# Sessions wait for Ludwig to come back

Joakim, 2026-12-22 (message 206): "Both mdma and utsikt did not understand that they should wait for ludwig to come back up if it goes down. They concluded it was not their job to restart ludwig (correct) but just gave up (wrong)."

Done: `templates/CLAUDE.md` tells sessions to wait and retry. Proposed: `ludwig inbox`, `ludwig answer` and the wait of `ludwig ask` wait by themselves while the daemon is down (saying so once on stderr), so no session needs to know; `--no-wait` still exits at once.

Done (question 208): `ludwig inbox`, `ludwig answer` and `ludwig ask` retry while the daemon is unreachable (socket missing, connection refused, or lost mid-wait), with a backoff from half a second up to 4 seconds; they say "Ludwig is down; waiting for it to come back" once on stderr and "Ludwig is back" when it is. `ask` also waits before its post, but never posts again once the daemon may have got it: then it says so and fails. `inbox` waits to take a message it printed, so that it isn't printed twice; a session that takes a message it already took is told it's done. A daemon that is up but doesn't reply in time isn't down: that fails at once, saying so. `--no-wait`, `inbox --open`/`--save` and the commands that only send fail at once as before. The loops `until ludwig inbox; do sleep 5; done` in `templates/CLAUDE.md` are gone.
