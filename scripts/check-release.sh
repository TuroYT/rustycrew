#!/bin/sh
# Checks the files of a release before it is published: none missing, none unexpected, the sums of
# SHA256SUMS, and an Android app signed with our key. Run: sh scripts/check-release.sh v1.2.3 FOLDER
# It needs apksigner, from $APKSIGNER or from $ANDROID_HOME.
set -eu

tag="${1:?give the tag, such as v1.2.3}"
folder="${2:?give the folder of the files}"
# The certificate of the key. Phones refuse an update that another key has signed.
certificate="43abb88cf08a5225f69a9e534f4c105bd40ca2f60c7c56f4ad70e48d08f00c75"

die() {
    echo "error: $1" >&2
    exit 1
}

expected=$(LC_ALL=C sort <<LIST
rustycrew-$tag-aarch64-apple-darwin.tar.gz
rustycrew-$tag-aarch64-unknown-linux-gnu.tar.gz
rustycrew-$tag-android.apk
rustycrew-$tag-windows-x86_64-setup.exe
rustycrew-$tag-x86_64-apple-darwin.tar.gz
rustycrew-$tag-x86_64-pc-windows-msvc.zip
rustycrew-$tag-x86_64-unknown-linux-gnu.tar.gz
rustycrew-desktop-$tag-aarch64-unknown-linux-gnu.tar.gz
rustycrew-desktop-$tag-x86_64-pc-windows-msvc.zip
rustycrew-desktop-$tag-x86_64-unknown-linux-gnu.tar.gz
LIST
)

cd "$folder"
[ -s SHA256SUMS ] || die "SHA256SUMS is missing or empty."
for file in $expected; do
    [ -s "$file" ] || die "$file is missing or empty."
done
for file in * .[!.]*; do
    [ -e "$file" ] || continue
    [ "$file" = SHA256SUMS ] || printf '%s\n' "$expected" | grep -qxF -- "$file" ||
        die "$file is not a file of a release. If it is new, add it to scripts/check-release.sh."
done
listed=$(sed 's/^[0-9a-f]* [ *]//' SHA256SUMS | LC_ALL=C sort)
[ "$listed" = "$expected" ] || die "SHA256SUMS does not list each file once."
sha256sum --check --strict --quiet SHA256SUMS || die "a file is not the one that SHA256SUMS lists."

signer="${APKSIGNER:-}"
if [ -z "$signer" ] && [ -n "${ANDROID_HOME:-}" ]; then
    signer=$(find "$ANDROID_HOME/build-tools" -name apksigner | sort -V | tail -n 1)
fi
[ -n "$signer" ] || die "apksigner was not found. Set ANDROID_HOME."
answer=$("$signer" verify --print-certs "rustycrew-$tag-android.apk") || die "the Android app is not signed."
signers=$(printf '%s\n' "$answer" | sed -n 's/.*certificate SHA-256 digest: *//p' | sort -u)
[ "$signers" = "$certificate" ] ||
    die "the Android app is signed with another key ($signers), so phones would refuse the update."
echo "The files of $tag are complete."
