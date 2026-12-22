---
status: open
---

# See a repo's goals, and which is being worked on

Joakim, 2026-12-22 (question 340): every Rust repo (hicli, moniker, MDMA and later ones) plans with mikado-test and tests the plan with it, and Ludwig shows the goals being worked on.

mikado-test's model (its answer to question 344): goals form a tree (themes, goals, claims, examples); a node passes, fails, is todo or is blocked; a goal is done when all it names passes, else open; the frontier is the ranked list of nodes that ran and did not pass. Today a machine can read `tests/<target>.findings` (committed, flat, one line per node, fresh while its source fingerprint matches) and `cargo test --test <target> -- --emit goals` (the tree as Markdown, but it runs the spec).

What mikado-test would add for Ludwig, in its own repo: `--emit goals` as JSON lines (name, parent, state, open count, prose, frontier rank), or the goal's parent in the record; reading the tree without running it (its #34); and a `goal:` field in an issue's front matter.

Done when a repo's deck shows its goal tree, done and open, read from its committed records without running anything; the goal its session works on is marked, from `ludwig doing --goal <name>` or from the issue it is doing; and a record that is not fresh says so instead of passing for current.

Needs mikado-test's machine-readable goals first; ask it, don't build its side here.
