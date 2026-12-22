---
status: open
---

# Sessions wait for Ludwig to come back

Joakim, 2026-12-22 (message 206): "Both mdma and utsikt did not understand that they should wait for ludwig to come back up if it goes down. They concluded it was not their job to restart ludwig (correct) but just gave up (wrong)."

Done: `templates/CLAUDE.md` tells sessions to wait and retry. Proposed: `ludwig inbox`, `ludwig answer` and the wait of `ludwig ask` wait by themselves while the daemon is down (saying so once on stderr), so no session needs to know; `--no-wait` still exits at once.
