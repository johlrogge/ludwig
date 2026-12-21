---
status: open
---

# Move Ludwig's own coordination into Ludwig

Plans, questions and approvals for Ludwig's slices go through the web page, not only the terminal. Builds on #1 (kick bike bus).

Why it matters, from Joakim on 2026-12-21: he could no longer find the open questions about `VISION.md` in the terminal's scrollback.

## Done when

- The page has one todo list for Joakim: every question, approval and document that waits for him, from all sessions. An item stays until he has dealt with it, however much is said after it.
- A message can link to local files, such as a draft vision or a screenshot. He opens them from the page, and they are shown there as readable text or pictures.
- Messages belong to a thread per topic, and the page shows them that way.
- An approval is a fact: what was approved, by whom and when. An agent can check it with the CLI instead of trusting prose.
- The plan for #3 (Claude Code hooks) is proposed, discussed and approved in Ludwig.

## To settle in the plan

- Which files the daemon may serve. A page that opens any path a session names could show secrets, so probably only files inside the session's repo, and never run as HTML or script.
- Whether a link shows the file as it is now, or as it was when it was sent.
