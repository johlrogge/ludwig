---
status: open
---

# See a repo's goals, and which is being worked on

Joakim, 2026-12-22 (question 340): every Rust repo (hicli, moniker, MDMA and later ones) plans with mikado-test and tests the plan with it, and Ludwig shows the goals being worked on.

mikado-test's model (its answer to question 344): goals form a tree (themes, goals, claims, examples); a node passes, fails, is todo or is blocked; a goal is done when all it names passes, else open; the frontier is the ranked list of nodes that ran and did not pass. Today a machine can read `tests/<target>.findings` (committed, flat, one line per node, fresh while its source fingerprint matches) and `cargo test --test <target> -- --emit goals` (the tree as Markdown, but it runs the spec).

Joakim, question 384: mikado-test stays generic and knows nothing of Ludwig; Ludwig knows mikado-test and its integration points. So mikado-test adds a documented, versioned machine-readable goals output for any tool (its #46), and reading the tree without running it (its #34). Linking an issue or a session's work to a goal is Ludwig's side.

Done when a repo's deck shows its goal tree, done and open, read from its committed records without running anything; the goal its session works on is marked, from `ludwig doing --goal <name>` or from the issue it is doing; and a record that is not fresh says so instead of passing for current.

Needs mikado-test's machine-readable goals (its #46) first.
