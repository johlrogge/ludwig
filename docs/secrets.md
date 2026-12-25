# Secrets: use, never read

Joakim, 2026-12-22 (message 158): "let agents use secrets via the secrets manager and not via access to the secrets." First case: MDMA deploys to Pis over SSH.

## What MDMA needs (its answer to question 159)

1. Now: `admin@mdma-stage2.local`, key `mdma_pi`, through `just deploy-console` (scp, then ssh `sudo sv stop/start`), and read-only checks through its ssh MCP.
2. At release: `admin@mdma-johlyroger.local` (production). Only with Joakim's OK each time.
3. Rarely: the beacon, `root@welcome-to-mdma.local`, by password. Only when reprovisioning.
4. Not git: agents never push.

## What the research found

- Bitwarden Secrets Manager (`bws`) has no "use without reading": whoever holds the access token can read every secret its project holds, and `bws run` hands secrets to a command as environment variables, which that command can read. So the token must stay with Ludwig, outside the sandbox.
- Secrets Manager has no SSH key type and no SSH agent. Bitwarden's SSH agent is in the desktop app only: it needs an unlocked vault, its Linux prompts have open bugs, and "remember until lock" covers every program and host.
- An ssh-agent socket lets a process sign without ever seeing the key. Whoever has the socket can use the key on every host that accepts it, for as long as it is there.

## Plan

Slice 1, SSH for MDMA's stage Pi:

- One Bitwarden Secrets Manager project per repo, each with a machine account of its own that may only read that project (Joakim, question 161: "each repo should have its own token"). A token then opens only its own repo's secrets. Joakim puts each token in a file that only Ludwig's daemon reads, `~/.config/ludwig/tokens/<repo>` (mode 600), outside every sandbox: the session never holds its token either, since with it, it could read every secret of its project. Agents and the coordinator never open these files.
- Joakim's company plan (question 162) is Teams, as far as we know: 20 machine accounts, so one per repo fits.
- `repos.json` says what a repo may use, so Joakim decides each hole:
  `"ssh": {"key": "<secret id>", "hosts": ["admin@mdma-stage2.local"]}`
