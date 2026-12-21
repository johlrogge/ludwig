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
    if [ -z "''${CLAUDECODE:-}" ] && [ -d "$DEVENV_ROOT/.git" ]; then
      # `devenv up` takes seconds even when there is nothing to start.
      curl -sf -o /dev/null http://127.0.0.1:5839/ || devenv up -d ludwig
      echo "Ludwig: http://127.0.0.1:5839/"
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
