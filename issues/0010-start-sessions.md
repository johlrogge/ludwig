---
status: open
---

# Start sessions from Ludwig

Ludwig starts the Claude Code sessions it coordinates, instead of only seeing the ones Joakim started. Decided by Joakim on 2026-12-21.

## Done when

- A session can be started in a repo, inside that repo's devenv, from the page and from the CLI.
- The page shows it, and it can be stopped from there. A stopped session leaves no processes behind.
- A session that crashes, or never gets going, is shown as that.

## To settle in the plan

- How it runs: without a terminal, or in one that Joakim can join.
- Who answers Claude Code's permission prompts when nobody watches the terminal.
- How many may run at once, given the memory they take.
