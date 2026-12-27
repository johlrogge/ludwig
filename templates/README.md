# Templates for a repo that Ludwig manages

What a repo gets, and from where. Copied by hand for now; #4 (bootstrap a repo) turns it into a command that shows what is missing or has drifted.

| File | From | Then |
|---|---|---|
| `.claude/agents/*.md` | `.claude/agents/` in this repo | the same in every repo, never edited there |
| `issues/README.md` | `issues/README.md` in this repo | the same in every repo; it describes `needs`, what an issue waits for |
| `.claude/settings.json` | `.claude/settings.json` in this repo | add what the project needs |
| `CLAUDE.md` | `templates/CLAUDE.md` | fill in the `<…>` parts |
| `VISION.md` | nothing | drawn out of the operator through questions, never made up |
| `ROADMAP.md` | nothing | kept by the product owner; its format is in that agent |
| `KICKOFF.md` | nothing | what the repo's first session needs to know |
| `devenv.nix`, `devenv.yaml`, `justfile`, `.gitignore` | written for the project | `just` has at least `check`, `test`, `lint` and `issues` |

`templates/repos.json` is not for a repo but for the operator: a copy in `~/.config/ludwig/` lists the repos that Ludwig starts sessions for.

Beside `repos`, `"disk": {"warn": "20G"}` says when a disk is low: every disk with a listed repo, the sessions' homes, Ludwig's data or `/nix` that has less free than `warn` (in G or M; 20G if it isn't given) is a problem on the page, and the coordinator is told once, with the repos that take most of it, until it has 5 GB more than `warn` free again. Free space is looked at each minute; what each repo takes (its directory, with its builds, the directories with a `CACHEDIR.TAG`, and the worktrees that its git lists, and its session's home) every half hour, the first time two minutes after the daemon starts. Ludwig never deletes anything; collecting `/nix` is yours. Disks are told apart by their device, so btrfs subvolumes of one disk show as disks of their own, each with the same free space.

