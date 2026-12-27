#!/bin/sh
# Writes the two packages of the AUR for a published release, from packaging/aur.
# Run: sh scripts/aur-packages.sh v1.2.3 SHA256SUMS FOLDER
# PKGREL=2 is for a package that changes while the version stays.
set -eu

tag="${1:?give the tag, such as v1.2.3}"
sums="${2:?give the SHA256SUMS file of the release}"
output="${3:?give the folder to write in}"
root=$(cd "$(dirname "$0")/.." && pwd)
app="io.github.turoyt.RustyCrew"

die() {
    echo "error: $1" >&2
    exit 1
}

printf '%s' "$tag" | grep -qxE 'v(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}' ||
    die "$tag is not a stable version. Only tags such as v1.2.3 go to the AUR."
[ -f "$sums" ] || die "there is no file $sums."
pkgrel="${PKGREL:-1}"
printf '%s' "$pkgrel" | grep -qxE '[1-9][0-9]*' || die "PKGREL must be a whole number from 1."

sum_of() {
    found=$(awk -v name="$1" '$2 == name || $2 == "*" name { print $1 }' "$sums")
    printf '%s' "$found" | grep -qxE '[0-9a-f]{64}' || die "$sums has no single sum for $1."
    printf '%s' "$found"
}
hash_of() {
    [ -f "$1" ] || die "$1 is missing."
    sha256sum <"$1" | cut -d ' ' -f 1
}

entry="$root/crates/desktop/linux/$app.desktop"
icon="$root/crates/web/public/icon.svg"
sum_entry=$(hash_of "$entry")
sum_icon=$(hash_of "$icon")

# Every sum before the first file, so that an incomplete release writes no package.
for program in rustycrew rustycrew-desktop; do
    for processor in x86_64 aarch64; do
        sum_of "$program-$tag-$processor-unknown-linux-gnu.tar.gz" >/dev/null
    done
done
for program in rustycrew rustycrew-desktop; do
    x86_64=$(sum_of "$program-$tag-x86_64-unknown-linux-gnu.tar.gz")
    aarch64=$(sum_of "$program-$tag-aarch64-unknown-linux-gnu.tar.gz")
    folder="$output/$program-bin"
    mkdir -p "$folder"
    for file in PKGBUILD .SRCINFO; do
        sed -e "s/@PKGVER@/${tag#v}/g" -e "s/@PKGREL@/$pkgrel/g" \
            -e "s/@SUM_X86_64@/$x86_64/g" -e "s/@SUM_AARCH64@/$aarch64/g" \
            -e "s/@SUM_ENTRY@/$sum_entry/g" -e "s/@SUM_ICON@/$sum_icon/g" \
            "$root/packaging/aur/$program-bin/$file" >"$folder/$file"
        ! grep -n '@[A-Z0-9_]*@' "$folder/$file" >&2 || die "$file of $program-bin has a mark that nothing fills."
    done
done
cp "$entry" "$output/rustycrew-desktop-bin/$app.desktop"
cp "$icon" "$output/rustycrew-desktop-bin/$app.svg"
echo "The packages of ${tag#v}-$pkgrel are in $output."
