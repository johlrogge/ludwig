---
status: done
needs: [59]
roadmap: reliable
---

# Ludwig reads the reply to its check, and asks again when it doesn't fit the deck

Ludwig's check (`checks::ping`) asks a repo to make its issues true and reply with one word: `working`, `blocked` or `idle`. Today the reply only shows that the repo hears; nobody reads the word. The operator (question 1792, "(b) after (a)", (a) being #59; message 1802): "the daemon can ask the nodes if it does not know what the node is waiting for".

Design:

- The daemon parses the reply once, trimmed and in any case, into working, blocked, idle or another word, and compares it with the repo's deck: `working` fits when an issue is doing (named with `ludwig doing --issue`, or marked doing); `blocked` fits when a block stands on the operator or a repo; `idle` fits when no block stands, nothing is doing, and no message to the repo waits for it (untaken, or taken and owing a reply; Ludwig's own checks aside). One fold over reply × deck gives one outcome type.
- A check taken with no reply within `ANSWER` doesn't fit either. One not taken in time while its run runs is not responding, which the coordinator hears of already, and it ends there; one whose session ended before it took it is told to the coordinator at once. Whether the run still runs comes from what runs now, so a daemon that starts again tells it too; while the look at what runs fails, the check waits. Known and accepted: after a daemon restart, an untaken check whose run still runs is settled without a not-responding, as that is in memory; a fresh check follows.
- A block on something else (no `--on`) is asked, once, what it waits on (the operator, message 1802: "the daemon can ask the nodes if it does not know what the node is waiting for"). If it keeps the block on something, or replies anything else, that is settled: the coordinator heard of the block when it was said (#59).
- A fitting reply is no news to anyone.
- When it doesn't fit, or the word is unknown, Ludwig first asks the repo itself, once: a follow-up message from Ludwig that wants a reply, saying exactly what doesn't fit and which command makes it true, such as "You said working, but no issue of yours is doing: run `ludwig doing --issue <N>`".
- Only if the follow-up has no reply within `ANSWER` and the deck still doesn't fit, or its reply doesn't fit either, the coordinator gets one message saying what doesn't fit. If the repo makes it true, nobody hears of it.
- A repo whose session ended since the check gets no follow-up it can't see: the coordinator hears at once that its session ended before Ludwig could ask again, or, while a follow-up waited, before it replied to that.
- Every check ends, settled or told, within twice `ANSWER` while Ludwig can tell what runs; while it can't (before the first look after a daemon start, or while looks fail), the check waits. What the repo replies after it ended is not read.
- Each step happens once per check: that a message was a check, its follow-up, and that it was settled or told are facts, so a daemon that starts again doesn't repeat them. Checks from before this have no such fact and are not read.
- `templates/guide.md` and `docs/overview.md` say so.

Done when a fitting reply sends nothing, a mismatching one sends one follow-up and then, unfixed after `ANSWER`, one coordinator message (none if fixed), an unknown word gets a follow-up, and a restart repeats nothing; with tests.
