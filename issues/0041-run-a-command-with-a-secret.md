---
status: open
---

# Sessions run a command with a secret, never see it

Joakim, question 369, from #30's plan (`docs/secrets.md`, "Not in slice 1"): API tokens and passwords, such as a GitHub token that reads CI (#21), the beacon's password and the Bandcamp cookie. A session asks Ludwig to run one named command with one named secret; Ludwig fetches the secret with the repo's token (Bitwarden Secrets Manager, `~/.config/ludwig/tokens/<repo>`), runs the command outside the sandbox with the secret in its environment only (as `bws run` does), and gives the session the command's output, never the secret.

- `repos.json` names each command a repo may run, the secret it gets and the variable it goes in; nothing else runs.
- Each run is approved by Joakim on the page, unless `repos.json` marks that command standing.
- The output is scrubbed of the secret's value before the session sees it, and a run that fails says so.
- Runs are facts (who asked, which command, approved by whom, exit code); output stays in memory.

Done when a session runs a listed command that needs a secret, gets its output, and `just probe-sandbox` can't get the secret: not in the session's files, environment or the output, and not by naming a command that isn't listed or passing arguments the entry doesn't allow.

Needs a plan Joakim has OK'd before it is built.
