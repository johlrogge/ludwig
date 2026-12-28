# Moving repos off metadev

Joakim, 2026-12-22 (message 330): move every repo off metadev, one at a time, after interviewing each; find the common pattern and keep each repo's differences. MDMA's decisions (its question 242) stand unless a repo shows a clear new need. "All these repos have been squeezed into a kind of one size fits all, and that is what we want to avoid."

Interviewed: mikado-test (331), hicli (332), moniker (333). MDMA is cutting over now and is the reference.

## What every repo gets

- **Tools from its own `devenv.nix`**: git, gitflow, just, `claude-code`, and the binaries the project really runs. No metadev import, no `METADEV_PROJECT`, no ctx input. `ludwig` needs no line: the sandbox puts Ludwig's build on the session's `PATH`.
- **No MCP servers.** Everything they did is a shell command; in a Ludwig sandbox the limits are the sandbox, the repo's denies and Joakim's yes, so "prefer MCP over Bash" goes, and so does "report gaps to metadev".
- **A plain, committed `.claude/settings.json`**: an allow-list of the project's own recipes and read-only git, a deny for `git push`. No `settings.local.json` from metadev, no PreToolUse "delegate to code-minion" hook, no allow for `git push` (hicli has one today).
- **Agents as plain files**: Ludwig's architect, minion, product-owner and reviewer, never edited in the repo; domain agents and skills as the repo's own files. Minions commit their own work: the commit agent goes (two of three repos wrote commits around it anyway). release-manager becomes `RELEASING.md` plus a prompt.
- **ADRs as plain `docs/adr/`**, written by hand; the adr MCP goes.
- **`CLAUDE.md` from Ludwig's template**, plus the project's own rules; metadev's workflow text and the agents it names but the repo never uses go.
- **Dropped everywhere**: the metadev, helix, toolsmith, brainstorm and devenv agents, `/init`, `/migrate`, mcp-test, ssh MCP (ssh comes from Ludwig's agent where a repo needs it), gh-* MCPs.

## What differs

- **MDMA**: Pis over ssh through Ludwig's per-host keys (stage2 its own key with `restrict`, production for debugging); releases through the console's Updates page; cargo-polylith, zig and cross-compiling in its own devenv; its devops and glenn-c agents.
- **mikado-test**: the roadmap is the test suite and `docs/roadmap.md` is generated; committed `tests/*.findings` carry a source fingerprint, so the last full run must come after the last edit, and a merge of develop needs a "record the findings for the merged source" commit; fixtures build nested workspaces and git repos, so `GIT_DIR` must never leak into them; releases to crates.io via `RELEASING.md`. Drops "ADRs only on develop in the main checkout". Has no `VISION.md`: its product-owner rules from roadmap prose alone.
- **hicli**: stable Rust only, pinned (1.99.0), because consumers pin hicli; `just ci` is fmt-check, clippy `-D warnings`, a `--no-default-features` check, tests and trybuild snapshots (`just ui-bless`); releases publish two crates in order, macros first; `tests/bpaf_contract.rs` pins bpaf's prose; no secrets, hardware or services. Wants to read its adopters (mdma-cli, ctx) and Rust CI on GitHub.
- **moniker**: a real polylith, so cargo-polylith (the binary) is essential and must come from its own devenv; cross-compiling with zig needs the devenv's `CARGO_TARGET_*_LINKER`, `CC`, `CXX` unset (else the binary bakes in nix glibc); wasm32 with wasm-pack and wasm-bindgen-cli for the web console; infra (OpenTofu, OpenStack, DNSimple) with secrets read from `~/.config/moniker` and ssh to moniker-alpha is Joakim's alone; a signing key generated once into `DEVENV_STATE`; manual verification (`bases/web/www/VERIFY.md`) is Joakim's; its pentest skill (adversarial review blind to its own threat model) stays. Lacks `just check/test/lint`, any CI, and a browser for `just moniker-web-test`.

## New needs, beyond MDMA's decisions

Joakim's answers (question 340):

- hicli reads no other repo: mdma-cli, ctx and moniker are its consumers, and it has studied them already.
- moniker gets a headless browser in its own `devenv.nix`, for its web tests.
- CI on GitHub for hicli and moniker waits on #21 (GitHub from a sandbox).
- mikado-test: `ludwig doing --issue N`; a `VISION.md` drawn out of Joakim.
- Every Rust repo (hicli, moniker, MDMA and later ones) plans with mikado-test and tests the plan with it, and Ludwig shows the goals being worked on. So mikado-test's own cut-over also writes down how another repo adopts it.

## Order

MDMA first (under way, the reference), then mikado-test (closest to the common pattern, active now), hicli, moniker (the most of its own). Each on a branch in its own repo by its own session, from this page and its own interview; merged after its own review; then Ludwig restarts its session so the new settings load, and the session checks that its `just` recipes work and `git push` is denied.
