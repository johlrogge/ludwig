---
status: done
---

# See a repo's goals, and which is being worked on

Joakim, 2026-12-22 (question 340): every Rust repo (hicli, moniker, MDMA and later ones) plans with mikado-test and tests the plan with it, and Ludwig shows the goals being worked on.

mikado-test's model (its answer to question 344): goals form a tree (themes, goals, claims, examples); a node passes, fails, is todo or is blocked; a goal is done when all it names passes, else open; the frontier is the ranked list of nodes that ran and did not pass. Today a machine can read `tests/<target>.findings` (committed, flat, one line per node, fresh while its source fingerprint matches) and `cargo test --test <target> -- --emit goals` (the tree as Markdown, but it runs the spec).

Joakim, question 384: mikado-test stays generic and knows nothing of Ludwig; Ludwig knows mikado-test and its integration points. So mikado-test adds a documented, versioned machine-readable goals output for any tool (its #46), and reading the tree without running it (its #34). Linking an issue or a session's work to a goal is Ludwig's side.

Done when a repo's deck shows its goal tree, done and open, read from its committed records without running anything; the goal its session works on is marked, from `ludwig doing --goal <name>` or from the issue it is doing; and a record that is not fresh says so instead of passing for current.

Needs mikado-test's machine-readable goals (its #46) first.

## Design

Joakim approved this plan (question 520).

- A repo commits `tests/<target>.goals`, mikado-test's `--emit goals-json` output (a header line, then a JSON line per goal), next to `tests/<target>.findings`. Ludwig reads both from outside, as it reads `issues/`, in the same look: it follows no link, caps each file at 1 MiB, and runs nothing. It reads version 1, skips members and line types it doesn't know, and refuses another version.
- Fresh means only that the goals and the record agree: the goals header's `source` is the record's `source`. Otherwise the deck says why: no record, a record of another target, no source, or another run than the record. Whether either matches the code on disk is not told.
- An issue may name its goal with `goal: <full name>`; the deck marks the goal of the issue being done, and shows a name that no goal has as an unknown goal, never drops it.
- The deck's goals are derived at each look, never facts. The page renders what the hub folds: folded, "goals 5/9 done · on: <title>" and "not fresh: <why>"; unfolded, the open goals as a tree and the done ones as a count.
- The files are the repo's, so what the deck shows is bounded by itself, not by them: a goal is shown in full once and a subgoal named twice once; the tree stops at 16 levels, 300 goals or 64 KiB of text and says so; long texts and failing lists are cut short. A record of another target than its file's name, or of none, counts as no record: its goals are not fresh, and say why (mikado-test's ADR-026). And a `tests/` or `issues/` directory with too many files is refused.
- Considered and rejected: a session pushes the goals lines to Ludwig (progress, lost on a restart); Ludwig runs `cargo test` for them (runs a session's code outside its sandbox); Ludwig reimplements mikado-test's source fingerprint (a second definition that drifts).
- Deferred: `ludwig doing --goal`, checking freshness against the code on disk, the members of a workspace (`<crate>/tests/`), and linking goals to issue cards.

Done (sweep 2026-12-26): the approved design is built; what it deferred stays deferred.
