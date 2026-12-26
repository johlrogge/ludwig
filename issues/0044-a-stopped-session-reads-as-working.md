---
status: done
roadmap: reliable
---

# A stopped session reads as working

2026-12-23, after #42: Joakim stopped the Ludwig session that Ludwig had started (`ludwig-d780bc0c-ludwig.service`, inactive) while it was in a turn. Its last hook said working, and no Stop or SessionEnd came. The `ludwig` card has said "working · 111 min" since, with no agents and no CPU. Meanwhile the coordinator runs outside Ludwig (a Claude Code job, no hooks), so the repo has a session but none whose run Ludwig can see.

Done when a session whose run has ended, or whose last report is older than its run, never reads as working; "since" of working restarts when nothing that worked before works on (a session that no hook tells of, or Ludwig's run with the sessions whose hooks report during it); and a repo that works only through sessions outside Ludwig, which it neither started nor hears hooks from, says "· outside Ludwig" after its working text. (Joakim, question 1257.)
