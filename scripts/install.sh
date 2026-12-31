#!/bin/sh
# Installs the latest RustyCrew release into ~/.local/bin.
#
#   curl -fsSL https://raw.githubusercontent.com/TuroYT/rustycrew/main/scripts/install.sh | sh
#
# Options (after `sh -s --` when piped):
#   --version vX.Y.Z   install this release instead of the latest one
#   --force            install even if the same version is already there
#   --help             show this text
#
# Environment:
#   RUSTYCREW_INSTALL_DIR   where to put the program (default: ~/.local/bin)
#   RUSTYCREW_SKIP_ATTESTATION=1  do not ask GitHub who built the archive
#   RUSTYCREW_API_URL       where the latest release is looked up
#   RUSTYCREW_DOWNLOAD_URL  where the release files are downloaded from
# The last two exist for the tests, which use a local server.

set -eu

REPO="TuroYT/rustycrew"
API_URL="${RUSTYCREW_API_URL:-https://api.github.com/repos/$REPO/releases/latest}"
DOWNLOAD_URL="${RUSTYCREW_DOWNLOAD_URL:-https://github.com/$REPO/releases/download}"
RELEASES_PAGE="https://github.com/$REPO/releases"

die() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

say() {
    printf '%s\n' "$*"
}

usage() {
    cat <<'TEXT'
Installs the latest RustyCrew release into ~/.local/bin.

  --version vX.Y.Z   install this release instead of the latest one
  --force            install even if the same version is already there
  --help             show this text

Environment: RUSTYCREW_INSTALL_DIR chooses the folder.
With the GitHub CLI signed in, the archive also has to be one that GitHub built from the
source of this release. RUSTYCREW_SKIP_ATTESTATION=1 leaves that out.
TEXT
}

need() {
    command -v "$1" >/dev/null 2>&1 || die "'$1' is required and was not found in PATH. Install it and run this again."
}

# fetch URL FILE: saves the body and prints the HTTP status, 000 when nothing answered.
fetch() {
    if command -v curl >/dev/null 2>&1; then
        code=$(curl -sSL -o "$2" -w '%{http_code}' "$1" 2>/dev/null) || code=000
        printf '%s' "$code"
    else
        headers="$2.headers"
        if wget -q -S -O "$2" "$1" 2>"$headers"; then
            sed -n 's/^ *HTTP\/[0-9.]* \([0-9]*\).*/\1/p' "$headers" | tail -n 1
        else
            sed -n 's/^ *HTTP\/[0-9.]* \([0-9]*\).*/\1/p' "$headers" | tail -n 1 | grep . || printf '000'
        fi
    fi
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 "$1" | sed 's/^.*= //'
    else
        die "no tool to compute a SHA-256 was found. Install sha256sum, shasum or openssl."
    fi
}

target() {
    os=$(uname -s)
    arch=$(uname -m)
    case "$os" in
        Linux)
            if command -v ldd >/dev/null 2>&1 && ldd --version 2>&1 | grep -qi musl; then
                die "this Linux uses musl, and the releases are built for glibc. Build from source, see $RELEASES_PAGE."
            fi
            suffix="unknown-linux-gnu"
            ;;
        Darwin) suffix="apple-darwin" ;;
        MINGW* | MSYS* | CYGWIN*) die "this script is for Linux and macOS. On Windows, run this in PowerShell: irm https://raw.githubusercontent.com/$REPO/main/scripts/install.ps1 | iex" ;;
        *) die "unsupported system '$os'. Releases exist for Linux, macOS and Windows, see $RELEASES_PAGE." ;;
    esac
    case "$arch" in
        x86_64 | amd64) cpu="x86_64" ;;
        aarch64 | arm64) cpu="aarch64" ;;
        *) die "unsupported processor '$arch'. Releases exist for x86_64 and aarch64, see $RELEASES_PAGE." ;;
    esac
    # Rosetta reports x86_64 for a shell started under translation.
    if [ "$os" = Darwin ] && [ "$cpu" = x86_64 ] &&
        [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then
        cpu="aarch64"
    fi
    case "$cpu-$suffix" in
        aarch64-apple-darwin | x86_64-apple-darwin | x86_64-unknown-linux-gnu | aarch64-unknown-linux-gnu) ;;
        *) die "no release is built for $cpu on $os, see $RELEASES_PAGE." ;;
    esac
    printf '%s-%s' "$cpu" "$suffix"
}

latest_tag() {
    status=$(fetch "$API_URL" "$work/latest.json")
    case "$status" in
        200) ;;
        404) die "there is no release yet. Build from source for now, see the README." ;;
        000) die "cannot reach $API_URL. Check your network, or pass --version vX.Y.Z." ;;
        403 | 429) die "GitHub refused the request (HTTP $status), probably a rate limit. Wait a while, or pass --version vX.Y.Z." ;;
        *) die "looking up the latest release failed (HTTP $status at $API_URL)." ;;
    esac
    tag=$(sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$work/latest.json" | head -n 1)
    [ -n "$tag" ] || die "the answer of $API_URL has no release tag."
    printf '%s' "$tag"
}

installed_version() {
    [ -x "$1" ] || return 0
    "$1" --version 2>/dev/null | sed -n '1s/^[^ ]* //p' || true
}

