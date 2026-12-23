---
status: open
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

Left: amending earlier answers.
