---
status: open
---

# Show an overview of ongoing work

From Joakim on 2026-12-21: "I also need an overview on what is going on, what is pending etc. It could be cards or a graph or a map."

## Done when

- One look at the page tells him, for every repo: what is being worked on and by whom, what waits for him, what is blocked and on what, and what comes next.
- It is derived from what sessions report and from the issues, never kept by hand.
- Something that stopped without saying so doesn't look as if it is still going on.

## Proposed shape: cards, one per repo

```
+- ludwig ------------------- 2 at work -+  +- utsikt ------------------- no session -+
| NOW    #9 let sessions talk            |  | NOW    nothing                          |
|        - minion: daemon and CLI  12 m  |  | NEXT   #1 move the view layer           |
|        - minion: page            12 m  |  |        #2 let a project use it          |
| YOU    1 question                      |  | YOU    start its session                |
| NEXT   #10 start sessions              |  |                                         |
|        #12 multi-part questions        |  |                                         |
| STUCK  #8 on utsikt #1                 |  | STUCK  nothing                          |
+----------------------------------------+  +-----------------------------------------+
```

Cards answer "what is going on" at a glance and work in a narrow window. A graph answers another question, what depends on what, and gets useful with more repos that wait for each other. The same facts feed both, so it can come later.

## What it needs

- Tasks: a session says that it starts and finishes something, for which issue, and who does it. Hooks can report subagents by themselves, #3 (report sessions through Claude Code hooks).
- Issues: each repo's issues with their status and what blocks them. A session sends them, since the daemon opens no files that a session names. The format needs a field for "blocked by".
- Which devenvs and sessions run, from #10 (start sessions from Ludwig).
