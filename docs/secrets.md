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
- When Ludwig starts that repo's session, the daemon fetches the key with the token, starts an ssh-agent of that session's own, loads the key into it from memory (never written to disk), and passes only the agent's socket into the sandbox (`SSH_AUTH_SOCK`). The agent ends with the session.
- The network filter lets that session open SSH only to the listed hosts. Ludwig resolves their `.local` names (the sandbox has no multicast) and writes them, with their host keys, into the session's `~/.ssh/config` and `known_hosts`.
- The Pi's `authorized_keys` limits the key to Joakim's network (`from=`). That is MDMA's work, on Joakim's OK.
- The page shows, on the repo's deck, which keys and hosts the session can use.

Not in slice 1:

- Production (`mdma-johlyroger`): later, as an action Ludwig runs for the session after Joakim says yes on the page each time; the session never holds a socket for it.
- The beacon's password: same way, later.
- API tokens: later, Ludwig brokering one named secret into one command.

Done when MDMA deploys to stage2 from its sandbox, the session can't read the key (not in its files, its environment, or the agent), can't reach port 22 on other hosts, and `just probe-sandbox` tries to get the key and fails.

## One organization, a project per repo

Joakim, question 163: MDMA has local SSH keys; presemble has cloud tokens and other SSH keys; different organizations, or one with different access rights?

In Secrets Manager the project is the boundary of access: a machine account gets read access to the projects named for it and sees nothing else in the organization. So one organization, with a project and a machine account per repo, separates repos as well as organizations would, without a second plan and bill. A repo's project holds all its kinds of secret, keys and cloud tokens alike; `repos.json` says how Ludwig uses each (an SSH key goes into the agent; a cloud token, later, into one command or a call Ludwig makes for the session). A secret that two repos need lives in a shared project that both machine accounts may read. A separate organization is worth it only where someone else owns the secrets, such as a client's.
