---
status: open
---

# The daemon stalls, and every wait gives up at once

2026-12-26, about 01:58: the coordinator's `ludwig inbox` and its `ludwig ask` (question 1162, which had been posted) both failed in the same moment with "the ludwig daemon didn't reply in time (Timed out) … it is up, but stuck". Half a minute later `ludwig inbox --open` answered in 0.4 s, and `ludwig answer 1162` resumed the wait. It happened once before, to the previous coordinator's `ludwig inbox`.

So something holds up every request for more than the client's 5 s (`components/ipc/src/client.rs`, `TIMEOUT`): most likely work that blocks the loop that serves requests (systemd, git, Secrets Manager, the disk), or a lock held across it. And a wait that times out ends: a session that doesn't start its inbox again stops hearing the operator.

Done when the daemon's log says what it was doing when a request waited longer than a second, the cause is found and moved off the path that replies, and a long wait (`inbox`, `ask`, `answer`) that gets no reply in time tries again by itself, as it does when the daemon is down, instead of ending.

Again a few minutes later: moniker's `ludwig inbox` failed the same way (message 1168). So it is not one session's request, and not rare.
