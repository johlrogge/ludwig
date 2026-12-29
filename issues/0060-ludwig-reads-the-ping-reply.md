---
status: open
needs: [59]
roadmap: reliable
---

# Ludwig reads the reply to its check, and asks again when it doesn't fit the deck

Ludwig's check (`checks::ping`) asks a repo to make its issues true and reply with one word: `working`, `blocked` or `idle`. Today the reply only shows that the repo hears; nobody reads the word. The operator (question 1792, "(b) after (a)", (a) being #59; message 1802): "the daemon can ask the nodes if it does not know what the node is waiting for".

Design:

- The daemon reads the reply word, trimmed and in any case, and compares it with the repo's deck: `working` fits when an issue is doing (named with `ludwig doing --issue`, or marked doing); `blocked` fits when a block stands; `idle` fits when no block stands, nothing is doing, and no message to the repo waits for it (untaken, or taken and owing a reply; Ludwig's own checks aside). One fold over word × deck gives one outcome type.
- A fitting reply is no news to anyone.
- When it doesn't fit, or the word is unknown, Ludwig first asks the repo itself, once: a follow-up message from Ludwig that wants a reply, saying exactly what doesn't fit and which command makes it true, such as "You said working, but no issue of yours is doing: run `ludwig doing --issue <N>`".
- Only if the follow-up has no reply within `ANSWER` and the deck still doesn't fit, or its reply doesn't fit either, the coordinator gets one message saying what doesn't fit. If the repo makes it true, nobody hears of it.
- Each step happens once per check: that a message was a check, its follow-up, and that it was settled or told are facts, so a daemon that starts again doesn't repeat them. Checks from before this have no such fact and are not read.
- The coordinator's own checks are not followed up, as with its blocks.
- `templates/guide.md` and `docs/overview.md` say so.

Done when a fitting reply sends nothing, a mismatching one sends one follow-up and then, unfixed after `ANSWER`, one coordinator message (none if fixed), an unknown word gets a follow-up, and a restart repeats nothing; with tests.
