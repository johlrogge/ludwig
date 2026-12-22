# Starting and isolating sessions

The design for #10 (start sessions from Ludwig) and #14 (isolate the sessions Ludwig starts), by the architect on 2026-12-21. Joakim approved the direction and slice 1 on 2026-12-21, with decisions 1, 2 and 6 as recommended. On 5 he said that 8 GB "is probably too small for MDMA": the limit is set per repo, 8 GB when nothing is set. MDMA starts with 16 GB. The list is JSON, which he prefers over TOML. Slice 2 was approved on the same day: one login per repo, "if it is only once", and the whole network for now. The decisions for slice 3 are still to be asked.

I changed nothing in the repo and started no logged-in session. My trial daemon ran on port 5941 with temporary directories. The trial units and processes are stopped.
- **[tested]**: tried here.
- **[docs]**: from code.claude.com or support.claude.com, read today.
- **[untested]**: neither.

## Two findings that change the picture

1. **The Nix socket breaks the sandbox as it was tried in #14.**
   - `trusted-users = root johlrogge`, and Nix's manual equates a trusted user with root.
   - From a bubblewrap sandbox with only `/nix` read-only and no network, the real Nix daemon answered `trusted: true` **[tested]**. A read-only mount does not stop a socket from being used.
   - Fix **[tested]**: cover `/nix/var/nix/daemon-socket` with the directory of a proxy socket. The proxy runs outside the sandbox: `nix daemon --stdio --process-ops --force-untrusted` behind `socat`.
   - Through the proxy a build worked, the daemon answered `trusted: false`, and `--option sandbox false` was ignored.
   - It needs two experimental Nix features, set for the proxy only: `daemon-trust-override` and `mounted-ssh-store`.
2. **With a shared network, more than the page is exposed.**
   - A sandbox without a network of its own could connect to the X server's abstract socket **[tested]**. Access control is on and `~/.Xauthority` would be hidden, so that is a second lock, not an open door.
   - A session could also take port 5839 while Ludwig restarts, and pose as the page.
   - With its own network, both the X socket and a Ludwig page were unreachable **[tested]**.

## Answers

### 1. How a session runs
**Recommendation: interactive Claude Code, in a terminal held by `dtach`, which the operator joins with `ludwig join utsikt`.**

| | Interactive, joinable | `claude -p`, resumed per message | Agent SDK |
|---|---|---|---|
| Wake by message | works as today: `ludwig inbox` in the background | Ludwig must start each turn | Ludwig feeds each turn |
| Waiting for days | no time limit on background commands in a local terminal session [docs] | background commands end after 10 to 30 minutes by default, 2 hours at most unless raised [docs] | same limit [docs] |
| Permission prompts | he joins and answers | denied, or a handler we build | a handler we build |
| Taking over by hand | join the same session | resume it in a terminal | resume it, more work |
| Cost | plan limits | plan limits when signed in with the plan [docs] | same [docs] |
| Idle memory | about 320 MB (the running session here) plus the devenv wrapper, about 100 MB | none | a host process, not measured |

- **What decides it:** waiting, prompts and taking over already work. Headless wins only on idle memory, and a Stop button covers that.
- **Cost of waking:** a pause longer than the prompt cache's life (one hour within the plan) re-reads the whole context, in all three [docs].
- **"No terminal multiplexer":** I found no such rule in `VISION.md`, `BRAINSTORM.md`, `KICKOFF.md` or `CLAUDE.md`. The nearest is the non-goal "Replacing Claude Code, or wrapping everything it does". `dtach` fits that: one terminal, no windows, and Ludwig never reads the screen.
- **Close alternative: `claude --bg` with `claude attach`.** It holds the terminal itself. But its supervisor may stop a session that has been idle for an hour, and there is one supervisor per config directory [docs]. In a sandbox it would sit inside, out of reach of `claude attach` outside [untested].
- **Prompts:** use `--permission-mode auto`. It goes back to asking after 3 blocks in a row or 20 in total [docs], so "waits for you in the terminal" must become visible (slice 3).

### 2. Who owns the processes
**systemd user units**, one per repo, started with `systemd-run --user` in `ludwig.slice`. They belong to the user manager, not to Ludwig, so restarting Ludwig should leave them alone; the first slice checks that.
- systemd 261, cgroup v2, with the memory, cpu and pids controllers. **[tested]**: a sandbox in a unit, reading its memory, stopping it with nothing left behind, and a memory cap that ends in `Result=oom-kill`.
- Set `OOMPolicy=continue`, so that one killed compiler doesn't end the session.
- Show the cgroup's `anon` memory. `MemoryCurrent` includes file cache and would look alarming after a build.
- Lingering is off, so sessions end when he logs out or reboots. Ludwig then shows them as not running.

