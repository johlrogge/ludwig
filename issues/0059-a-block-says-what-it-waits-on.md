---
status: done
roadmap: reliable
---

# A block says what it waits on, and only what isn't a wait on the operator reaches the coordinator

Today every `ludwig blocked "<why>"` goes to the coordinator as "blocked: …", and the coordinator mostly rewords it to the operator ("Waiting for Joakim: …"). The operator (question 1792): "Better one notification too many than too few. But the daemon could check if the message is actually waiting for me and the repo could say 'waits for answer' and not just blocked. Differentiate if it is blocked on me or something else (like waiting for another repo)."

Design:

- `ludwig blocked` takes what the block waits on: `--on operator` (waits for the operator's answer), `--on <repo>` (waits for another repo), or nothing (anything else; today's behaviour). It is one type, what a block waits on, stored in the `Blocked` fact; old facts without it read as something else.
- Waits on the operator: the daemon checks that the repo has an open question or document to the operator. If it has, the coordinator gets no message, and the repo's deck shows the block as "waits for your answer" with those questions and documents listed. If it has none, the block goes to the coordinator as today, saying the claim didn't hold: it says it waits for the operator, but has no open question to them.
- Waits on a repo: goes to the coordinator, naming the repo and whether this repo has an open question to it.
- Otherwise: to the coordinator as today.
- An answer to the last open question doesn't end the block; the repo still unblocks. If it still stands 15 minutes after the answer, the coordinator hears of it once (review of the first cut).
- A question or document the operator put off holds no block: such a block reaches the coordinator, saying so.
- The server derives where a block on the operator stands (held, put off, answered, unasked); the deck and the card of the block's issue show the same.
- `operator` is no repo's name, so `--on operator` is unambiguous.
- `templates/guide.md` says what `ludwig blocked` takes and when to use which; so does Ludwig's check, where it mentions `ludwig blocked`.

Done when a block on the operator with an open question sends the coordinator nothing and its deck lists the questions, and one without an open question reaches the coordinator saying so; with tests.
