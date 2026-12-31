#!/bin/sh
# Tests the scripts that publish a release, with made-up files and git repositories in a temporary
# folder. Nothing leaves this computer. Run: sh scripts/test-release.sh
# With makepkg, it also compares each .SRCINFO with the one that makepkg writes.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

failures=0
# expect NAME CODE TEXT COMMAND...: the command ends with this code and says this text.
expect() {
    name="$1" code="$2" text="$3"
    shift 3
    got=0
    "$@" >"$root/out" 2>&1 || got=$?
    if [ "$got" = "$code" ] && { [ -z "$text" ] || grep -qF -- "$text" "$root/out"; }; then
        printf 'ok   %s\n' "$name"
    else
        printf 'FAIL %s: code %s, expected %s and "%s"\n' "$name" "$got" "$code" "$text"
        sed 's/^/     /' "$root/out"
        failures=$((failures + 1))
    fi
}

# The notes.
cat >"$root/log.md" <<'LOG'
# Changelog

## [Unreleased]

- Soon.

## [1.2.3] - 2026-01-02

Two lines of
one paragraph.

- An entry that
  goes on.
- Another.

```sh
one
two
```

## [1.2.0] - 2026-01-01

### Added

## [1.1.0] - 2026-01-01

- The last.

[1.1.0]: https://example.invalid
LOG
notes() { sh "$here/release-notes.sh" "$1" "$root/log.md"; }
absent() { if notes "$1" | grep -qF -- "$2"; then echo found; else echo absent; fi; }
expect "notes: lines are joined" 0 "Two lines of one paragraph." notes v1.2.3
expect "notes: entries are joined" 0 "- An entry that goes on." notes v1.2.3
expect "notes: code keeps its lines" 0 "two" notes v1.2.3
expect "notes: the next version is left out" 0 absent absent v1.2.3 "1.2.0"
expect "notes: the last section" 0 "- The last." notes v1.1.0
expect "notes: links at the end are left out" 0 absent absent v1.1.0 "example.invalid"
expect "notes: a section with titles only" 1 "says nothing about 1.2.0" notes v1.2.0
expect "notes: no section" 1 "says nothing about 1.2.4" notes v1.2.4
expect "notes: a dot is a dot" 1 "says nothing about 1.2x3" notes v1.2x3
expect "notes: a pre-release takes Unreleased" 0 "- Soon." notes v1.3.0-rc.1

# The files of a release.
tag=v1.2.3
files="$root/files"
make_release() {
    rm -rf "$files"
    mkdir "$files"
    for name in "$tag-aarch64-apple-darwin.tar.gz" "$tag-aarch64-unknown-linux-gnu.tar.gz" \
        "$tag-android.apk" "$tag-windows-x86_64-setup.exe" "$tag-x86_64-apple-darwin.tar.gz" \
        "$tag-x86_64-pc-windows-msvc.zip" "$tag-x86_64-unknown-linux-gnu.tar.gz" \
        "desktop-$tag-aarch64-unknown-linux-gnu.tar.gz" "desktop-$tag-x86_64-pc-windows-msvc.zip" \
        "desktop-$tag-x86_64-unknown-linux-gnu.tar.gz"; do
        echo "$name" >"$files/rustycrew-$name"
    done
    sum_release
}
sum_release() { (cd "$files" && sha256sum rustycrew-* >SHA256SUMS); }
cat >"$root/apksigner" <<'SIGNER'
#!/bin/sh
[ "$SIGNED_BY" != nobody ] || { echo "DOES NOT VERIFY" >&2; exit 1; }
echo "Signer #1 certificate SHA-256 digest: $SIGNED_BY"
echo "Signer #1 certificate SHA-1 digest: 00"
SIGNER
chmod 755 "$root/apksigner"
ours=$(sed -n 's/^certificate="\(.*\)"$/\1/p' "$here/check-release.sh")
check() { APKSIGNER="$root/apksigner" SIGNED_BY="${signed_by:-$ours}" sh "$here/check-release.sh" "$tag" "$files"; }
apk="$files/rustycrew-$tag-android.apk"

make_release
expect "files: complete" 0 "are complete" check
signed_by=nobody
expect "files: an app that is not signed" 1 "is not signed" check
signed_by=abcd
expect "files: an app of another key" 1 "another key (abcd)" check
signed_by=""
expect "files: no apksigner" 1 "apksigner was not found" \
    env -u APKSIGNER -u ANDROID_HOME sh "$here/check-release.sh" "$tag" "$files"