- A repo may have several keys, each for hosts of its own (Joakim, 2026-12-22: stage2 gets a key of its own, production keeps the old one): `"ssh"` is then a list of such objects. All keys go into the session's one agent. Ludwig finds each key's public half with `ssh-keygen -y`, through a pipe, outside the sandbox, and writes it into the session's `~/.ssh/ludwig-key-N.pub`; each host's block in `~/.ssh/config` names its key's file with `IdentitiesOnly yes`, so ssh offers a host only its own key. A host under two keys (whatever the case of its name) is refused when the list is read. Port 22 is open to the hosts of every key, and each key's hosts' lines come from its own `known_hosts`. The agent enforces the choice too: each key is loaded with destination constraints (`ssh-add -h user@host -H <that entry's known_hosts>`, the operator's file, never the session's copy), so the agent signs with it only for OpenSSH's `ssh` connected to one of its hosts, by their host keys, as the listed user. It offers no other host that key, refuses it with `-i`, by IP, through `-J` and for anything that isn't a bound ssh connection (`ssh-keygen -Y sign`, or an SSH library that doesn't send `session-bind@openssh.com`, such as most MCP servers). Two hosts with the same host key can't be told apart. Each key is still limited by where it is authorised.
- When Ludwig starts that repo's session, the daemon fetches the key with the token, starts an ssh-agent of that session's own, loads the key into it from memory (never written to disk; Ludwig wipes its own copies, as best it can: bws and ssh-add keep theirs in memory of their own), and passes only the agent's socket into the sandbox (`SSH_AUTH_SOCK`). The agent ends with the session.
- The agent runs as Joakim, outside the sandbox, so it loads no library that the session asks for (`ssh-add -s` or `-S`, the kind of hole of CVE-2023-38408): it starts with `-P` set to a pattern that matches no path.
- The network filter lets that session open port 22 only to the listed hosts. Ludwig resolves their `.local` names (the sandbox has no multicast) and writes them, with their host keys, into the session's `~/.ssh/config` and `known_hosts`.
- Port 22 is a speed bump, not the limit. From a listed host the session can go on wherever the key is accepted: `ssh -J`, `-W`, `-L` or `-A` through that host, or SSH on another port. What the key opens is the limit. So each repo's key is a key pair of its own, made for that repo and nothing else, and authorised only on the hosts that `repos.json` lists for it, with `restrict` in their `authorized_keys` (no forwarding of ports, agents or X, and no terminal unless `pty` is added back) and `from=` for Joakim's network. That is the repo's work (MDMA's for its Pis), on Joakim's OK.
- The page shows, on the repo's deck, which keys and hosts the session can use.

Not in slice 1:

- Production (`mdma-johlyroger`): later, as an action Ludwig runs for the session after Joakim says yes on the page each time; the session never holds a socket for it.
- The beacon's password: same way, later.
- API tokens: later, Ludwig brokering one named secret into one command.

Done when MDMA deploys to stage2 from its sandbox, the session can't read the key (not in its files, its environment, or the agent), can't reach port 22 on other hosts, and `just probe-sandbox` tries to get the key and fails.

## One organization, a project per repo

Joakim, question 163: MDMA has local SSH keys; presemble has cloud tokens and other SSH keys; different organizations, or one with different access rights?

In Secrets Manager the project is the boundary of access: a machine account gets read access to the projects named for it and sees nothing else in the organization. So one organization, with a project and a machine account per repo, separates repos as well as organizations would, without a second plan and bill. A repo's project holds all its kinds of secret, keys and cloud tokens alike; `repos.json` says how Ludwig uses each (an SSH key goes into the agent; a cloud token, later, into one command or a call Ludwig makes for the session). A secret that two repos need lives in a shared project that both machine accounts may read. A separate organization is worth it only where someone else owns the secrets, such as a client's.

## Infra work runs as errands

Joakim, answer 940: "I won't run tofu every deploy and every debug… have ludwig study bws, I think it needs to be used as intended". Slice 1 OK'd in question 944; built in #51.

Decided: infra work runs as errands, never in the session. An errand may run the repo's own code only from a commit's tree of listed paths, never the working tree. A standing errand runs freely only while that tree equals the last tree the operator approved for it; any change waits for his yes, with the diff. Secrets come from a bws project per environment and are injected by key name, as `bws run` does. The token stays in the daemon. Tofu state lives in Ludwig's data dir, outside every sandbox: the repo's state directory, mounted writable in the box with `$TOFU_STATE` naming it (Joakim, answer 951: "only $TOFU_STATE, ludwig will set it on run and it will use the same pattern for other deployments").

Ruled out: bws tokens in sandboxes (the sandbox reaches the internet; the token opens its whole project).

How it holds, as built:

- The session can write its repo's `.git`, so Ludwig trusts nothing there, and its git could be made to run programs (a partial clone's promisor remote fetches a missing object with `uploadpack`, `ext::` or a credential helper). So the daemon's git reads `.git` in a bubblewrap box of its own: `.git` read-only, no network, no home, an empty environment, `GIT_NO_LAZY_FETCH=1` and `protocol.allow=never`. A git that obeys hostile settings still reaches nothing. A `.git/config` with `extensions.partialClone`, a promisor remote, another `extensions.*` than `objectFormat`, an `include`, or a `repositoryformatversion` above 1 is refused. The operator's and the system's settings are left out, and the repo's that run programs, replace objects or read another repo's (`core.fsmonitor`, hooks, `diff.external`, attributes, `refs/replace`) are overridden; `.git/commondir` and `objects/info/alternates` are refused. Every file of a tree must hash to its id, and be text, so that the operator reads what runs; Ludwig works out the tree's id itself.
- The files of every tree are kept in `~/.local/share/ludwig/trees/<tree>`, the operator's alone; exports and diffs come from there, never from `.git` again, so gc or a rewritten history loses nothing approved. If the approved tree's files are gone after all, the page shows all of the new tree, and says why. A diff that is cut, or can't be made, can't be approved, only refused.
- The tree is in the run's fact (`RunAsked.tree`); the last approved tree of a command is the tree of its latest run that the operator said yes to. What runs is that tree, written out for the run and gone after it, never the branch's tip at the time it runs.
- A project's secrets are many, and short ones, such as a user name, would withhold most output: the project should hold only secrets.
