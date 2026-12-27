#!/bin/sh
# Writes the licences of the third-party crates that the programs carry: the server and
# command line, then the web client that is embedded in them, then the desktop window, then the core of the
# Android app. Needs cargo-about.
# Run: sh scripts/third-party-licenses.sh THIRD_PARTY_LICENSES.txt
set -eu

out="${1:?give the file to write, such as THIRD_PARTY_LICENSES.txt}"
top="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

if ! command -v cargo-about >/dev/null 2>&1; then
    echo "error: cargo-about is not installed. Run: cargo install cargo-about --locked --features cli" >&2
    exit 1
fi

cd "$top"
cargo about generate --config about.toml --manifest-path crates/cli/Cargo.toml --fail \
    --output-file "$tmp/cli.txt" about.hbs
cargo about generate --config about.toml --manifest-path crates/web/Cargo.toml --fail \
    --output-file "$tmp/web.txt" about.hbs
cargo about generate --config about.toml --manifest-path crates/desktop/Cargo.toml --fail \
    --output-file "$tmp/desktop.txt" about.hbs
cargo about generate --config about.toml --manifest-path crates/mobile/Cargo.toml --fail \
    --output-file "$tmp/mobile.txt" about.hbs

{
    echo "PART 1 OF 4: THE SERVER AND THE COMMAND LINE"
    echo
    cat "$tmp/cli.txt"
    echo
    echo "PART 2 OF 4: THE WEB CLIENT (compiled to WebAssembly and embedded in the program)"
    echo
    cat "$tmp/web.txt"
    echo
    echo "PART 3 OF 4: THE DESKTOP WINDOW"
    echo
    cat "$tmp/desktop.txt"
    echo
    echo "PART 4 OF 4: THE ANDROID APP (its core, the rest is in NOTICE)"
    echo
    cat "$tmp/mobile.txt"
} >"$out"
if [ ! -s "$out" ]; then
    echo "error: $out is empty." >&2
    exit 1
fi
echo "Wrote $out"
