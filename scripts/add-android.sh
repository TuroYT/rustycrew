#!/bin/sh
# Adds the signed Android app to a release that is already published, and its sum to SHA256SUMS.
# Run: sh scripts/add-android.sh v1.2.3 FOLDER
# FOLDER has the published files, their SHA256SUMS and the app. It can run again after a failure. It needs
# gh, signed in, $GITHUB_REPOSITORY, and what scripts/check-release.sh needs.
set -eu

tag="${1:?give the tag, such as v1.2.3}"
folder="${2:?give the folder of the files}"
here=$(cd "$(dirname "$0")" && pwd)
app="rustycrew-$tag-android.apk"

die() {
    echo "error: $1" >&2
    exit 1
}

[ -s "$folder/$app" ] || die "$app is missing or empty."
[ -s "$folder/SHA256SUMS" ] || die "SHA256SUMS is missing or empty."

# Without the line of an earlier try.
sums=$(grep -vF -- "$app" "$folder/SHA256SUMS") || die "SHA256SUMS lists no other file."
line=$(cd "$folder" && sha256sum "$app")
printf '%s\n%s\n' "$sums" "$line" >"$folder/SHA256SUMS"
sh "$here/check-release.sh" "$tag" "$folder"

# `--clobber` deletes the old file first, so a refusal must not be the last word.
upload() {
    attempt=1
    until gh release upload "$tag" "$folder/$1" --clobber --repo "$GITHUB_REPOSITORY"; do
        [ "$attempt" -lt 3 ] || die "GitHub did not take $1 after 3 attempts. Run this again."
        attempt=$((attempt + 1))
        sleep "${GH_PAUSE:-5}"
    done
}
# The app first: a sum never names a file that is not there.
upload "$app"
upload SHA256SUMS
echo "$app is in the release $tag."
