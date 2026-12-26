---
status: done
---

# See at a glance whether a repo is working

Joakim, 2026-12-23 (message 547): "It is a bit hard for me to understand if repo is currently doing work or not."

What's wrong today:

- The card shows no activity at all; "Working" or "Idle" is only in the sessions list further down.
- "Idle" comes from the Stop hook, which fires when the main conversation's turn ends, though its subagents (minions, reviewers) and background commands go on working. A coordinator waiting for a minion is the usual state, and it reads as idle.
- After Ludwig restarts, every session is "unknown" until its next hook, and an idle session sends none.

Done when each card has one line at the top saying what the repo does now, and since when: working (its own turn, or N agents in the background), waiting for Joakim (a permission prompt or a question, which the card already marks), idle since HH:MM, or not running. It stays right across a Ludwig restart.

Signals, all progress in memory, none a fact: the hooks Ludwig sets (add SubagentStart and SubagentStop to count running agents), and the session unit's CPU use from systemd (`CPUUsageNSec`), which also sees builds and tests, and is there right after a restart. Model time uses no CPU, so CPU alone can't say idle.

Done (sweep 2026-12-26): built; each deck says first what its repo does now.
