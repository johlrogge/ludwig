---
status: done
needs: [41]
---

# Infra work runs as errands

Joakim, answer 940: "I won't run tofu every deploy and every debug… have ludwig study bws, I think it needs to be used as intended". Slice 1 OK'd in question 944 ("Yes, build slice 1"). First user: presemble, whose plan and apply run `just` and `tofu` with OpenStack credentials from a bws project.

## Design (architect, 2026-12-24; OK'd by Joakim, question 944)

A `commands` entry in `repos.json` (#41) gets optional fields, parsed in `repos::command` so that a bad entry can't be represented: an entry that Ludwig can't use is named on the page, and the others work.

- `checkout: {"branch": "develop", "paths": ["justfile", "infra"]}`: Ludwig exports exactly those paths of that branch's tip from the repo's `.git` into the box's working directory, read-only, never from the working tree. A `Checkouts` seam (`components/checkouts`): `tree(branch, paths) -> TreeId`, `export(tree)`, `diff(from, to)`, with an in-memory twin.
- `secrets: {"project": "<bws project id>"}`, as an alternative to `secret` and `env`: every key of the project becomes a variable, by its name as it is, as `bws run` does. A key that is no variable, or a reserved one (`PATH`, `HOME`, `LANG`, `BASH_ENV`, `ENV`, `LD_…`), refuses the run with a clear error. `Secrets::project(id)` runs `bws secret list` outside the box with the repo's token; an in-memory twin.
- `state: true` (first `"infra/openstack/.state"`, a path in the export; changed in answer 951): the repo's state directory, `~/.local/share/ludwig/state/<repo>/` (mode 700), which no session sees, writable in the box at `$TOFU_STATE`.
- `tools: ["just", "tofu", "ssh", "scp", "tar"]`: each found as `program` is (it must lead into `/nix/store` or `/usr`, never a repo's directory); their directories make the box's `PATH`. Ludwig's `devenv.nix` has `opentofu`.
- Output is withheld if it holds any injected secret's value.
- Approval binds to the git tree of `paths`: a run waits for the operator if the command isn't standing, or if the tree differs from the last one he approved for that command; the page shows the diff since that tree (git's, cut in size, derived by the server). A standing command, such as a plan, runs freely while the tree is the approved one. The tree is part of the run's fact, and "last approved" is folded from the facts.

Ruled out: tokens in sandboxes; mounts of the working tree; ssh and binary files in errands (slice 2); a devops repo (#52).

Done when presemble's `infra-plan` runs from its session on the tree Joakim approved, an `infra-apply` waits for him each time, and `just probe-sandbox` shows that the session can't read the state, that the box has no token, that uncommitted edits and unlisted paths never reach the box, that a commit under the listed paths makes a standing command wait, and that output that prints a project secret is withheld.

Built 2026-12-25, with `just probe-sandbox` holding. One change to the design, from Joakim (answer 951): `state: true` mounts the repo's state directory, `~/.local/share/ludwig/state/<repo>/`, shared by its commands so that a plan sees what an apply left, writable outside the read-only export, and `$TOFU_STATE` names it in the box (a project key of that name refuses the run). After review: git reads `.git` in a box of its own, and a config that could fetch is refused; files must be text; the files of each tree are kept in `~/.local/share/ludwig/trees/`; a cut diff can't be approved; project keys may be lowercase (`TF_VAR_*`). Ludwig checks every object it reads from `.git` against its id, and makes the diff from those checked files, since a session can write `.git`. Its first use waits for Joakim to list presemble's commands and project in `repos.json` (`templates/README.md`).
