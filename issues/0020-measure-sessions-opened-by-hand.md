---
status: done
---

# Show memory and processes for sessions opened by hand

Joakim, 2026-12-21: "why does the sessions not have the metrics that repos do. Utsikt says how many processes are running and how much ram is used. Modular-digital-music-array and ludwig does not."

A session that Ludwig starts is a systemd unit of its own, and its numbers come from that unit's cgroup. A session that Joakim opens in a terminal shares his login's scope (`session-N.scope`) with everything else he runs, so the cgroup can't be used. `claude agents --json` gives each session's `pid`, though.

Done when every running session on the page shows memory and a count of processes, measured as the session's process and everything below it (`/proc`, read when the list is read, already every 5 s while a page is open). The page says which of the two ways a number comes from only if it matters to the reader. Watch out: background sessions run under a shared `claude` daemon, whose tree must not be counted for each of them.

Closed without doing (sweep 2026-12-26): sessions, the coordinator too, are started by Ludwig and have their unit's metrics.
