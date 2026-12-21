# Templates for a repo that Ludwig manages

What a repo gets, and from where. Copied by hand for now; #4 (bootstrap a repo) turns it into a command that shows what is missing or has drifted.

| File | From | Then |
|---|---|---|
| `.claude/agents/*.md` | `.claude/agents/` in this repo | the same in every repo, never edited there |
| `issues/README.md` | `issues/README.md` in this repo | the same in every repo |
| `.claude/settings.json` | `.claude/settings.json` in this repo | add what the project needs |
| `CLAUDE.md` | `templates/CLAUDE.md` | fill in the `<…>` parts |
| `VISION.md` | nothing | drawn out of the operator through questions, never made up |
| `KICKOFF.md` | nothing | what the repo's first session needs to know |
| `devenv.nix`, `devenv.yaml`, `justfile`, `.gitignore` | written for the project | `just` has at least `check`, `test`, `lint` and `issues` |

`templates/repos.json` is not for a repo but for the operator: a copy in `~/.config/ludwig/` lists the repos that Ludwig starts sessions for.

- `dir`: the repo's main checkout. The repo is called what that directory is called. Its devenv shell must have `claude` and `ludwig`.
- `memory`: the most its session may use, in G or M; 8G if it isn't given.

The list is read when the daemon starts, so restart that after a change. An entry that Ludwig can't use is named on the page, and the others work. A session of a repo that is no longer listed goes on, and can be stopped on the page.

What is specific to a project goes in its own documents, never in the agents.
