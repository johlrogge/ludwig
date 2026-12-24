---
status: doing
---

# Sessions stay reachable: a reminder to listen, and a restart when stuck

Joakim, message 924: "check on the other agents occasionally so that they are not stuck… restart agents that don't pong in time"; message 934: "Sometimes you stop listening to messages. What can we do about that?" The plan was approved in question 937.

- When a session that Ludwig started ends its turn (its own Stop, never a subagent's) while no `ludwig inbox` of its repo listens, `ludwig hook` tells Claude Code to go on: "Start `ludwig inbox` in the background: nobody hears the operator." Never when a Stop hook already made it go on, and never when Ludwig can't tell.
- The daemon pings a Ludwig-started session's repo, with a message from Ludwig itself that wants a reply, when its deck has been working with no hook for 30 minutes, or a message to it has been untaken for 15 minutes. A ping not taken within 10 minutes makes the deck read "not responding" and tells the coordinator's repo; then Ludwig restarts the session with its conversation, at most once an hour per repo, and tells the coordinator what it did. Never for a session that Ludwig didn't start; none of it is stored.

Done when both work, tested in memory with a clock that the tests move.