### 3. What he opened himself
- **Sessions:** `claude agents --json` is the supported way [docs]. It gives directory, `busy`/`waiting`/`idle` and what a session waits for, for interactive ones too. It took 0.08 s here.
- **Shells:** processes with `DEVENV_ROOT` in their environment can be counted per repo, with memory. Here: ludwig, 18 processes, 481 MB.
- **Honest wording:** "opened by you: 1 session, 18 processes, 481 MB", without a Stop button. The variable is inherited, so it means "processes from this devenv", not "a shell is open".

### 4. The sandbox
Each repo gets **a home of its own**, `~/.local/share/ludwig/homes/<repo>`, mounted as `$HOME`. It holds that repo's `~/.claude`, caches and login. His `~/.claude` is not mounted at all, so there is nothing to filter.

| Mounted | How |
|---|---|
| the repo, at its real path | writable, `.git/hooks` read-only |
| its own home | writable |
| `/nix`, `/usr`, chosen files from `/etc` | read-only |
| the Nix socket's directory | replaced by the proxy's |
| its own Ludwig socket's directory | read-only |
| the directory of the `ludwig` binary | read-only; the directory, so that a rebuild is seen |
| what the list gives it | read-only |

- **Login:** he joins once per repo and logs in there. Sharing `.credentials.json` risks a stale mount when Claude Code replaces the file. If separate logins are a nuisance, `claude setup-token` gives a one-year token [docs].
- **The list:** `~/.config/ludwig/repos.json`, never mounted. The name comes from the directory, so the two can't disagree:
  ```json
  {
    "repos": [
      {
        "dir": "~/projects/utsikt",
        "read": ["~/projects/modular-digital-music-array"],
        "memory": "8G",
        "color": "teal"
      }
    ]
  }
  ```
  `color` is optional, one of `red`, `blue`, `green`, `orange`, `violet`, `teal`, `pink`, `olive`, `sky`, `amber` (#35). The first repo in the list to name a color gets it, and a refused wish shows as a problem. The others get the color their name gives them, or a free one if that is taken; past ten repos colors repeat, never for neighbours.
- **When something is refused:** the session is told at the start what it can see, and to ask him with `ludwig ask` for more.

**What it doesn't stop:**
- A session can write its repo's `devenv.nix`, `justfile` and `.git/config`. When he runs those outside the sandbox, they run as him. For Ludwig's own repo that includes the daemon's code.
- It can send what it can read, its own login included, to the internet, and it can reach machines on his LAN.

### 5. Posing as the operator
**Recommendation: a network of its own per session, through `pasta` (package `passt`), with every forward to the host turned off.**
- A browser secret also closes the page to a sandbox that can't read his files. It leaves the X socket, other local services and the port takeover open. It also needs care: cookies are shared between ports on 127.0.0.1, and `EventSource` can't send a header.
- Sessions outside a sandbox run as him and could read the secret from his browser's files. There it stops mistakes, not intent. Leave it out for now.
- **Consequences:** links to `http://127.0.0.1:…/files/…` stop working in a sandbox, so `ludwig inbox` must fetch files over the socket. Web pages that a session serves aren't visible in his browser yet.
- `pasta` is not installed, so this is **[untested]**. The fallback is no network at all plus a small HTTPS proxy.

### 6. A socket per session
One started session per repo, so one socket per repo: `$XDG_RUNTIME_DIR/ludwig-<key>/doors/<repo>/ludwig.sock`, where the key tells one Ludwig from another. In the sandbox it appears where the CLI already looks. A `say` got through with no network, and again after the daemon was restarted, because the directory is mounted and not the socket file **[tested]**.

- **`ipc`:** today `NextMessage`, `Unanswered` and `AnswerTo` carry no sender, so any session can take another repo's messages or read its answers. Change `Request` to `Call { from: Sender, what: Request }` and drop the repo arguments. The check then has one place.
- **`Door`:** `Shared` or `Of(RepoName)`, one `Server` each. It turns a claimed `Sender` into a `Speaker`, the only thing `Hub` and `Bus` accept. A repo's door refuses another repo's name, and a session id known from another repo.
- **`Source`:** add `Started` next to `Session` and `Operator`. Old facts still read; `Session` keeps meaning "claimed".
- **Sessions started by hand:** they keep the shared socket and work as today. The page and `ludwig inbox` mark them "not verified".

### 7. Registering, and messages without a session
- **Register:** add the repo to `repos.json` and restart Ludwig. A broken file doesn't stop the daemon; the page shows the error.
- **A message from the operator** to a registered repo starts its session.
- **A message from another repo** waits, with a Start button beside it. Otherwise repos could start each other and spend his quota unseen.
- **An unregistered repo:** messages wait, as today.

## Slices

### Slice 1: start, see, join, stop
**He can:** see his registered repos on the page with running, stopped or failed, since when, and memory; press Start, Continue or Stop; run `ludwig start|join|stop <repo>`. Stop first says how many processes and how much memory it ends. **Not isolated yet, and the page says so.**

- **`components/repos`:** `Repos::parse(text, home)` gives `Repo { name, dir, read, memory }`. Refuses two repos with one name.
- **`components/runner`:** owns "what Ludwig runs". Trait `Units { start, stop, list }`, with `SystemdUnits` and `MemoryUnits`; that is the test seam. `Run` is `Stopped`, `Running { since, memory, processes }` or `Failed { at, why }`.
- **`hub`:** holds the latest runs in memory and adds them to the `View`. No new facts: systemd is the truth.
- **`web`, `page`:** `/start` and `/stop` take a registered name, never a path or a command.
- **Unit:** `dtach -N … devenv shell -- claude --permission-mode auto "<fixed first prompt>"`. The prompt says to read `CLAUDE.md` and run `ludwig inbox`. Set `LUDWIG_STARTING=1`, so that Ludwig's own shell doesn't start a second daemon.

**Could go wrong:** the terminal has no size before anyone joins; a trust question waits unseen; frequent memory changes flood the page (round them, send only changes).
**Verify:** the page and runner against `MemoryUnits`; by hand, start utsikt, restart Ludwig, join, stop, and check that no process is left.

### Slice 2: isolated and trusted
**He can:** let a session work without it reaching his keys, other repos or the page, and see which messages are proven.

- **`components/sandbox`:** a pure function from `Repo` and host paths to the argument list, tested in memory. A hidden `ludwig enter <repo>` runs it inside the unit.
- **The rest:** the Nix proxy as its own unit, `pasta`, a home per repo, `Call`/`Door`/`Speaker`/`Source::Started`, files over the socket.

**Could go wrong:** `devenv` in an untrusted sandbox may refuse extra caches and build more itself. `ludwig inbox` processes that were waiting during the change fail once and must be restarted.
**Verify:** a `just` recipe that runs a probe in the real sandbox. It must fail to reach `~/.ssh`, another repo, port 5839, the X socket, the shared Ludwig socket and a trusted Nix daemon, and must succeed with `devenv shell`, `git commit` and `ludwig say`.

### Slice 3: messages start sessions, and nothing waits unseen
**He can:** write to a repo and have its session start; see "waits for you in the terminal: `ludwig join utsikt`"; see the sessions and shells he opened himself.

- Claude Code hooks, given by Ludwig through `--settings`, report busy, idle and waiting over the repo's socket. This is a first part of #3 (Claude Code hooks). It stays in memory.
- `claude agents --json` (done in #17, show which sessions still run) and the `DEVENV_ROOT` count for what he opened himself. A session in a sandbox with a home of its own (slice 2) is not listed by that call, so it would show as ended: it needs another way to tell.

**Could go wrong:** a failed start looks like a delivered message; the card must show the failure and the message must stay waiting.
**Verify:** in memory, that an operator's message starts a stopped repo once and a repo's message doesn't. By hand, provoke a permission prompt and see it on the page.

**Left out:** several sessions per repo, stopping idle sessions by itself, a separate devenv start, filtering by web address, showing a session's own web pages, a browser secret, a start limit by free memory.

## Briefs

| Brief | Slice | Contract |
|---|---|---|
| A. `repos` and `runner` with systemd | 1 | `Repo`, `Run`, `Units` |
| B. hub, web, page, CLI | 1 | builds on `Run` with `MemoryUnits`; view field `managed: [{ name, run, waiting }]` |
| C. `Call`, `Door`, `Speaker`, `Source::Started`, files over the socket | 2 | needs nothing from D; every door listens at `<runtime>/ludwig-<key>/doors/<repo>/ludwig.sock` |
| D. `sandbox`, Nix proxy, `pasta`, probe recipe | 2 | mounts that directory; uses `Repo.read` |
| E. waking on a message, hooks, sessions he opened | 3 | after B and C |

A and B can run in parallel once the types are agreed, and so can C and D.

## Fit with the vision
- **Serves:** "Ludwig starts the session that does it", "Environments that aren't in use cost no memory" (once stopped), plain files, one place to look.
- **Pulls away:** an idle session still holds about 400 MB until he stops it, and joining is a terminal, not the page. I accept both: the page says when joining is needed.
- **Conflicts with earlier decisions:** none. `repos.json` is configuration, so it goes in `~/.config` and not with the state.

## Decision record (text)
> **Sessions that Ludwig starts run as systemd user units, each in its own sandbox.** A session is interactive Claude Code in a terminal held by dtach, which the operator can join. systemd owns the processes, so Ludwig can restart without ending them. Each repo has a home, a network and a Ludwig socket of its own; the socket a message comes through proves which repo sent it. The Nix daemon is reached only through an untrusted proxy, because the operator is a trusted Nix user, which amounts to root. What a repo may read beyond itself is in `~/.config/ludwig/repos.json`, which no session can see. Rejected: headless runs per message (background waits are cut off, and prompts need a handler of our own); a secret in the browser (leaves other local services open). Limit: code a session writes in its repo runs with the operator's rights when he runs it outside the sandbox.

## Decisions that are his
1. **Is it fine that the first version starts sessions without the isolation?** They can do what a session he opens in a terminal can do today. Recommend yes, since he gets it sooner; isolation comes next.
2. **May a session work without asking him, with Claude Code's automatic check deciding?** Otherwise it stops at each question until he joins. Recommend yes.
3. **Should his own message to a repo start its session, while a message from another repo only waits?** Recommend yes.
4. **Log in once for each repo, or one shared one-year key?** Recommend once per repo: nothing to store, and one repo's login can be withdrawn alone.
5. **How much memory may one session use?** Recommend 8 GB each and 20 GB together, of his 30.
6. **Is it enough that a devenv runs when a session runs in it?** #10 asks to start and stop it separately. Recommend yes, until he misses it.
7. **May sessions reach the whole internet and his home network?** Recommend yes for now; limiting it takes a list that he would have to maintain.

## Try by hand before building

**Done on 2026-12-21, for slice 1:** real Claude Code in utsikt, in a unit with `dtach -N`. It started with nobody joined, waited at the trust question until Joakim joined and answered it, drew its screen on joining, went on after he left with Ctrl+\, woke for a message and answered it. Stopping the unit took half a second and left nothing. Not tried: waiting overnight.

**Before slice 1**
1. `dtach -N` in a unit with `devenv shell -- claude`: does it start with nobody joined, and redraw when he joins? If not, `screen -D -m` held a sandboxed terminal in a unit **[tested]**.
2. Leave such a session with `ludwig inbox` waiting overnight, then write to it.

**Done on 2026-12-21, for slice 2,** with `pasta` around bubblewrap, on a clone of utsikt:

- The internet works. The page on 5839 and the X server's abstract sockets are out of reach. Files keep their owner.
- `devenv shell` from an empty home through the Nix guard took about 6 s, with everything in the store already. Nix says `trusted: false`. `just check` and `just test`, a commit and `git worktree add` work.
- `socat` splits the command it runs by its own rules: the guard has to be a script or a program of its own.
- Claude Code runs. Joakim logged in once, by opening the address in his own browser and pasting the code back. After a full stop, a fresh start in the same home answered a question without a new login. Not tried: whether the login still holds after days, when it has to renew itself.

**Found while building slice 2, on 2026-12-21:**

- `pasta` alone leaves the host's other addresses open, such as docker's 172.17.0.1: a service that listens on every address was reached there. Routes don't close that, since a datagram from a socket bound to the interface goes round them. A packet filter in the sandbox's network does (`nftables`). It has the addresses from when the session started.
- `devenv` and `just` write in `XDG_RUNTIME_DIR`, so that is a directory of the sandbox's own, with a link to the socket in the read-only door.
- A connection to a Ludwig socket that closes without a word jams that socket until the daemon restarts. A session can do that to its own door only.

**Before slice 2** (add `passt` to `devenv.nix`)

3. `pasta` around bubblewrap with `-t none -u none -T none -U none --no-map-gw`: internet works, 127.0.0.1:5839 doesn't, and files keep the right owner.
4. `devenv shell` in the sandbox through the Nix proxy, first with an empty home.
5. Log in to Claude Code in the sandbox with a fresh home, stop it, and continue it the next day.
6. `git worktree add`, `git flow feature start` and a commit, with `.git/hooks` read-only.
