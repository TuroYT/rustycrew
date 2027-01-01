#!/bin/sh
# Makes what the Xcode project of the iPhone and iPad app needs, in ios/Generated: the core as a
# library for iOS, its Swift side, the web client, the version and the licences. Then writes the
# project with XcodeGen.
# Run on a Mac: sh scripts/ios-prepare.sh [sim|device|all]
#   PROFILE=dev    builds the core faster, for tests (release otherwise)
#   WEB_DIST=DIR   takes the web client from there, and does not build it
set -eu

what="${1:-all}"
profile="${PROFILE:-release}"
case "$what" in
    sim) targets="aarch64-apple-ios-sim" ;;
    device) targets="aarch64-apple-ios" ;;
    all) targets="aarch64-apple-ios-sim aarch64-apple-ios" ;;
    *)
        echo "usage: sh scripts/ios-prepare.sh [sim|device|all]" >&2
        exit 2
        ;;
esac
# Cargo calls the folder of its profile "dev" otherwise.
case "$profile" in
    dev) folder=debug ;;
    *) folder="$profile" ;;
esac

need() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "error: $1 is not installed. $2" >&2
        exit 1
    fi
}
need xcodebuild "Install Xcode, on a Mac."
need xcodegen "Run: brew install xcodegen"
need cmake "Run: brew install cmake"
if [ -z "${WEB_DIST:-}" ]; then
    need trunk "Run: cargo install --locked trunk"
elif [ ! -f "$WEB_DIST/index.html" ]; then
    echo "error: there is no index.html in $WEB_DIST." >&2
    exit 1
fi

if [ -n "${WEB_DIST:-}" ]; then
    WEB_DIST="$(cd "$WEB_DIST" && pwd)"
fi
top="$(cd "$(dirname "$0")/.." && pwd)"
cd "$top"
made="$top/ios/Generated"
built="${CARGO_TARGET_DIR:-$top/target}"
rm -rf "$made"
mkdir -p "$made/headers" "$made/licences"

# The C code of the core is built for the same systems as the app.
export IPHONEOS_DEPLOYMENT_TARGET=18.0
# shellcheck disable=SC2086 # one word for each target
rustup target add $targets
set --
for target in $targets; do
    cargo rustc --locked -p rustycrew-mobile --lib --crate-type staticlib \
        --profile "$profile" --target "$target"
    library="$built/$target/$folder/librustycrew_mobile.a"
    set -- "$@" -library "$library" -headers "$made/headers"
done

cargo run --locked -p rustycrew-mobile --features bindgen --bin uniffi-bindgen -- \
    generate --language swift --no-format --out-dir "$made" "$library"
mv "$made/module.h" "$made/module.modulemap" "$made/headers/"
xcodebuild -create-xcframework "$@" -output "$made/RustyCrewCore.xcframework"

if [ -n "${WEB_DIST:-}" ]; then
    cp -R "$WEB_DIST" "$made/web"
else
    (cd crates/web && trunk build --release --locked --dist "$made/web")
fi

cp LICENSE NOTICE "$made/licences/"
# Made by scripts/third-party-licenses.sh. An app that is given to others carries it.
if [ -f THIRD_PARTY_LICENSES.txt ]; then cp THIRD_PARTY_LICENSES.txt "$made/licences/"; fi

version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
if [ -z "$version" ]; then
    echo "error: Cargo.toml has no version." >&2
    exit 1
fi
# Apple wants three numbers, without the end of a version such as 1.0.0-beta.1.
printf 'MARKETING_VERSION = %s\nCURRENT_PROJECT_VERSION = 1\n' "${version%%-*}" >"$made/Version.xcconfig"

xcodegen generate --spec ios/project.yml --project ios
echo "Open ios/RustyCrew.xcodeproj in Xcode."
