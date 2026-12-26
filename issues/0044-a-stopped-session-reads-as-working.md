---
status: doing
roadmap: reliable
---

# A stopped session reads as working

2026-12-23, after #42: Joakim stopped the Ludwig session that Ludwig had started (`ludwig-d780bc0c-ludwig.service`, inactive) while it was in a turn. Its last hook said working, and no Stop or SessionEnd came. The `ludwig` card has said "working · 111 min" since, with no agents and no CPU. Meanwhile the coordinator runs outside Ludwig (a Claude Code job, no hooks), so the repo has a session but none whose run Ludwig can see.

Done when a session whose run has ended, or whose last report is older than its run, never reads as working; and a repo whose only live session sends no hooks says so ("no signal from its session") instead of borrowing a dead session's state.
