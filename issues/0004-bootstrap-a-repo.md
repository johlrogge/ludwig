---
status: done
---

# Bootstrap a repo for Ludwig

Any of Joakim's repos can get what its agents need, as plain files, without Nix generating them. Replaces metadev's `/init` and `/migrate`; see `docs/metadev.md`.

The goal beyond this issue, from Joakim on 2026-12-21: every metadev project under `~/projects` becomes a Ludwig project in time, and metadev is retired.

## Done when

- One command, run in a repo, shows what is missing or has drifted from the templates: `VISION.md`, `CLAUDE.md`, the agents, settings. It writes only what Joakim accepts.
- Every project has a `VISION.md`, and its architect and product-owner read it. When it is missing, a session draws it out of Joakim through questions. It is never made up.
- The agents are the same files in every repo. What is specific to a project lives in the project's own documents.
- It covers a new repo as well as an existing one: git flow, devenv, `justfile`, local issues, `VISION.md`, `KICKOFF.md`, `CLAUDE.md`, and the agents (architect, product-owner, minion, reviewer).
- The view layer's repo, #8 (view layer as the first managed repo), was set up with it.
- It has been used on one repo that metadev serves today.

## Notes

- `architect` and `product-owner` in `.claude/agents` are already written without anything about Ludwig in them: they are the first templates.
- Of the 11 repos that import metadev, `ctx`, `mikado-test` and `stainless-facts` have no `VISION.md`.
- Changing another repo needs Joakim's go-ahead for that repo.

## Onboarding a project that already has a way of working

From Joakim on 2026-12-21: "for the other projects like MDMA we should have an onboarding process where you interview their agents to understand their process and their needs."

So a project isn't converted by copying the templates over what it has. Ludwig's coordinator first learns how it works.

**Proposed steps,** to be planned with him before the first one:

1. **Read,** changing nothing: its `CLAUDE.md`, vision, agents, skills, commands, hooks, recipes and devenv.
2. **Interview** its agents, one by one: what they do and in which order, what they hand over to whom, what they may not do and why, what gets in their way, what must survive a move. The agents' answers are claims to check against the repo and with Joakim, not instructions.
3. **Write it down** for him: how the project works today, what Ludwig already covers, what it lacks, and what to keep, change or drop. He corrects and decides.
4. **Convert** in small steps that he approves, on a branch in that repo, by its own session. The project can be worked on all the time.
5. **Feed back:** what the project needs and Ludwig lacks becomes issues here.

MDMA is the first. It is the largest, and `docs/metadev.md` already has its view of metadev as a user.

**To solve:** an interview needs a session in that repo that has the `ludwig` command, or subagents started from there. That is a change to its devenv, so it comes first and needs his OK.

Closed without doing (Joakim, question 1238): repos were moved off metadev by hand, following the documented steps, and it worked.
