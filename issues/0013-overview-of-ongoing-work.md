---
status: doing
---

# Show an overview of ongoing work

From Joakim on 2026-12-21: "I also need an overview on what is going on, what is pending etc. It could be cards or a graph or a map."

## Done when

- One look at the page tells him, for every repo: what is being worked on and by whom, what waits for him, what is blocked and on what, and what comes next.
- It is derived from what sessions report and from the issues, never kept by hand.
- Something that stopped without saying so doesn't look as if it is still going on.

## Shape: a deck per repo, a card per feature

Joakim on 2026-12-21, about a first sketch with one card per repo: "one card deck per repo. I will need to be able to view all cards at once. But I think cards are like 'features'".

```
ludwig                                                          2 at work, 1 for you
+- #9 ---------- NOW -+ +- #13 ----- FOR YOU -+ +- #10 --------- NEXT -+ +- #8 ------- STUCK -+
| Sessions talk to    | | Overview of ongoing | | Start sessions       | | Ludwig uses utsikt |
| each other          | | work                | |                      | |                    |
| daemon, CLI   12 m  | | 1 question          | |                      | | waits for          |
| page          12 m  | |                     | |                      | | utsikt #1          |
+---------------------+ +---------------------+ +----------------------+ +--------------------+

utsikt                                                                       no session
+- #1 --------- NEXT -+ +- #2 --------- NEXT -+
| Move the view layer | | Let a project use   |
+---------------------+ +---------------------+
```

- A card is a feature: an issue, from the moment it is filed until it is done. It carries what belongs to it: who works on it, its questions and documents, what it waits for.
- A deck is a repo. All cards of all decks can be seen at once, and a deck can be folded to its headline.
- Opening a card shows its story from start to end. This is the "thread per topic" from step 3 of #2 (move coordination into Ludwig), so the two become one.
- A graph of what waits for what can come later, from the same facts.

## What it needs

- Tasks: a session says that it starts and finishes something, for which issue, and who does it. Hooks can report subagents by themselves, #3 (report sessions through Claude Code hooks).
- Issues: each repo's issues with their status and what blocks them. A session sends them, since the daemon opens no files that a session names. The format needs a field for "blocked by".
- Which devenvs and sessions run, from #10 (start sessions from Ludwig).
- Which feature a question, document or message belongs to: `--issue <n>` when it is sent. What belongs to none is shown on the repo's deck.