download() {
    status=$(fetch "$DOWNLOAD_URL/$tag/$1" "$work/$1")
    case "$status" in
        200) ;;
        404) die "release $tag has no file $1. It may not be built for this system, see $RELEASES_PAGE." ;;
        000) die "cannot reach $DOWNLOAD_URL. Check your network." ;;
        *) die "downloading $1 failed (HTTP $status)." ;;
    esac
}

# SHA256SUMS comes from the same place as the archive: who can change one can change both.
# The attestation says that GitHub built the archive from this tag. Asking for it takes a
# GitHub CLI that is signed in, which few have: without one the checksum has to do.
check_attestation() {
    [ "${RUSTYCREW_SKIP_ATTESTATION:-}" != 1 ] || return 0
    command -v gh >/dev/null 2>&1 || return 0
    if ! gh attestation verify --help 2>/dev/null </dev/null | grep -q -- '--source-ref'; then
        say "This GitHub CLI is too old to check who built the archive. Going on with its checksum."
        return 0
    fi
    if ! gh auth status --hostname github.com >/dev/null 2>&1 </dev/null; then
        say "The GitHub CLI is not signed in, so who built the archive is not checked. Going on with its checksum."
        return 0
    fi
    if ! gh attestation verify "$work/$1" --hostname github.com --repo "$REPO" \
        --signer-workflow "$REPO/.github/workflows/release.yml" \
        --source-ref "refs/tags/$tag" >"$work/gh.txt" 2>&1 </dev/null; then
        sed 's/^/  gh: /' "$work/gh.txt" >&2
        die "GitHub does not confirm that it built $1 from $tag. Nothing was installed. If only the connection to GitHub failed, run this again, or set RUSTYCREW_SKIP_ATTESTATION=1 to go by the checksum alone."
    fi
    say "GitHub confirms that it built this archive from $tag"
}

main() {
    version=""
    force=0
    while [ $# -gt 0 ]; do
        case "$1" in
            --version)
                [ $# -ge 2 ] || die "--version needs a value such as v0.1.0."
                version="$2"
                shift
                ;;
            --force) force=1 ;;
            -h | --help)
                usage
                exit 0
                ;;
            *) die "unknown option '$1'. Run with --help." ;;
        esac
        shift
    done

    if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
        die "'curl' or 'wget' is required and neither was found in PATH. Install one and run this again."
    fi
    need tar
    need gzip
    need uname
    need mktemp

    triple=$(target)
    home_dir="${HOME:-}"
    install_dir="${RUSTYCREW_INSTALL_DIR:-$home_dir/.local/bin}"
    [ -n "${RUSTYCREW_INSTALL_DIR:-}" ] || [ -n "$home_dir" ] || die "HOME is not set. Set RUSTYCREW_INSTALL_DIR to choose a folder."

    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    # A shell goes on after a handler that does not exit.
    trap 'exit 129' HUP
    trap 'exit 130' INT
    trap 'exit 143' TERM

    tag="${version:-$(latest_tag)}"
    case "$tag" in
        v[0-9]*) ;;
        [0-9]*) tag="v$tag" ;;
        *) die "'$tag' is not a release tag such as v0.1.0." ;;
    esac
    case "$tag" in
        *[!A-Za-z0-9._-]*) die "'$tag' is not a release tag such as v0.1.0." ;;
    esac

    current=$(installed_version "$install_dir/rustycrew")
    if [ "$current" = "${tag#v}" ] && [ "$force" = 0 ]; then
        say "RustyCrew $current is already installed in $install_dir. Nothing to do (use --force to install it again)."
        exit 0
    fi

    archive="rustycrew-$tag-$triple.tar.gz"
    say "Downloading RustyCrew $tag for $triple"
    download "$archive"
    download SHA256SUMS

    expected=$(awk -v name="$archive" '$2 == name || $2 == "*" name { print $1; exit }' "$work/SHA256SUMS")
    [ -n "$expected" ] || die "SHA256SUMS of $tag does not list $archive."
    actual=$(sha256_of "$work/$archive")
    if [ "$expected" != "$actual" ]; then
        die "checksum mismatch for $archive: expected $expected, got $actual. Nothing was installed."
    fi
    check_attestation "$archive"

    tar -xzf "$work/$archive" -C "$work" || die "cannot unpack $archive."
    program="$work/rustycrew-$tag-$triple/rustycrew"
    [ -f "$program" ] || die "$archive does not contain the rustycrew program."

    mkdir -p "$install_dir" || die "cannot create $install_dir."
    # Copy beside the target and rename, so a running server keeps its file.
    cp "$program" "$install_dir/.rustycrew.new" || die "cannot write in $install_dir."
    chmod 755 "$install_dir/.rustycrew.new"
    mv -f "$install_dir/.rustycrew.new" "$install_dir/rustycrew"

    say "Installed RustyCrew $tag in $install_dir/rustycrew"
    case ":${PATH:-}:" in
        *":$install_dir:"*) ;;
        *) say "$install_dir is not in your PATH. Add this to your shell profile: export PATH=\"$install_dir:\$PATH\"" ;;
    esac
    say "Run 'rustycrew' to start."
}

main "$@"
