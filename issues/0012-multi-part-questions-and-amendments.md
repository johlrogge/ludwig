---
status: done
---

# Ask in several parts, and amend answers

From Joakim on 2026-12-21, after answering utsikt's vision questions: "we probably need multi part questions and a possibility to amend previous answers". Those were three separate questions, and the answer to the second corrected the first.

## Done when

- One question can have several parts, each with its own answer box, and choices where that fits. The operator can answer some parts now and the rest later, and sees which are left.
- The session gets the answers part by part, so it doesn't have to guess which text answers what.
- The operator can amend an answer from the history. The page shows the latest text, and that it was amended. The earlier text stays in the log.
- An amendment reaches the session that asked, also when it has already acted on the first answer.

## To settle in the plan

- Whether the session wakes at the first answered part, or when all of them are.
- An amendment has to wake a session that no longer waits. That is what the inbox in #9 (let sessions talk to each other) is for, so amendments come after it.
- An approval that was already acted on can't be undone by amending it. The page should say so.

## Built: questions in parts

The first half, as Joakim approved it (questions 587 and 590):

- `ludwig ask --part "…" [--option "…"] --part "…"`: 2 to 8 parts, at most 1000 characters each. The page shows one form; an option fills its part's box.
- Submit sends the parts that are filled; the rest stay open. Save keeps the boxes in `drafts.json` in the data directory: progress, not facts.
- The session wakes at each submit: `ludwig ask` prints `part N: …` and the parts still open, and `ludwig answer <id> --after N` waits for the next submit.
- A question in one part keeps its facts; one in parts has `Answered` facts, by part number.

## Built: amending answers

The second half, as Joakim approved it (question 893: build it; the amendment wants a reply; amend both from the history and on a waiting question's parts that are answered):

- Amend on every answer in the history, and on the answered parts of a waiting question in parts. It opens a box with the answer as it is, always below: "The session may already have acted on this answer. Amending tells it and records the new text; it undoes nothing it did." `POST /amendments`, from the page only; no CLI command.
- One append writes an `Amended` fact and a message from the operator to the repo that asked: the new text, what it was, and "If you acted on the earlier answer, say in your reply what you did about it." It wants a reply, so it stays in `ludwig inbox --open` until `ludwig reply`.
- The answer keeps its earlier texts, its submits and its place in the history: `ludwig answer <id> --after N` isn't woken. `ludwig answer` prints the latest text, with "(amended)".
- The page shows the latest text, "amended <time>", a link to the message, and the earlier texts folded under "earlier".
- Refused: a blank or too long text, the text it has already, a part without an answer, a document, a question between repos, and a question whose repo isn't known (no button).
- Not built: amending a document's reply or a repo's answer, taking an answer back, moving the entry to the top, tracking whether the session acted.
