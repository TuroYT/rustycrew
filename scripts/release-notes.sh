#!/bin/sh
# Prints the notes of a release: its section of CHANGELOG.md. A pre-release without a section of
# its own takes "Unreleased". Run: sh scripts/release-notes.sh v1.2.3 [CHANGELOG.md]
set -eu

tag="${1:?give the tag, such as v1.2.3}"
changelog="${2:-$(dirname "$0")/../CHANGELOG.md}"
page="https://github.com/TuroYT/rustycrew"

# GitHub shows each line break of a release as one, so the lines of a paragraph are joined.
section() {
    awk -v head="## [$1]" '
        function flush() { if (held != "") print held; held = "" }
        /^## / || /^\[[^]]*\]: / { if (inside) exit; inside = index($0, head) == 1; next }
        !inside { next }
        /^ *```/ { flush(); code = !code; print; next }
        code { print; next }
        /^[ \t]*$/ { flush(); if (some) print ""; next }
        /^#/ { flush(); print; some = 1; next }
        /^ *([-*+]|[0-9]+\.) / { flush(); held = $0; some = 1; next }
        { line = $0; if (held != "") sub(/^ +/, "", line); held = held == "" ? line : held " " line; some = 1 }
        END { flush() }
    ' "$changelog"
}

notes=$(section "${tag#v}")
case "$tag" in
    *-*) [ -n "$notes" ] || notes=$(section Unreleased) ;;
esac
# Titles alone say nothing about the release.
if ! printf '%s\n' "$notes" | grep -q '^[^#]'; then
    echo "error: CHANGELOG.md says nothing about ${tag#v}. Add a section \"## [${tag#v}] - date\"." >&2
    exit 1
fi
printf '%s\n\n[How to install it](%s/blob/%s/README.md#install)\n' "$notes" "$page" "$tag"
