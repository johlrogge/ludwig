{ pkgs, inputs, ... }:

{
  # Claude Code as a plain package. No claude.code.enable: CLAUDE.md, agents,
  # skills and settings live as ordinary files in the repo (BRAINSTORM.md, decision 4).
  packages = [
    inputs.claude-code-nix.packages.${pkgs.stdenv.hostPlatform.system}.default
    pkgs.socat # Claude Code sandboxing
    pkgs.curl
    pkgs.git
    pkgs.gitflow
    pkgs.just
    pkgs.cmake # nng-sys builds the NNG C library
    pkgs.esbuild # TypeScript to JS for the web page, per file
    pkgs.deno # type check and tests for the web page
    pkgs.dtach # holds the terminal of a session that Ludwig starts
    pkgs.util-linux # its `script`, which keeps the last of its output for the page
    pkgs.bubblewrap # the sandbox of such a session
    pkgs.passt # its network
    pkgs.nftables # what closes that network to this computer's own services
    pkgs.openssh # the ssh agent of such a session, which holds a key it never reads
    pkgs.avahi # resolves the .local names of hosts that sessions reach by SSH
    pkgs.bws # Bitwarden Secrets Manager, where the secrets that sessions use come from
    pkgs.gh # read-only GitHub commands that sessions ask for with `ludwig run`
    pkgs.opentofu # infra errands, such as presemble's plan and apply, run it in their box
    pkgs.ast-grep # the newtype lint that `just lint` runs
    pkgs.jq # which counts its findings against the baseline
    pkgs.chromium # the headless browser that `just verify` renders the page in
  ];

  # `ludwig` always runs the current source. `ask` tells sessions to run `ludwig answer`.
  scripts.ludwig.exec = ''
    exec cargo run --quiet --manifest-path "$DEVENV_ROOT/Cargo.toml" -p ludwig -- "$@"
  '';

  # The daemon and its page, as a background process. `devenv down` stops it.
  processes.ludwig = {
    exec = "exec ludwig serve";
    ready.http.get = {
      host = "127.0.0.1";
      port = 5839;
      path = "/";
    };
  };

  # Entering the shell starts Ludwig. Agents enter it too, for every command and from
  # their own worktrees (where .git is a file), and must not start daemons.
  enterShell = ''
    # `devenv up` runs this hook too: LUDWIG_STARTING keeps it from starting itself.
    if [ -z "''${CLAUDECODE:-}''${LUDWIG_STARTING:-}" ] && [ -d "$DEVENV_ROOT/.git" ]; then
      # `devenv up` takes seconds even when there is nothing to start.
      if curl -sf --max-time 2 -o /dev/null http://127.0.0.1:5839/; then
        echo "Ludwig: http://127.0.0.1:5839/"
      elif LUDWIG_STARTING=1 devenv up -d ludwig; then
        echo "Ludwig is starting: http://127.0.0.1:5839/ (if it doesn't come up: devenv processes logs ludwig)"
      else
        echo "Ludwig did not start; see: devenv processes logs ludwig" >&2
      fi
    fi
  '';

  # The stable channel comes from rust-overlay: hicli 0.9 needs Rust 1.99.
  # Components are listed to leave out rust-analyzer, which devenv adds by default.
  languages.rust = {
    enable = true;
    channel = "stable";
    components = [ "rustc" "cargo" "clippy" "rustfmt" ];
  };
}