echo more >>"$apk"
expect "files: one was changed" 1 "is not the one that SHA256SUMS lists" check
make_release
rm "$apk"
sum_release
expect "files: one is missing" 1 "android.apk is missing" check
make_release
: >"$apk"
sum_release
expect "files: one is empty" 1 "android.apk is missing or empty" check
make_release
echo x >"$files/rustycrew-$tag-riscv64.tar.gz"
expect "files: one too many" 1 "is not a file of a release" check
make_release
sed 1d "$files/SHA256SUMS" >"$root/less" && cp "$root/less" "$files/SHA256SUMS"
expect "files: a sum is missing" 1 "does not list each file" check
rm "$files/SHA256SUMS"
expect "files: no sums" 1 "SHA256SUMS is missing" check

# The release before its Android app, then with it.
early() { env -u APKSIGNER -u ANDROID_HOME sh "$here/check-release.sh" "$tag" "$files" "${1:-without-app}"; }
make_release
expect "early: the app is there already" 1 "android.apk is not a file of a release" early
rm "$apk"
expect "early: a sum of the app" 1 "does not list each file" early
sum_release
expect "early: complete" 0 "without the Android app" early
expect "early: another word" 1 "can only be without-app" early apk
rm "$files/rustycrew-$tag-windows-x86_64-setup.exe"
sum_release
expect "early: one is missing" 1 "setup.exe is missing" early

# A made-up gh: the release is a folder. It fails as often as the file `refusals` says, and as --clobber
# does, once the old file is gone.
mkdir "$root/bin"
cat >"$root/bin/gh" <<'GH'
#!/bin/sh
[ "$1 $2 $3 $5 $6" = "release upload v1.2.3 --clobber --repo" ] || { echo "unexpected: $*" >&2; exit 2; }
echo "${4##*/}" >>"$FAKE/log"
rm -f "$FAKE/release/${4##*/}"
left=$(cat "$FAKE/refusals")
[ "$left" = 0 ] || { echo $((left - 1)) >"$FAKE/refusals"; echo "HTTP 502" >&2; exit 1; }
cp "$4" "$FAKE/release/"
GH
chmod 755 "$root/bin/gh"
# publish REFUSALS: the release as it is before the app, and the files of the job that adds it.
publish() {
    make_release
    grep -v android "$files/SHA256SUMS" >"$root/less" && cp "$root/less" "$files/SHA256SUMS"
    rm -rf "$root/release" "$root/log"
    cp -R "$files" "$root/release"
    rm "$root/release/rustycrew-$tag-android.apk"
    cp "$files/SHA256SUMS" "$root/first"
    echo "$1" >"$root/refusals"
}
add() {
    FAKE="$root" PATH="$root/bin:$PATH" GITHUB_REPOSITORY=o/r GH_PAUSE=0 APKSIGNER="$root/apksigner" \
        SIGNED_BY="${signed_by:-$ours}" sh "$here/add-android.sh" "$tag" "$files"
}
published() { APKSIGNER="$root/apksigner" SIGNED_BY="$ours" sh "$here/check-release.sh" "$tag" "$root/release"; }
publish 0
expect "app: added" 0 "is in the release" add
expect "app: the release is whole" 0 "are complete" published
#   The inner shell expands its own arguments.
# shellcheck disable=SC2016
expect "app: the first sums stay as they were" 0 "" sh -c 'head -n 9 "$1" | cmp - "$2"' - "$root/release/SHA256SUMS" "$root/first"
# shellcheck disable=SC2016
expect "app: the file goes before its sum" 0 "rustycrew-$tag-android.apk SHA256SUMS" sh -c 'paste -sd " " "$1"' - "$root/log"
expect "app: added again" 0 "is in the release" add
expect "app: still whole" 0 "are complete" published
echo rebuilt >"$apk"
expect "app: another build of it" 0 "is in the release" add
expect "app: whole with the other build" 0 "are complete" published
publish 2
expect "app: GitHub refuses twice" 0 "is in the release" add
expect "app: whole after refusals" 0 "are complete" published
publish 3
expect "app: GitHub refuses always" 1 "after 3 attempts" add
expect "app: the first sums are still published" 0 "" cmp "$root/release/SHA256SUMS" "$root/first"
expect "app: the next run adds it" 0 "is in the release" add
expect "app: whole after the next run" 0 "are complete" published
# The app went through and its sum did not: the release has no sums until the next run.
publish 0
cp "$apk" "$root/release/"
rm "$root/release/SHA256SUMS"
expect "app: run again without published sums" 0 "is in the release" add
expect "app: the sums are back" 0 "are complete" published
for case in "nobody:is not signed" "abcd:another key"; do
    publish 0
    signed_by="${case%%:*}"
    expect "app: signed by $signed_by" 1 "${case#*:}" add
    signed_by=""
    expect "app: nothing was sent" 1 "" test -e "$root/log"
done
publish 0
: >"$apk"
expect "app: empty" 1 "android.apk is missing or empty" add
rm "$apk"
expect "app: missing" 1 "android.apk is missing or empty" add
expect "app: nothing was sent without a file" 1 "" test -e "$root/log"

