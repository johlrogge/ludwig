---
status: done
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

## Plan

Three steps, each usable on its own. Step 1 was approved by Joakim on 2026-12-21.

1. **Todo list and files.**
   - `ludwig ask "…" --file VISION.md` attaches files to a question. `ludwig show VISION.md --note "…"` asks Joakim to look at a file, without a question.
   - The page starts with "Waiting for you": questions and documents from all sessions, oldest first. A question leaves the list when it is answered, a document when he marks it as read or replies. He can put an item off without losing it.
   - The CLI reads the file and sends its contents, so the daemon never opens a path that a session names. The daemon keeps a copy under its hash, in its own directory. What Joakim read is then on record, even if the file changes later.
   - Text is shown as text and pictures as pictures, never as HTML or script. There is a size limit, with a clear error.
2. **Approvals as facts.** `ludwig ask --approve "Merge feature/x into develop"` gives him Approve and Decline, with room for a comment. `ludwig approved <id>` exits 0 only when he approved. To settle: any program running as him, an agent included, can post to the daemon, so an approval on record is only as trustworthy as the agents are.
3. **Threads.** A message can belong to a topic, and the page can show one topic from start to end.

Files as readable Markdown come after step 1, if plain text turns out to be too little.

Until sessions have an inbox, the coordinator keeps an open question "What next?" on the page, so that Joakim can start something from the browser.

Closed without doing (Joakim, question 1238): coordination runs in Ludwig; approvals on record stay with errands, and VISION's line says so.
