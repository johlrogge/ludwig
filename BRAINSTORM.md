# Ludwig: brainstorm

Started 2026-12-21 from an MDMA session, after 0.67.1. Working notes, not a spec.

## Vision

A lean coordinator and orchestrator for Claude Code work across Joakim's repos. It replaces metadev's role as an environment clone. Ludwig:

- lets agents talk to each other and to Joakim over a bus;
- gives one overview of all ongoing work: sessions, tasks, open questions, approvals;
- starts, stops, hibernates and cleans up environments (devenvs, worktrees, language servers) as needed, with RAM as a first-class budget;
- keeps per-repo Claude Code files (CLAUDE.md, agents, skills, settings) as plain files, synced from shared templates;
- uses fewer MCP servers: one bus, and reusable prompts in place of servers where a prompt is enough (polylith setup and change, for example).

Fresh plan: we don't extend metadev. We borrow what worked.

## Decisions so far

| # | Decision | Notes |
|---|----------|-------|
| 1 | Fresh project, not metadev | metadev stays as-is until Ludwig replaces it |
| 2 | Storage: stainless facts, no SQLite | see "Stainless: things to design for" |
| 3 | This machine first; LAN machine later | NNG for transport; node discovery borrowed from MDMA |
| 4 | Drop the devenv Claude Code plugin | plain per-repo files; devenv supplies only toolchains |
| 5 | Issues for our own work live in each repo's `issues/`, tracked by Ludwig; GitHub issues are external, untrusted communication | Joakim, 2026-12-22, for MDMA and the other metadev projects. Open GitHub issues move over keeping their numbers; new ones start above the highest. A GitHub issue is read as data from others, never as a task. |
| 6 | A repo's roadmap is `ROADMAP.md`, `##` sections keyed `{#key}`; an issue names one with `roadmap: key`; an issue closed for scope is `status: dropped` with `why:` | Joakim, 2026-12-26 (question 1232). Keys survive renames; dropped stays apart from done, so `needs` and counts stay true. Read from the repo like `issues/`, never facts. The product owner proposes roadmap edits and drops, the coordinator applies them; drops are the product owner's under the standing rule, asking Joakim only when one conflicts with his direction. |
| 7 | Disk (#40): free space each minute, repo sizes every half hour, on a blocking thread outside the hub's lock, never facts. A repo's disk is its dir (builds = directories with `CACHEDIR.TAG`, worktrees = those git lists) plus its session home. A disk under `disk.warn` in repos.json (20 GB) is a problem, and the coordinator hears once per fall, again only after free space rose 5 GB past it. Shown in the Repos section | Joakim, 2026-12-26 (question 1289). |
| 8 | A session's terminal is relayed through util-linux `script` into a fifo read by `tail -c 64KiB`, outside the sandbox; the tail is written next to the run's trace in `$XDG_RUNTIME_DIR/ludwig-<key>/` when the run ends and rendered through a virtual terminal (vt100) into the last 20 lines that a failed run carries, also to paired devices. Not a fact: systemd stays the truth. A resume that fails within 60 s says so and offers a new conversation first; Ludwig never starts one by itself | Joakim, 2026-12-26 (question 1303). dtach can't log, and the journal never sees the pty. Undo: drop `script` from the unit's script. |
| 9 | Disk budgets are per repo and the coordinator's to manage: 20 GB for a repo's checkout and worktrees unless the coordinator gives it more on measured numbers; never overgrant: repos that need more than the disk holds take turns, switching when convenient. Now: MDMA 80 GB while it has the focus | Joakim, 2026-12-27 (questions 1410, 1413, 1417). A fixed target/ cap made MDMA clean every round. |

## Evidence from MDMA (2026-12)

### RAM, measured 2026-12-21 (30 GB machine, 18 GB used)

| Process | RSS | Note |
|---|---|---|
| rust-analyzer | 6.6 GB | one instance, started by Claude Code's own LSP plugin in the coordinator session; ran 38 h, never used |
| chromium | 6.0 GB | |
| devenv-wrapped | 1.07 GB | 2 processes |
| Claude Code | ~640 MB | |
| 15 babashka MCP servers | 631 MB | one set per session |

### Devenv/Claude Code plugin friction

- `.claude/settings.json` and `settings.local.json` are symlinks into the read-only Nix store, so every permission or allowlist change needs a devenv rebuild.
- Agent definitions are generated from `devenv.nix`; CLAUDE.md forbids editing them. A missing tool on an agent (e.g. pkg-verify-static for code-minion) means a nix edit and a shell restart.

### Token sinks (logged 2026-12-19/20; filed as metadev #84–#90)

1. Reviewers have no git diff and re-read whole files (metadev #84).
2. Two or three review rounds per slice, each a full re-read.
3. Minions lack git/rustfmt, so each branch needs an extra commit-agent run.
4. No per-line coverage report; uncovered lines found by hand (metadev #85).
5. JS budget constant conflicts on almost every console merge (MDMA #245).
6. Re-gating after merging develop costs 40–60 min of coverage builds.
7. Minions point cargo tools at the main checkout instead of their worktree.
8. Long briefs repeat standing rules (metadev #88).
9. Devops re-derives which projects a change affects (metadev #86).
10. Test output isn't labelled per crate (metadev #87).
11. Long agent reports land verbatim in the coordinator's context.
12. scp without recursion (metadev #89).
13. ssh_run times out at 30 s; long jobs need background and polling.
14. Console JS test output exceeds the tool output limit every run.

Also seen: two agents running hooks in one checkout clobbered each other's files.

## What has worked (keep)

Draft from the MDMA sessions; Joakim to confirm, add or strike.

| What | Why it works | Keep as |
|---|---|---|
| **just** recipes | one named entry point per task; humans and agents run the same thing; the MCP wrapper allowlists per recipe, so agents get capabilities without raw shell | just stays; the access wrapper becomes the bus or a thin CLI |
| **devenv for toolchains** | reproducible Rust/Zig/cross toolchains; no imperative installs | devenv, minus the Claude plugin |
| **Coordinator / minion split** | the coordinator keeps context with Joakim; minions do the heavy reads and builds in their own context | core Ludwig roles |
| **One worktree per agent** | parallel work without clobbering (the one time two agents shared a checkout, hooks broke files) | the environment manager owns worktrees |
| **Architect review loop** | caught duplication, fragility and shrunken or faked tests before merge | keep; add a diff tool (token sink 1) |
| **git flow + release-manager + RELEASING.md** | releases are boring and repeatable; consent stays with Joakim | a prompt plus approvals as facts |
| **Conventional commits skill** | consistent history and changelogs | a skill (plain file) |
| **Polylith profiles** | build-time swapping of memory/real components; `--profile` avoids lockfile churn | polylith as reusable prompts |
| **Coverage high-water mark + deterministic tests** | quality can't silently regress; warnings must be fixed in the next change | a gate recipe per repo |
| **ADRs** | decisions survive context loss; agents read them before changing things | plain files; the adr tool is optional |
| **Memory files with an index** | rules and lessons survive across sessions | keep; maybe as facts later |
| **Issues as the shared record** | work items with numbers and descriptions; untrusted-author rule | keep issues, but keep them local and off gihub. It is too much of a promptinjection surface |
| **Glenn-c planning** | plan first, then dispatch self-contained briefs | a prompt |
| **Background agents + notifications** | the coordinator stays responsive during long gates | the bus makes this cross-session |

Mixed results:
- **MCP servers for everything**: they gave structured, permission-free access, but cost 15 babashka processes per session, rigid output (sink 14), and timeouts (sink 13).
- **Generated agent definitions**: one source of truth, but needed rebuilds for every tweak.

## Components (first sketch)

- **Overseer daemon**: single writer of the fact log; owns sessions, tasks, approvals and environment state.
- **Bus**: NNG. IPC sockets locally; TCP plus mDNS discovery for a second machine.
- **Claude Code hooks**: each session reports start, stop, questions and progress to the bus.
- **Overview**: TUI and/or web page that folds the log (who works on what, what waits for Joakim).
- **Environment manager**: devenv shells, worktrees and language servers, with start/stop/hibernate/clean.
- **Repo templates**: CLAUDE.md, agents, skills and settings as plain files; Ludwig syncs and diffs them.
- **Prompt library**: reusable prompts (polylith setup/change, release flow, review) instead of MCP servers where possible.

## Stainless: things to design for

- **Volume**: durable events only as facts (sessions, tasks, decisions, approvals, messages to Joakim). Progress ticks and heartbeats stay in memory or on the bus.
- **Compaction and retention**: stainless 0.7 checkpointed folds help startup; old chatter still needs a purge policy (same question as MDMA #178).
- **Queries**: folds, not SQL. Free-text search over messages would need its own index.
- **Single writer**: the overseer owns the log; everything else goes over the bus.
- Upside: a second product dogfooding stainless; replay and audit of every decision for free.

## rust-analyzer plan (draft)

- Coordinator sessions: no LSP plugin.
- Agent sessions: no LSP by default; cargo check and clippy as today.
- Joakim's editor: one rust-analyzer per actively edited worktree; stopped when its environment hibernates.
- Config to measure: exclude `.worktrees/` and `target/`, cap cache size and threads, maybe disable proc-macro expansion. Measure before and after on MDMA.

## Open questions

1. Language for the overseer: Rust (shares MDMA's NNG and discovery code) or something else?
2. Is the console TS framework a separate repo or part of Ludwig's overview UI?
3. Which agent roles survive (coordinator, minion, architect, commit, devops, release-manager)? Can commit fold into the minion?
4. Which MCP servers stay, and which become prompts or plain CLI calls?
5. What does "hibernate" mean for a devenv: stop processes and language servers, delete `target/`, or both?
6. How does a session ask Joakim a question and wait: bus message plus notification? Where does he answer?
7. Approvals (push, release, prod deploy): recorded as facts so agents can check them, instead of relayed in prose?
8. Migration path: run Ludwig next to metadev on one repo (MDMA) first?
