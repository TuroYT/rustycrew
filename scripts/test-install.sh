#!/bin/sh
# Tests scripts/install.sh against a local fake release server, with a PATH that holds
# only the tools the script needs. Needs python3 for the server. Run: sh scripts/test-install.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)
install_sh="$here/install.sh"
root=$(mktemp -d)
server_pid=""
cleanup() {
    [ -z "$server_pid" ] || kill "$server_pid" 2>/dev/null || true
    rm -rf "$root"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

failures=0
pass() { printf 'ok   %s\n' "$1"; }
fail() {
    printf 'FAIL %s\n' "$1"
    failures=$((failures + 1))
}

# A PATH with only these tools. curl and wget are added per test.
tools="$root/tools"
mkdir -p "$tools"
for tool in sh uname mktemp tar gzip sed awk cut head tail grep sha256sum cat cp chmod mv mkdir rm cmp; do
    found=$(command -v "$tool") || {
        echo "the test needs '$tool'" >&2
        exit 2
    }
    ln -s "$found" "$tools/$tool"
done
with_tool() {
    found=$(command -v "$1") || return 1
    ln -sf "$found" "$tools/$1"
}
without_tool() { rm -f "$tools/$1"; }

# A fake release: one archive per target, holding a program that prints its version.
tag="v1.2.3"
build_release() {
    release="$root/site/dl/$tag"
    rm -rf "$root/site" "$root/stage"
    mkdir -p "$release" "$root/site/api"
    for triple in x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-apple-darwin aarch64-apple-darwin; do
        folder="rustycrew-$tag-$triple"
        mkdir -p "$root/stage/$folder"
        printf '#!/bin/sh\necho "rustycrew 1.2.3"\n' >"$root/stage/$folder/rustycrew"
        chmod 755 "$root/stage/$folder/rustycrew"
        (cd "$root/stage" && tar -czf "$release/$folder.tar.gz" "$folder")
    done
    (cd "$release" && sha256sum ./*.tar.gz | sed 's| \./| |' >SHA256SUMS)
    printf '{\n  "tag_name": "%s",\n  "draft": false\n}\n' "$tag" >"$root/site/api/latest"
}
build_release

port=$((20000 + $$ % 20000))
(cd "$root/site" && exec python3 -m http.server "$port" --bind 127.0.0.1 >/dev/null 2>&1) &
server_pid=$!
for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
    python3 -c "import socket,sys; socket.create_connection(('127.0.0.1', $port), 0.5)" 2>/dev/null && break
    sleep 0.25
done

base="http://127.0.0.1:$port"
dest="$root/home/.local/bin"

# run NAME: runs the script, with its output in $root/out and status in $status.
run() {
    status=0
    env -i PATH="$tools" HOME="$root/home" \
        RUSTYCREW_API_URL="${api:-$base/api/latest}" \
        RUSTYCREW_DOWNLOAD_URL="${dl:-$base/dl}" \
        "$tools/sh" "$install_sh" "$@" >"$root/out" 2>&1 || status=$?
}
expect() { # NAME STATUS TEXT
    if [ "$status" = "$2" ] && grep -qF -- "$3" "$root/out"; then
        pass "$1"
    else
        fail "$1 (status $status, wanted $2 and '$3')"
        sed 's/^/     /' "$root/out"
    fi
}
fresh() { rm -rf "${root:?}/home"; }

with_tool curl || true

fresh
api="$base/api/nothing" run
expect "no release yet" 1 "there is no release yet"
if [ ! -e "$dest/rustycrew" ]; then pass "nothing installed without a release"; else fail "installed without a release"; fi

api="http://127.0.0.1:1/latest" run
expect "server unreachable" 1 "cannot reach"
api=""

fresh
run
expect "installs the latest release" 0 "Installed RustyCrew v1.2.3"
if [ "$("$dest/rustycrew")" = "rustycrew 1.2.3" ] && [ -x "$dest/rustycrew" ]; then
    pass "the installed program runs"
else
    fail "the installed program does not run"
fi
if grep -qF "not in your PATH" "$root/out"; then pass "warns when the folder is not in PATH"; else fail "no PATH warning"; fi

run
expect "already newest" 0 "already installed"

run --force
expect "force installs again" 0 "Installed RustyCrew v1.2.3"

fresh
run --version 1.2.3
expect "a version without v" 0 "Installed RustyCrew v1.2.3"

run --version v9.9.9 --force
expect "an unknown version" 1 "has no file"

run --version "v1/../x"
expect "a malicious tag" 1 "is not a release tag"

run --version
expect "a missing value" 1 "--version needs a value"

run --fly
expect "an unknown option" 1 "unknown option"

run --help
expect "help" 0 "--version vX.Y.Z"

# A corrupted archive.
fresh
cp "$root/site/dl/$tag/rustycrew-$tag-x86_64-unknown-linux-gnu.tar.gz" "$root/good.tgz"
printf 'x' >>"$root/site/dl/$tag/rustycrew-$tag-x86_64-unknown-linux-gnu.tar.gz"
run
expect "checksum mismatch" 1 "checksum mismatch"
if [ ! -e "$dest/rustycrew" ]; then pass "nothing installed after a mismatch"; else fail "installed after a mismatch"; fi
cp "$root/good.tgz" "$root/site/dl/$tag/rustycrew-$tag-x86_64-unknown-linux-gnu.tar.gz"

# An archive missing from SHA256SUMS.
cp "$root/site/dl/$tag/SHA256SUMS" "$root/sums"
grep -v x86_64-unknown-linux "$root/sums" >"$root/site/dl/$tag/SHA256SUMS" || true
run
expect "archive missing from SHA256SUMS" 1 "does not list"
cp "$root/sums" "$root/site/dl/$tag/SHA256SUMS"

# The attestation, asked for through a fake gh. The variables say how its commands end.
fake_gh() { # HELP AUTH VERIFY
    rm -f "$tools/gh" "$root/gh-args"
    cat >"$tools/gh" <<GH
#!/bin/sh
case "\$1 \$2 \$3" in
    "attestation verify --help") echo "$1" ;;
    "auth status "*) exit $2 ;;
    "attestation verify "*) printf '%s\\n' "\$@" >"$root/gh-args"; echo "HTTP 404: Not Found" >&2; exit $3 ;;
    *) exit 9 ;;
esac
GH
    chmod 755 "$tools/gh"
}
not_asked() {
    if [ ! -e "$root/gh-args" ]; then pass "$1"; else fail "$1"; fi
}
fresh
fake_gh "--source-ref" 0 0
run
expect "an attested archive" 0 "GitHub confirms that it built this archive from v1.2.3"
if grep -qx "refs/tags/v1.2.3" "$root/gh-args" && grep -qx "TuroYT/rustycrew/.github/workflows/release.yml" "$root/gh-args"; then
    pass "the tag and the workflow are checked"
else
    fail "the tag and the workflow are checked"
fi
fresh
fake_gh "--source-ref" 0 1
run
expect "an archive nobody attested" 1 "GitHub does not confirm"
expect "and what gh said" 1 "gh: HTTP 404"
if [ ! -e "$dest/rustycrew" ]; then pass "nothing installed without the attestation"; else fail "installed without the attestation"; fi
status=0
env -i PATH="$tools" HOME="$root/home" RUSTYCREW_SKIP_ATTESTATION=1 \
    RUSTYCREW_API_URL="$base/api/latest" RUSTYCREW_DOWNLOAD_URL="$base/dl" \
    "$tools/sh" "$install_sh" >"$root/out" 2>&1 || status=$?
expect "the check left out" 0 "Installed RustyCrew v1.2.3"
fresh
fake_gh "--source-ref" 1 1
run
expect "gh not signed in" 0 "is not signed in"
expect "still installs" 0 "Installed RustyCrew v1.2.3"
not_asked "nothing is asked without an account"
fresh
fake_gh "--repo" 0 1
run
expect "an old gh" 0 "too old"
not_asked "an old gh is not asked"
rm "$tools/gh"

# An older program is replaced.
mkdir -p "$dest"
printf '#!/bin/sh\necho "rustycrew 0.0.1"\n' >"$dest/rustycrew"
chmod 755 "$dest/rustycrew"
run
expect "updates an older version" 0 "Installed RustyCrew v1.2.3"

# Stopped while a tool works: no message that blames the tool, and nothing left. Some
# shells say themselves that a program was stopped.
ln -sf "$(command -v sleep)" "$tools/sleep"
mkdir "$root/tmp"
stopped() { # TOOL SIGNAL
    fresh
    rm -f "$root/started" "$tools/$1"
    printf '#!/bin/sh\n: >"%s/started"\nsleep 2\nexit 1\n' "$root" >"$tools/$1"
    chmod 755 "$tools/$1"
    # A terminal signals the whole group. A job in the background of a script has none of
    # its own and ignores INT, which python undoes.
    python3 -c '
import os, signal, sys
signal.signal(signal.SIGINT, signal.SIG_DFL)
os.setpgid(0, 0)
path, home, tmp, base, *command = sys.argv[1:]
os.execve(command[0], command, dict(
    PATH=path, HOME=home, TMPDIR=tmp,
    RUSTYCREW_API_URL=base + "/api/latest", RUSTYCREW_DOWNLOAD_URL=base + "/dl"))
' "$tools" "$root/home" "$root/tmp" "$base" "$tools/sh" "$install_sh" >"$root/out" 2>&1 &
    installer=$!
    while [ ! -e "$root/started" ] && kill -0 "$installer" 2>/dev/null; do sleep 0.05; done
    kill -s "$2" -- "-$installer" 2>/dev/null || true
    status=0
    wait "$installer" || status=$?
    if [ "$status" -gt 128 ] && ! grep -q "error:" "$root/out" && [ -z "$(ls "$root/tmp")" ]; then
        pass "$1 stopped by $2"
    else
        fail "$1 stopped by $2 (status $status)"
        sed 's/^/     /' "$root/out"
    fi
    rm "$tools/$1"
    with_tool "$1"
}
if with_tool curl; then
    for signal in INT TERM; do
        stopped curl "$signal"
        stopped tar "$signal"
    done
fi
rm "$tools/sleep"

# The tag of a release has to be the version of the programs.
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$here/../Cargo.toml" | head -n 1)
if sh "$here/check-tag.sh" "v$version" >/dev/null; then pass "the right tag"; else fail "the right tag"; fi
for wrong in "$version" "v$version-rc.1" "v99.0.0"; do
    if sh "$here/check-tag.sh" "$wrong" >/dev/null 2>&1; then
        fail "the tag $wrong is accepted"
    else
        pass "the tag $wrong is refused"
    fi
done

# Other systems, through a fake uname.
fake_uname() {
    rm -f "$tools/uname"
    # shellcheck disable=SC2016
    printf '#!/bin/sh\ncase "$1" in -s) echo %s;; -m) echo %s;; esac\n' "$1" "$2" >"$tools/uname"
    chmod 755 "$tools/uname"
}
real_uname=$(command -v uname)
fresh
fake_uname Linux armv7l
run
expect "unknown processor" 1 "unsupported processor 'armv7l'"
fake_uname FreeBSD amd64
run
expect "unknown system" 1 "unsupported system 'FreeBSD'"
fake_uname MINGW64_NT-10.0-26100 x86_64
run
expect "Git Bash on Windows" 1 "scripts/install.ps1 | iex"
fake_uname Linux aarch64
run
expect "Linux arm64" 0 "for aarch64-unknown-linux-gnu"
fresh
fake_uname Darwin arm64
run
expect "macOS arm64" 0 "for aarch64-apple-darwin"
rm -f "$tools/uname"
ln -s "$real_uname" "$tools/uname"

# Missing tools.
fresh
without_tool curl
run
expect "no curl and no wget" 1 "'curl' or 'wget' is required"
if with_tool wget; then
    run
    expect "wget alone is enough" 0 "Installed RustyCrew v1.2.3"
    fresh
    api="$base/api/nothing" run
    expect "wget reports no release yet" 1 "there is no release yet"
    api=""
    without_tool wget
fi
with_tool curl
without_tool tar
run
expect "no tar" 1 "'tar' is required"
with_tool tar
without_tool sha256sum
run
expect "no checksum tool" 1 "no tool to compute a SHA-256"
with_tool sha256sum

if [ "$failures" -gt 0 ]; then
    printf '%s test(s) failed\n' "$failures"
    exit 1
fi
echo "all install tests passed"
