---
status: open
roadmap: sandbox-flow
---

# A repo's stale git hooks are shown, for the operator to refresh

presemble asked (question 876, 2026-12-23): devenv's git-hooks install fails in the sandbox because `.git/hooks` is read-only, so when a repo's hook config changes, the installed `pre-commit` hook stays stale and devenv marks `enterShell` as dependency-failed.

`.git/hooks` stays read-only to sessions on purpose: a hook runs on the host whenever the operator commits, so a session that could write one would escape its sandbox. Nor may Ludwig install hooks on the host by running the repo's devenv there: that runs code the session wrote. Only the operator refreshes them, by entering the repo's `devenv shell` himself.

Done when the repo's card says when its installed hooks no longer match its hook config (for example `.pre-commit-config.yaml` newer than, or differing from, what `.git/hooks/pre-commit` points at), with the one command for the operator, and the sandbox notes and the guide say how a session asks for it. A failed hook install inside the sandbox is not reported as success.
