---
status: doing
roadmap: sandbox-flow
---

# Git that reaches a remote fails fast in a sandbox

moniker, 2026-12-24 (message 894): an `ssh git@github.com git-upload-pack` inside its sandbox hung for 2 hours, orphaned, until it was killed. It most likely came from `git flow feature start`, which can fetch from origin. A sandbox without an `ssh` entry has no key, so the ssh can only wait: for a host-key or passphrase prompt on the session's terminal, which nobody reads.

Done when a session's git and ssh that reach a remote fail at once with a clear error instead of waiting (for example `GIT_SSH_COMMAND` with `-o BatchMode=yes`, `GIT_TERMINAL_PROMPT=0` and no askpass in the unit's environment, for every repo, also those with `ssh` entries), the guide says that sessions never fetch or push and that git flow runs with its fetch flags off (`gitflow.{feature,release,hotfix}.{start,finish}.fetch=false`), and `just probe-sandbox` shows a remote git call failing within seconds.
