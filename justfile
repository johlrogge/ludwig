web := "components/page/web"
vendor := web / "src/vendor"

# marked, whose lexer the page uses: the version, the npm registry's `integrity` for its
# tarball, the files kept from it, and their sha256 as `vendor-marked` prints them.
marked_version := "18.4.4"
marked_integrity := "sha512-ckL5Z3LCJOwBqkBvc8CyXeLTQEuudO3UPs7aqAt//ffRQX8vsX/T5aIHmyl4ppMXUwQbZCRzGCQVtlYRgPbGkA=="
marked_files := "lib/marked.esm.js lib/marked.d.ts LICENSE"
marked_sha256 := """
a11b69ef5879d859679ce390dad18a481e57bbb34095d6b4634781add058fad9  marked.esm.js
f998790e0fa689837c2efc2ded1ffd1be29340caf29dc750611c5622efbdd030  marked.d.ts
8e3a3f82f59a60958f56ca08f445647c32a4733dc7ca6c2c46f6eb898471ab9c  LICENSE
"""

# List the recipes
default:
    @just --list

# Fast compile check of everything, tests included
check: vendored
    cargo check --workspace --all-targets
    cd {{web}} && deno check src tests verify

# Run the tests; arguments go to cargo test
test *args: test-web test-newtypes
    cargo test --workspace {{args}}

# Run the web page's tests
test-web:
    cd {{web}} && deno test --quiet --allow-read=src

# Render the page from the sample in a headless browser, at a narrow and a wide width;
# fails on an element out of its column or a page that scrolls sideways. Screenshots go
# to target/verify.
verify:
    #!/usr/bin/env bash
    set -euo pipefail
    out=target/verify
    mkdir -p "$out"
    out=$(realpath "$out")
    cd {{web}}
    # Deno won't spawn a program with an LD_* variable set; devenv's LD_FOR_BUILD names a
    # linker, which neither esbuild nor chromium uses.
    env -u LD_FOR_BUILD deno run --quiet --allow-run=chromium,esbuild \
        --allow-read=.,"$out" --allow-write="$out" --allow-net=127.0.0.1 \
        verify/verify.ts "$out"

# Formatting, clippy and the newtype ratchet; warnings are errors
lint:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    cd {{web}} && deno fmt --check && deno lint
    lints/newtypes.sh check

# Lower lints/newtypes.baseline to the counts now; `--moved` when code moved files
newtypes-baseline *args:
    lints/newtypes.sh baseline {{args}}

# The newtype ratchet's own tests, on fixtures in a temporary directory
test-newtypes:
    lints/newtypes_test.sh

# Format the code
fmt:
    cargo fmt --all
    cd {{web}} && deno fmt

# Run the daemon and its web page until Ctrl-C; `just serve --port N` for another port
serve *args:
    @cargo run --quiet -p ludwig -- serve {{args}}

# Try to break out of a session's sandbox, and of a command's box; needs systemd, Nix and
# the internet
probe-sandbox:
    cargo test --quiet -p errand -- --ignored
    cargo build --quiet -p ludwig --bins --examples
    cargo run --quiet -p ludwig --example probe

# What a directory takes of its disk, as Ludwig measures a repo, and how long that took
disk dir:
    @cargo run --quiet --release -p disk --example tally -- {{quote(dir)}}

# List local issues; `just issues --all` includes done and dropped ones
issues *args:
    @cargo run --quiet -p ludwig -- issues {{args}}

# Whether the vendored files are byte for byte what `vendor-marked` downloaded
vendored:
    @cd {{vendor}} && printf %s {{quote(marked_sha256)}} | sha256sum --check --quiet --strict

# Download marked at the pinned version into the vendor directory; checks its integrity
vendor-marked:
    #!/usr/bin/env bash
    set -euo pipefail
    tmp=$(mktemp -d)
    trap 'rm -rf -- "$tmp"' EXIT
    tarball="$tmp/marked.tgz"
    curl -fsSL -o "$tarball" "https://registry.npmjs.org/marked/-/marked-{{marked_version}}.tgz"
    integrity={{quote(marked_integrity)}}
    want=$(base64 -d <<< "${integrity#sha512-}" | od -An -v -tx1 | tr -d ' \n')
    got=$(sha512sum "$tarball" | cut -d' ' -f1)
    [ "$got" = "$want" ] || { echo "vendor-marked: not the tarball that npm published" >&2; exit 1; }
    files=({{marked_files}})
    tar -xzf "$tarball" -C "$tmp" "${files[@]/#/package/}"
    mkdir -p {{quote(vendor)}}
    for f in "${files[@]}"; do cp -- "$tmp/package/$f" {{quote(vendor)}}/; done
    echo "vendor-marked: marked {{marked_version}} is in {{vendor}}. Pin this as marked_sha256:"
    cd {{quote(vendor)}} && sha256sum -- "${files[@]##*/}"
