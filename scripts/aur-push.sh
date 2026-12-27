#!/bin/sh
# Pushes the packages that scripts/aur-packages.sh wrote to the AUR. A package that has this version
# there already, or a newer one, is left alone, so a second run does no harm.
# Run: AUR_SSH_PRIVATE_KEY="$(cat KEYFILE)" sh scripts/aur-push.sh FOLDER
# For the tests: AUR_REMOTE is where the repositories are, AUR_PAUSE the seconds between attempts.
set -eu

packages="${1:?give the folder of the packages}"
packages=$(cd "$packages" && pwd)
remote="${AUR_REMOTE:-ssh://aur@aur.archlinux.org}"
known_hosts="$(cd "$(dirname "$0")/.." && pwd)/packaging/aur/known_hosts"

die() {
    echo "error: $1" >&2
    exit 1
}

[ -n "${AUR_SSH_PRIVATE_KEY:-}" ] || die "AUR_SSH_PRIVATE_KEY is not set."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
(umask 077 && printf '%s\n' "$AUR_SSH_PRIVATE_KEY" >"$work/key")
unset AUR_SSH_PRIVATE_KEY
public=$(ssh-keygen -y -P '' -f "$work/key" 2>/dev/null) ||
    die "AUR_SSH_PRIVATE_KEY is not a private key without a passphrase."

# Nothing of the user's own set-up: only this key, and only the hosts we know.
export LC_ALL=C GIT_TERMINAL_PROMPT=0
export GIT_SSH_COMMAND="ssh -F /dev/null -i '$work/key' -o IdentitiesOnly=yes -o IdentityAgent=none \
-o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile='$known_hosts' \
-o GlobalKnownHostsFile=/dev/null -o UpdateHostKeys=no -o ConnectTimeout=20 \
-o ServerAliveInterval=15 -o ServerAliveCountMax=4"

# The AUR is down now and then. A refusal, on the other hand, stays one.
reach() {
    attempt=1
    while ! "$@" 2>"$work/answer"; do
        cat "$work/answer" >&2
        if grep -q 'Permission denied' "$work/answer"; then
            die "the AUR does not accept this key. Add it to the account that owns the packages, at https://aur.archlinux.org, under My Account > SSH Public Key, then run this again: $public"
        fi
        if grep -q 'Host key verification failed' "$work/answer"; then
            die "the AUR answered with a host key that packaging/aur/known_hosts does not have. Compare it with the fingerprints on https://aur.archlinux.org before you change that file."
        fi
        [ "$attempt" -lt 3 ] || die "the AUR did not take the request after 3 attempts. Run this again later."
        attempt=$((attempt + 1))
        sleep "${AUR_PAUSE:-20}"
    done
}
version_in() {
    sed -n -e 's/^\tpkgver = //p' -e 's/^\tpkgrel = /-/p' "$1/.SRCINFO" | tr -d '\n'
}

for package in rustycrew-bin rustycrew-desktop-bin; do
    { [ -f "$packages/$package/PKGBUILD" ] && [ -f "$packages/$package/.SRCINFO" ]; } ||
        die "$package is not in $packages. Run scripts/aur-packages.sh first."
done

for package in rustycrew-bin rustycrew-desktop-bin; do
    new=$(version_in "$packages/$package")
    clone="$work/$package"
    reach git clone --quiet "$remote/$package.git" "$clone"
    if [ -f "$clone/.SRCINFO" ]; then
        old=$(version_in "$clone")
        if [ "$old" = "$new" ]; then
            echo "$package $new is on the AUR already."
            continue
        fi
        if [ "$(printf '%s\n' "$old" "$new" | sort -V | tail -n 1)" = "$old" ]; then
            echo "$package is at $old on the AUR, newer than $new. It stays as it is."
            continue
        fi
    fi
    git -C "$clone" rm -rq --ignore-unmatch .
    mkdir -p "$clone"
    cp -R "$packages/$package/." "$clone/"
    git -C "$clone" add --all
    git -C "$clone" -c user.name=TuroYT -c user.email=53913510+TuroYT@users.noreply.github.com -c commit.gpgSign=false \
        -c core.hooksPath=/dev/null commit --quiet -m "Update to $new"
    # The AUR takes no other branch than master.
    reach git -C "$clone" push --quiet origin HEAD:master
    echo "$package $new is on the AUR."
done