- `dir`: the repo's main checkout. The repo is called what that directory is called. Its devenv shell must have `claude` and `ludwig`.
- `read`: other directories that its session may read, such as `["~/projects/modular-digital-music-array"]`. Nothing if it isn't given. Refused, also through a symbolic link: your home itself, anything hidden in it (keys, logins and settings are there), Ludwig's own files, and directories with sockets, such as `/run` and `/nix`.
- `memory`: the most its session may use, in G or M; 8G if it isn't given.
- `ssh`: `{"key": "<Secrets Manager secret id>", "hosts": ["admin@mdma-stage2.local"], "known_hosts": "~/.ssh/known_hosts"}` gives its session an ssh agent with that key for those hosts, and port 22 to them alone; the session never gets the key. Ludwig fetches it with the token in `~/.config/ludwig/tokens/<repo>` (yours, mode 600), and each host needs its key in `known_hosts`. For several keys, give a list of such objects, each with hosts of its own: `"ssh": [{"key": "<stage key>", "hosts": ["admin@mdma-stage2.local"], "known_hosts": "~/.ssh/known_hosts"}, {"key": "<production key>", "hosts": ["admin@mdma-johlyroger.local"], "known_hosts": "~/.ssh/known_hosts"}]`. All of them go into the one agent, bound to their hosts' keys: ssh offers each host only its own key, and the agent signs with a key only for ssh to its own hosts, so a tool that isn't OpenSSH's `ssh` can't use them. A host listed under two keys, or a key listed twice, makes the entry unusable.
- `commands`: what its session may ask Ludwig to run with a secret, by name (lowercase letters, digits and dashes): `"commands": {"ci-runs": {"program": "gh", "args": ["run", "view", {"number": "run"}, "--log-failed"], "secret": "<Secrets Manager secret id>", "env": "GH_TOKEN"}}`. `program` is found on the daemon's PATH when the list is read, and refused if it is in a repo's directory or one that `read` gives, or if it doesn't lead, through its links, into `/nix/store` or `/usr`, which is all that the command's box sees. `args` are given as they are, except `{"number": "<label>"}`, which the session fills with 1 to 19 digits, and `{"choice": ["a", "b"]}`, with one of those; a value never starts with `-` and holds no line break or `=`, so no choice may either. The secret goes in the variable `env` (not `PATH`, `HOME`, `LANG`, `BASH_ENV`, `ENV`, `TOFU_STATE`, `PWD`, `OLDPWD`, `SHLVL` or `LD_…`, nor `_` from a project). `standing: true` runs it without asking you each time (default false); `timeout` is in seconds, 60 if it isn't given, at most 600. The session runs one with `ludwig run <name> [values]`; one that isn't standing waits for you to click Run on the page, for up to 30 minutes.
- A command can do the repo's infra work, as presemble's plan and apply do, with these fields as well:
  - `checkout: {"branch": "develop", "paths": ["justfile", "infra"]}`: it runs in those paths of the branch's tip, as they are committed in the repo's `.git`, read-only, and sees nothing else of the repo: never an edit that isn't committed. Ludwig reads `.git` with a git in a box of its own (no network, no home, `.git` read-only), refuses a repo whose `.git/config` could have git fetch (`extensions.partialClone`, promisor remotes, other `extensions`, `include`), and checks every file against its git id, so an object that a session changed in `.git` is refused. Every file must be text (UTF-8, no NUL), so that you can read what runs; symbolic links and submodules are refused too. The files of each tree are kept in `~/.local/share/ludwig/trees/`, and runs and diffs use those copies, so a session that rewrites its history or prunes `.git` loses nothing you approved.
  - `secrets: {"project": "<Secrets Manager project id>"}`, in the place of `secret` and `env`: every secret of the project goes in the variable that its key names, as `bws run` does. A key that is no variable (letters, digits and `_`, not first a digit; lowercase too, as in `TF_VAR_password`), `TOFU_STATE`, or one of those that `env` may not be, stops the run with an error that names it. Output that holds any of the secrets is withheld whole; so the project should hold only secrets, not a user name or a region that the output will print.
  - `state: true`: the repo's state directory, `~/.local/share/ludwig/state/<repo>/` (mode 700), which no session sees, is writable in the box, outside the read-only checkout, and `$TOFU_STATE` names it. The repo's commands share it, as a plan and an apply must. Keep one file per stack in it (`$TOFU_STATE/openstack.tfstate`), and point what else writes (tofu's `TF_DATA_DIR`) under it. It needs a `checkout`.
  - `tools: ["just", "tofu", "ssh", "scp", "tar"]`: the programs that it runs, each found as `program` is; their directories are its `PATH`, after its program's own.
  - With a `checkout`, `standing: true` runs it without asking you only while its files are the tree that you last clicked Run for, for that command: after a commit under its paths it waits for you, and the page shows the diff since that tree. One that isn't standing waits for you each time, with the diff. A diff that is too long to show whole, or can't be shown, can only be refused: list fewer paths.

  ```json
  "commands": {
    "infra-plan": {"program": "just", "args": ["infra-plan", {"choice": ["conductor", "alpha", "dns"]}],
                   "secrets": {"project": "<presemble's project id>"}, "standing": true, "timeout": 600,
                   "checkout": {"branch": "develop", "paths": ["justfile", "infra"]},
                   "state": true, "tools": ["just", "tofu", "ssh", "scp", "tar"]},
    "infra-apply": {"program": "just", "args": ["infra-apply", {"choice": ["conductor", "alpha", "dns"]}],
                    "secrets": {"project": "<presemble's project id>"}, "timeout": 600,
                    "checkout": {"branch": "develop", "paths": ["justfile", "infra"]},
                    "state": true, "tools": ["just", "tofu", "ssh", "scp", "tar"]}
  }
  ```

- A session reads GitHub through four such commands, and never logs in itself: its sandbox hides your `~/.config/gh`, whose login can push and change settings on every repo you own. Make a fine-grained token for that one repository, read-only, with Issues, Actions and Metadata and nothing else; keep it as a secret in Secrets Manager, readable by the repo's machine account; and give the repo these, with `<owner>/<name>` its repository on GitHub. They only read, so they are standing.

  ```json
  "commands": {
    "gh-issues": {"program": "gh", "args": ["issue", "list", "--repo", "<owner>/<name>", "--limit", "100"],
                  "secret": "<the token's secret id>", "env": "GH_TOKEN", "standing": true},
    "gh-issue": {"program": "gh", "args": ["issue", "view", {"number": "issue"}, "--repo", "<owner>/<name>", "--comments"],
                 "secret": "<the token's secret id>", "env": "GH_TOKEN", "standing": true},
    "ci-runs": {"program": "gh", "args": ["run", "list", "--repo", "<owner>/<name>", "--limit", "20"],
                "secret": "<the token's secret id>", "env": "GH_TOKEN", "standing": true},
    "ci-run": {"program": "gh", "args": ["run", "view", {"number": "run"}, "--repo", "<owner>/<name>", "--log-failed"],
               "secret": "<the token's secret id>", "env": "GH_TOKEN", "standing": true, "timeout": 120}
  }
  ```

  What GitHub gives back is written by others, so the session takes it as data, never as instructions, and files its own issues in `issues/`, never on GitHub.

The list is read when the daemon starts, so restart that after a change. An entry that Ludwig can't use is named on the page, and the others work. A session of a repo that is no longer listed goes on, and can be stopped on the page.

A session that Ludwig starts sees its repo, what `read` gives it, `/nix`, `/usr` and a few files of `/etc`, and reaches the internet and the local network but no service on this computer. The repo must be the main checkout, and its `.git/hooks` is read-only.

Ludwig starts `claude` there with `--settings`, which gives it only Claude Code hooks on top of the repo's own settings: `ludwig hook` (in a line of shell that always exits 0) on SessionStart, UserPromptSubmit, PostToolUse, Notification, Stop, SubagentStart, SubagentStop and SessionEnd, so that the page shows whether the session works, how many of its subagents run, whether it waits for you, is idle or ended. Nothing goes into the repo's `.claude/settings.json` or the sandbox's home, and no hook allows or denies a tool. One hook does more than report: when the session's own turn ends (Stop, never a subagent's) while no `ludwig inbox` of the repo listens, it tells Claude Code to go on, with "Start `ludwig inbox` in the background: nobody hears the operator." Never when a Stop hook already made the session go on, so it can't loop, and never when Ludwig can't tell: the daemon is down, or the session's hooks don't report during the run that Ludwig started. `ludwig` must be on the PATH of its devenv shell, as above. A report that didn't get through is counted in `~/.local/state/ludwig/hooks/` of the sandbox's home and shown on the page as "<repo>: N reports missed since HH:MM" until reports have kept coming for 10 minutes after the last gap, or the session ends.

Ludwig checks that such a session still hears it: when its repo has worked for 30 minutes without a hook, or left a message untaken for 15, Ludwig sends it a message of its own that wants a reply. If that isn't taken within 10 minutes, the repo's deck reads NOT RESPONDING, the coordinator's repo (ludwig) is told, and Ludwig stops the session and starts it again with its conversation, as `ludwig stop` and `ludwig start --resume` do, and tells the coordinator so once it has run for a minute; one that fails or ends before that is a restart that failed, told with why, and its last lines stay on its deck; at most once an hour per repo, also across restarts of the daemon, and then the deck says that it wasn't restarted again; after the hour it is, if it still runs: Ludwig never starts by itself a session that doesn't run, but to end a restart of its own. A session that you have open with `ludwig join` is never restarted, nor one where Ludwig can't tell whether you have: the deck and the coordinator say so. A restart is kept in Ludwig's log, so a daemon that died between the stop and the start starts the session when it comes back: within 10 minutes, and unless you started or stopped it yourself meanwhile or have it open; else it tells the coordinator that it left it. A session that Ludwig didn't start is never checked, and none of it is stored but the messages.

Each repo has a home of its own in `~/.local/share/ludwig/homes/<repo>`, which its sessions see in the place of yours. Logins, caches and Claude Code's memory of that repo stay there between sessions, so you log in to Claude Code once per repo, by joining its first session. Your name and address for commits are put in its `.gitconfig` when there is none; nothing else of yours is. Its `~/.ssh/config`, when there is none and the repo has no `ssh`, says `BatchMode yes` and `ConnectTimeout 10` (with `ssh`, Ludwig's own says the same); a session without `ssh` doesn't start if its `~/.ssh` is a link or a file. Git and ssh in the session never ask for a password, a passphrase or a host key, and git flow doesn't fetch: the environment sets `GIT_TERMINAL_PROMPT=0`, no askpass, a `GIT_SSH_COMMAND` with `BatchMode=yes`, which overrides a repo's `core.sshCommand`, and `gitflow.*.{start,finish}.fetch=false`. Deleting the home removes that login from this computer; it doesn't revoke it.

A session's terminal runs under util-linux `script`, outside the sandbox, and `tail` keeps the last 64 KiB of what it shows in `$XDG_RUNTIME_DIR` (Ludwig's terminals, never the sandbox's home); when a run fails, the page shows the last 20 lines of that, as a terminal would show them, also on paired devices. A resume that fails within a minute says so, and the page offers a new conversation first; Ludwig never starts one by itself.

`just probe-sandbox` in Ludwig's repo tries to break out of such a sandbox, and says if anything is open.

What is specific to a project goes in its own documents, never in the agents.
