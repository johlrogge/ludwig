---
status: open
---

# Kick bike bus with a web page

The smallest thing Joakim can use: a Claude Code session posts a question or a status, he sees it in his local browser and answers there, and the session receives the answer.

## Done when

- `ludwig` runs as a daemon: the only writer of a stainless fact log in `~/.local/share/ludwig`, listening on an NNG IPC socket in `$XDG_RUNTIME_DIR`.
- `ludwig ask` posts a question and gets the answer; `ludwig say` posts a status. Both fail clearly when the daemon isn't running.
- The daemon serves a page on localhost only, updated live: sessions, open questions, an answer box.
- Questions and answers survive a daemon restart.
- Only messages, answers and sessions are facts.
- The daemon folds and derives; the page renders what it gets.
- The page is TypeScript on the first piece of our own view layer: views as data, typed `h()`, no JSX. Build only what this page needs, including keeping focus and typed text in the answer box across live updates.

## To settle in the plan

- Whether `ask` blocks until answered, or returns an id to poll. Claude Code's Bash tool stops a foreground command after 10 minutes at most, so a blocking `ask` has to be resumable.
- What identifies a session before the hooks in #3 (Claude Code hooks) exist.
- How the page is protected from other web sites open in the same browser: binding to localhost alone does not stop them from posting answers.
