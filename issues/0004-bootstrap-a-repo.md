---
status: doing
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
