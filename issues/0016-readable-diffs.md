---
status: done
---

# Show changes in a readable way

From Joakim on 2026-12-21, about a patch attached to a question: "reading patches is hard, we need a UI for that."

## Done when

- A change that a session shows him reads as a change on the page: per file, old and new text told apart by more than colour, with changed words marked within a line, since prose has long lines.
- Unchanged parts are folded and can be opened.
- He can comment on a line, and the comments reach the session with his answer.
- It works in a narrow window, and in light and dark.

## To decide

- What a session sends: a patch file, or a branch or commit range that the CLI turns into one. The page renders what it gets, so the daemon does the parsing.
- How it joins approvals, step 2 of #2 (move coordination into Ludwig): approving a merge is where a diff is needed most.

Until then, sessions describe a change in plain words in the question, and don't attach patches.

Closed without doing (sweep 2026-12-26): errands show their diff for approval; nobody asked again.
