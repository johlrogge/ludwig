web := "components/page/web"

# List the recipes
default:
    @just --list

# Fast compile check of everything, tests included
check:
    cargo check --workspace --all-targets
    cd {{web}} && deno check src tests

# Run the tests; arguments go to cargo test
test *args: test-web
    cargo test --workspace {{args}}

# Run the web page's tests
test-web:
    cd {{web}} && deno test --quiet

# Formatting and clippy; warnings are errors
lint:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    cd {{web}} && deno fmt --check && deno lint

# Format the code
fmt:
    cargo fmt --all
    cd {{web}} && deno fmt

# Run the daemon and its web page until Ctrl-C; `just serve --port N` for another port
serve *args:
    @cargo run --quiet -p ludwig -- serve {{args}}

# Try to break out of a session's sandbox; needs systemd, Nix and the internet
probe-sandbox:
    cargo build --quiet -p ludwig --bins --examples
    cargo run --quiet -p ludwig --example probe

# List local issues; `just issues --all` includes done ones
issues *args:
    @cargo run --quiet -p ludwig -- issues {{args}}
