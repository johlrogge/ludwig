---
status: doing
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

## Settled in the plan

- `ask` prints the question's id, then waits for the answer. `answer <id>` waits for the answer to an earlier question, for when the first wait was cut off: Claude Code's Bash tool stops a foreground command after 10 minutes at most. `--no-wait` on either returns at once.
- A session is identified by `CLAUDE_CODE_SESSION_ID`, which Claude Code sets, plus its working directory.
- The daemon listens on `127.0.0.1:5839` and checks `Host` and `Origin`, so other web sites open in the same browser can't read the page or post answers.
- `just serve` starts the daemon; there is no autostart.
- The daemon and the page meet at `components/page/web/src/api.ts`. Both sides test against `components/page/web/tests/view.json`.
