---
status: open
---

# Let sessions talk to each other

Today a session can only reach Joakim. Ludwig's coordinator needs to ask another repo's coordinator for something and get an answer, first with the view layer's repo in #8 (view layer as the first managed repo).

## Done when

- A session can send a question or a message to a repo by name, and whoever coordinates that repo receives it and can answer.
- A message to a repo without a running session waits there, and the page shows that it is waiting.
- Joakim sees the conversations on the page and can step in.
- A message from another session is a request, never Joakim's approval. The receiver can see who sent it.

## To settle in the plan

- How a running session notices a new message: a hook, a background wait, or a check between tasks. Overlaps with #3 (Claude Code hooks).
