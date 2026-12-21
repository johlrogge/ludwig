# List the recipes
default:
    @just --list

# Fast compile check of everything, tests included
check:
    cargo check --workspace --all-targets

# Run the tests
test *args:
    cargo test --workspace {{args}}

# Formatting and clippy; warnings are errors
lint:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings

# Format the code
fmt:
    cargo fmt --all

# List local issues; `just issues --all` includes done ones
issues *args:
    @cargo run --quiet -p ludwig -- issues {{args}}
