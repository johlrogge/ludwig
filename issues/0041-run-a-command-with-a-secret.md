---
status: done
---

# Sessions run a command with a secret, never see it

Joakim, question 369, from #30's plan (`docs/secrets.md`, "Not in slice 1"): API tokens and passwords, such as a GitHub token that reads CI (#21), the beacon's password and the Bandcamp cookie. A session asks Ludwig to run one named command with one named secret; Ludwig fetches the secret with the repo's token (Bitwarden Secrets Manager, `~/.config/ludwig/tokens/<repo>`), runs the command outside the sandbox with the secret in its environment only (as `bws run` does), and gives the session the command's output, never the secret.

- `repos.json` names each command a repo may run, the secret it gets and the variable it goes in; nothing else runs.
- Each run is approved by Joakim on the page, unless `repos.json` marks that command standing.
- The output is scrubbed of the secret's value before the session sees it, and a run that fails says so.
- Runs are facts (who asked, which command, approved by whom, exit code); output stays in memory.

Done when a session runs a listed command that needs a secret, gets its output, and `just probe-sandbox` can't get the secret: not in the session's files, environment or the output, and not by naming a command that isn't listed or passing arguments the entry doesn't allow.

Needs a plan Joakim has OK'd before it is built.

## Design (architect, 2026-12-22; OK'd by Joakim, question 388)

- `ludwig run <name> [values]` through the repo's own door; only that repo's `commands` in `repos.json`.
- An entry: `program` (resolved on the daemon's PATH when the list is read; refused inside any repo or `read` dir), `args` of fixed strings and typed slots (`{"number": label}`, `{"choice": [..]}`; no free text, no value starting with `-`, one argv element each, no shell), `secret`, `env` (not PATH, HOME, LD_*, BASH_ENV, ENV), `standing` (default false), `timeout` (default 60 s, at most 600). No working dir.
- It runs in a box of its own (bubblewrap, own user namespace): read-only `/nix/store`, `/usr`, a few files of `/etc`; tmpfs home and cwd; no checkout, no `~/.config/gh`, no nix-daemon, runtime dir, D-Bus, ssh agent or door; internet only through pasta. Environment cleared, then PATH, HOME, LANG and the secret's variable, never in an argv. The secret is fetched per run and wiped.
- Output: stdout and stderr together, capped at 1 MiB; withheld whole if it holds the secret raw, base64 (standard, URL-safe, padded or not, every alignment), hex or percent-encoded. The args rule is the boundary; matching is a backstop.
- Approval: a run card from Ludwig with the exact argv, Run and Refuse, answerable only through the operator door; the argv is frozen when asked; an answer after 30 minutes is refused as expired. One run per repo at a time.
- Facts: `RunAsked{id, name, argv}`, `RunAnswered{id, run}`, `RunEnded{id, outcome}` (from a new source, Ludwig itself). Output is memory, dropped once fetched or after 10 minutes.
- Exit code: the command's own; 125 with `ludwig: <why>` for every failure on Ludwig's side.
- Owners: `repos` (Command, bind), `sandbox` (the box's arguments), a new `components/errand` (one run, behind an `Errands` trait with a memory twin), `hub` (the run fold), `bus`, `page`, the CLI. `just probe-sandbox` tries env-printing commands, extra or flag-like values, `--jq`, a repo-local program, approving through the session's door and answering late.
- Not in the first slice: free-text slots, `gh api`, working dirs, extra env, per-host network filters, several secrets per command, streaming.

Done 2026-12-22: merged into develop (319a860) after two security reviews; `just probe-sandbox` holds. Its first use waits for Joakim to list a command in `repos.json`.
