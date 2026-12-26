---
status: done
---

# Issues are a graph: what each waits for

Joakim, message 180: "The issues are really a graph. the mikado method. So when an issue waits for another issue, like #257 in mdma waits for bitwarden secrets manager. They need to list which issues they are waiting for (prerequisites). Also look at the mikado-test project".

Plan, to be approved:

- An issue's front matter lists what it waits for: `needs: [12, ludwig#30]`, a number in the same repo or `repo#N` in another listed repo.
- Ludwig derives the graph from the issue files of the listed repos. A card shows "waits for" with each prerequisite's number, title and state, and "holds up" for the issues that wait on it. An unknown or unlisted reference shows as such, never as done.
- An open issue whose prerequisites are all done is ready: the Mikado frontier. Order in a deck: doing, handed, ready, waiting. A session asked to work on a waiting issue is told what it waits for.
- A cycle is shown on the cards it involves, not hidden.
- `issues/README.md` and the template tell sessions to write `needs`, and to file a prerequisite as an issue of its own, in the repo that owns it, when they find one (the Mikado way: try, find what's missing, note it, undo).

Later, with mikado-test: an issue may name a goal (`goal: spec::roadmap::X`); its card then shows the goal's state from the repo's committed `tests/<target>.findings` (passing, failing, todo, blocked), and an issue whose goal passes reads as done.

Done (sweep 2026-12-26): built; cards show needs, what they hold up, cycles and readiness.