# The packages.
make_release
sums="$files/SHA256SUMS"
packages() { sh "$here/aur-packages.sh" "$1" "$sums" "$root/$2"; }
expect "packages: written" 0 "1.2.3-1" packages v1.2.3 one
expect "packages: the version" 0 "pkgver=1.2.3" cat "$root/one/rustycrew-bin/PKGBUILD"
expect "packages: a real sum" 0 \
    "$(sha256sum <"$files/rustycrew-desktop-$tag-aarch64-unknown-linux-gnu.tar.gz" | cut -d ' ' -f 1)" \
    grep sha256sums_aarch64 "$root/one/rustycrew-desktop-bin/.SRCINFO"
expect "packages: no pre-release" 1 "is not a stable version" packages v1.3.0-rc.1 no
expect "packages: no half version" 1 "is not a stable version" packages v1.3 no
expect "packages: no empty number" 1 "PKGREL must be" env PKGREL=0 sh "$here/aur-packages.sh" v1.2.3 "$sums" "$root/no"
expect "packages: another version's sums" 1 "no single sum for rustycrew-v1.2.4" packages v1.2.4 no
grep -v 'rustycrew-desktop-v1.2.3-aarch64-unknown-linux' "$sums" >"$root/less" && cp "$root/less" "$sums"
expect "packages: an archive without a sum" 1 "no single sum for" packages v1.2.3 no
rm "$sums"
expect "packages: no sums" 1 "there is no file" packages v1.2.3 no
expect "packages: nothing was written after an error" 1 "" test -e "$root/no"

if command -v makepkg >/dev/null; then
    for package in rustycrew-bin rustycrew-desktop-bin; do
        cp -R "$root/one/$package" "$root/pkg"
        # makepkg does not run as root, and only prints here.
        (cd "$root/pkg" && makepkg --printsrcinfo) >"$root/srcinfo" 2>"$root/err" || cat "$root/err"
        expect "packages: .SRCINFO of $package is up to date" 0 "" diff "$root/srcinfo" "$root/one/$package/.SRCINFO"
        rm -rf "$root/pkg"
    done
else
    echo "skip .SRCINFO: makepkg is not here"
fi

# The push, to repositories in a folder.
ssh-keygen -q -t ed25519 -N '' -f "$root/key" -C test
AUR_SSH_PRIVATE_KEY=$(cat "$root/key")
export AUR_SSH_PRIVATE_KEY
export AUR_REMOTE="$root/aur" AUR_PAUSE=0
mkdir "$root/aur"
for package in rustycrew-bin rustycrew-desktop-bin; do
    git init -q --bare -b master "$root/aur/$package.git"
done
push() { sh "$here/aur-push.sh" "$root/$1"; }
commits() { git -C "$root/aur/$1.git" rev-list --count master; }
release() {
    tag="$1"
    make_release
    PKGREL="${3:-1}" packages "$1" "$2" >/dev/null
}
expect "push: the first time" 0 "rustycrew-desktop-bin 1.2.3-1 is on the AUR." push one
expect "push: the icon goes along" 0 "RustyCrew.svg" git -C "$root/aur/rustycrew-desktop-bin.git" ls-tree --name-only master
expect "push: the same version" 0 "is on the AUR already" push one
expect "push: the same version makes no commit" 0 1 commits rustycrew-bin
release v1.2.3 again 2
expect "push: a second package of a version" 0 "1.2.3-2 is on the AUR." push again
release v1.10.0 next
expect "push: a newer version" 0 "1.10.0-1 is on the AUR." push next
expect "push: an older version stays out" 0 "newer than 1.2.3-1" push one
expect "push: three commits" 0 3 commits rustycrew-desktop-bin
expect "push: no package" 1 "Run scripts/aur-packages.sh first" push files
expect "push: no key" 1 "AUR_SSH_PRIVATE_KEY is not set" env -u AUR_SSH_PRIVATE_KEY sh "$here/aur-push.sh" "$root/one"
expect "push: half a key" 1 "is not a private key" env AUR_SSH_PRIVATE_KEY=nonsense sh "$here/aur-push.sh" "$root/one"
# Port 1 of this computer: nothing listens there.
expect "push: the AUR is unreachable" 1 "after 3 attempts" \
    env AUR_REMOTE=ssh://aur@127.0.0.1:1 sh "$here/aur-push.sh" "$root/one"
# A push that only one of the two repositories takes, then a second run.
release v1.11.0 last
mv "$root/aur/rustycrew-desktop-bin.git" "$root/away"
expect "push: the second one fails" 1 "after 3 attempts" push last
mv "$root/away" "$root/aur/rustycrew-desktop-bin.git"
expect "push: run again after half of it" 0 "rustycrew-desktop-bin 1.11.0-1 is on the AUR." push last

[ "$failures" = 0 ] || {
    echo "$failures failed."
    exit 1
}
echo "All passed."
