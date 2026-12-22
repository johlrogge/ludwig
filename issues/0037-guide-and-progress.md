---
status: open
---

# Sessions read Ludwig's guide, and say what they do

Joakim, 2026-12-22 (message 238): "It says often on the sessions that you don't know what it does now. We probably need the agents to acknowledge messages and report progress. I also think that ludwig could have a command where agents read instructions on how to interact with ludwig. It needs to recheck whenever ludwig restarts. The inbox can add a fake message in there when it reconnects to ludwig daemon".

Plan, to be approved:

- `ludwig guide` prints how a session works with Ludwig: talking, blocking, issues and needs, waiting, tasks from the coordinator, the sandbox. It comes from the running daemon, so it is always the version that runs; each repo's CLAUDE.md shrinks to one line: run `ludwig guide` first. The guide has a version (a hash of its text).
- When `ludwig inbox` reconnects after Ludwig was down, and the guide's version changed, it returns a message of its own first: "Ludwig was restarted and its guide changed: run `ludwig guide` again". Marked as from Ludwig itself, not the operator.
- Acknowledge: taking a message is shown on the page at once ("taken by <repo>"), so a sender sees it arrived.
- Progress: `ludwig doing "…"` sets what the session is doing now, one line, held in memory (not a fact), shown on its deck as "now: …" with its age; it clears on `ludwig say`, a block, or when the session goes idle. The guide asks for it at each step of a task.
