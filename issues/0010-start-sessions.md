---
status: done
---

# Start sessions from Ludwig

Ludwig starts the Claude Code sessions it coordinates, instead of only seeing the ones Joakim started. Decided by Joakim on 2026-12-21.

Joakim added on 2026-12-21: Ludwig should also start the devenv shells, and the page should show which ones are running.

## Done when

- The page lists the repos Ludwig knows, and for each one whether its devenv is up, which processes run in it, which sessions, and how much memory they take together.
- A repo's devenv can be started and stopped from the page and from the CLI. Stopping it says what will be stopped first.
- A session can be started in a repo, inside that repo's devenv, from the page and from the CLI.
- The page shows it, and it can be stopped from there. A stopped session leaves no processes behind.
- A session that crashes, or never gets going, is shown as that.

## To settle in the plan

- What "started" means for a devenv: a shell is only an environment around a command, so there is nothing to keep running but its processes and the sessions in it.
- What Ludwig sees of shells that Joakim opened himself in a terminal.
- How Ludwig knows the repos: a list he keeps, or every repo under `~/projects` with a devenv.
- How it runs: without a terminal, or in one that Joakim can join.
- Who answers Claude Code's permission prompts when nobody watches the terminal.
- How many may run at once, given the memory they take.
- Identity, from Joakim on 2026-12-21: "maybe we can solve identity with ludwig spawning sub shells with a topic per subshell. The subshell can emit on the topic. Perhaps with some identity so that injection is not possible." So Ludwig hands each session it starts a secret, and the daemon accepts messages on that session's topic only with it. It has a limit: programs running as the same user can read each other's environment, so this stops mistakes and injected text posing as someone else, not a hostile program. A sandbox per session closes that, see #14 (isolate the sessions Ludwig starts), and with a socket per session no secret is needed.

## Plan

Slice 1 (start, see, join and stop) was approved by Joakim on 2026-12-21, and is done. Its loose ends are in #18.

In `docs/start-sessions.md`, in three slices: start, see, join and stop; then isolation (#14); then messages that start sessions.

Closed without doing (sweep 2026-12-26): start, join, stop, sandbox and restarts are built; starting a devenv from the page was never asked for again.
