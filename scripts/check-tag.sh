#!/bin/sh
# Fails when a release tag is not the version in Cargo.toml: the installer compares both
# to know whether a program is up to date. Run: sh scripts/check-tag.sh v1.2.3
set -eu

tag="${1:?give the tag, such as v1.2.3}"
manifest="$(dirname "$0")/../Cargo.toml"
version=$(sed -n '/^\[workspace\.package\]/,/^\[[^w]/s/^version = "\(.*\)"$/\1/p' "$manifest")
if [ -z "$version" ]; then
    echo "error: no version was found in Cargo.toml." >&2
    exit 1
fi
if [ "$tag" != "v$version" ]; then
    echo "error: the tag is $tag and the version in Cargo.toml is $version. Change one of them." >&2
    exit 1
fi
echo "The tag is the version, $version."
