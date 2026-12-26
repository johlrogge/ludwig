---
status: done
roadmap: reliable
---

# The daemon stalls, and every wait gives up at once

2026-12-26, about 01:58: the coordinator's `ludwig inbox` and its `ludwig ask` (question 1162, which had been posted) both failed in the same moment with "the ludwig daemon didn't reply in time (Timed out) … it is up, but stuck". Half a minute later `ludwig inbox --open` answered in 0.4 s, and `ludwig answer 1162` resumed the wait. It happened once before, to the previous coordinator's `ludwig inbox`.

So something holds up every request for more than the client's 5 s (`components/ipc/src/client.rs`, `TIMEOUT`): most likely work that blocks the loop that serves requests (systemd, git, Secrets Manager, the disk), or a lock held across it. And a wait that times out ends: a session that doesn't start its inbox again stops hearing the operator.

Done when the daemon's log says what it was doing when a request waited longer than a second, the cause is found and moved off the path that replies, and a long wait (`inbox`, `ask`, `answer`) that gets no reply in time tries again by itself, as it does when the daemon is down, instead of ending.

The same stall hit moniker: its's `ludwig inbox` failed the same way (message 1168). So it holds up every session, not one request.

## Found

Every request takes the hub's lock (`admit` first), and that lock was held while facts were stored: `Owner::record` appended to the fact log, which syncs the file to disk (`sync_all` in stainless-facts), and `send` wrote and synced a message's files there too. On a machine that builds Rust at load 15 to 20, one sync can take seconds, and every session's poll waited for it. Each socket also served its requests one at a time, so a slow one (a `run`'s git, a store) held up the rest of that socket.

Now one writer at a time decides, stores without the hub's lock and folds in (`hub::held::Writing`); what only reads goes on meanwhile. Every request is served on a thread of its own. The daemon's output tells a request that took over a second (`ludwig: a next_message request through the socket of moniker took 6.2s`) and a lock held over a second, where it was taken. `inbox`, `ask` and `answer` ask again after no reply in time, and say so.

Not changed: every poll still folds the whole view under the lock (`publish`), which costs processor time.
