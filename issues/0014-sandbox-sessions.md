---
status: doing
---

# Isolate the sessions Ludwig starts

From Joakim on 2026-12-21: "can we use bubblewrap or something to isolate nodes (so that nodes ludwig starts can't access resources outside its working directory or needed resources?" Part of how #10 (start sessions from Ludwig) starts them.

## Done when

- A session that Ludwig starts sees its own repo, the tools of its devenv and what else the repo is given, and nothing more: no other repos, no SSH keys, no other programs' processes.
- What a repo is given beyond that is a short list that Joakim can read and change, for example read access to MDMA for utsikt. A session can't extend it.
- A session can't pose as another session or as the operator.
- When something is refused, the session and Joakim can see what and why.

## Tried on 2026-12-21

bubblewrap 0.11.0 is installed, and works without root. In a sandbox with the Nix store read-only, only `~/projects/utsikt` writable and Ludwig's socket passed in, `devenv shell`, `just issues`, deno, git and `ludwig answer` worked, and `claude --version` ran. It did not see `~/.ssh` or other processes, and could not write to `/etc`.

A logged-in Claude Code session in the sandbox has not been tried.

## What to solve

- **Posing as the operator:** the network is shared, so a sandboxed session can still reach the page on 127.0.0.1:5839 and answer as Joakim. Either the session gets a network of its own with a filtered way out, or the page needs a secret that only his browser has.
- **Posing as another session:** each session gets a socket of its own in place of the shared one. The daemon then knows who speaks from the socket itself, with no secret to steal.
- **Claude Code's own files:** `~/.claude` holds the login, and also every project's transcripts and memory. A session needs the first and only its own share of the second.
- **The Nix daemon's socket:** needed to enter a devenv, and lets a session build and download packages.
- **Git:** worktrees inside the repo work. Pushing stays impossible, since the keys aren't there.
- **Memory:** a cgroup per session could also cap what it uses, and shows what it uses.

## Correction to the trial

The Nix daemon's socket was reachable in the trial, and Joakim is a trusted Nix user, which amounts to root. A sandbox with that socket isn't one. The design in `docs/start-sessions.md` puts an untrusted proxy in front of it, and gives each session a network of its own.
