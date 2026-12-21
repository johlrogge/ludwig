{ pkgs, inputs, ... }:

{
  # Claude Code as a plain package. No claude.code.enable: CLAUDE.md, agents,
  # skills and settings live as ordinary files in the repo (BRAINSTORM.md, decision 4).
  packages = [
    inputs.claude-code-nix.packages.${pkgs.stdenv.hostPlatform.system}.default
    pkgs.socat # Claude Code sandboxing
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

  # The stable channel comes from rust-overlay: hicli 0.9 needs Rust 1.99.
  # Components are listed to leave out rust-analyzer, which devenv adds by default.
  languages.rust = {
    enable = true;
    channel = "stable";
    components = [ "rustc" "cargo" "clippy" "rustfmt" ];
  };
}
