---
status: doing
---

# Let sessions talk to each other

Today a session can only reach Joakim. Ludwig's coordinator needs to ask another repo's coordinator for something and get an answer, first with the view layer's repo in #8 (view layer as the first managed repo).

## Done when

- A session can send a question or a message to a repo by name, and whoever coordinates that repo receives it and can answer.
- A message to a repo without a running session waits there, and the page shows that it is waiting.
- Joakim sees the conversations on the page and can step in.
- A message from another session is a request, never Joakim's approval. The receiver can see who sent it.

## Plan

Approved by Joakim on 2026-12-21.

- **Address:** a repo, by the name of its directory. Whoever coordinates it receives the message, whichever session that is at the time.
- **Send:** `ludwig ask --to utsikt "…"` and `ludwig say --to utsikt "…"`, with `--file` as today. Without `--to` they go to the operator, as now. `ludwig answer <id>` waits for the answer, whoever gives it.
- **Receive:** `ludwig inbox` waits for the next message to this repo, prints it with its id and sender, and ends. `ludwig inbox --open` lists the questions that were taken but not answered, for a session that takes over from another. A session runs `inbox` in the background, so a message wakes it the way the operator's answers do today. `ludwig reply <id> "…"` answers.
- **Nothing is lost:** a message waits until a session has taken it, also across restarts. The page shows messages that nobody has taken.
- **The operator's inbox line:** the page gets a box to write to any repo, at any time. It replaces the standing question "What next?".
- **On the page:** a section with the messages between repos, newest first. The operator can answer any open one.
- **Who said it** is always shown: the operator or a repo. A message from a repo is a request, never the operator's approval.

Left for later: starting a session when a message arrives and none is running, #10 (start sessions from Ludwig).

## To settle

- Any program running as the operator can claim to be a repo, or post as the page does. For now the sender is shown as claimed, without proof. Joakim's idea for solving it is in #10 (start sessions from Ludwig).
