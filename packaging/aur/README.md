# Packages of the AUR

| Package | What it installs |
|---|---|
| `rustycrew-bin` | `rustycrew`, the server and the command line |
| `rustycrew-desktop-bin` | `rustycrew-desktop`, the window, with its menu entry and icon |

Both take the Linux archives of the GitHub release, for x86_64 and aarch64. The files here are
templates: `scripts/aur-packages.sh` fills in the version and the sums, and `scripts/aur-push.sh` pushes the
result. The job "Update the AUR" of `.github/workflows/release.yml` runs both after a release. It leaves out
pre-releases, and a version that the AUR has already.

After a change to a `PKGBUILD`, make the same change in the `.SRCINFO` next to it.
`sh scripts/test-release.sh` compares the two if `makepkg` is installed.

## The key

The job signs in with an SSH key that is used for nothing else. The private half is the secret
`AUR_SSH_PRIVATE_KEY` of the GitHub environment `release`, which only tags `v*` may use. The public half
belongs in the AUR account that owns the packages, under **My Account > SSH Public Key**. Without the secret
the job says so in a notice and does nothing. To make another key:

```sh
ssh-keygen -t ed25519 -N '' -C rustycrew-aur -f aur_ed25519
gh secret set AUR_SSH_PRIVATE_KEY --env release --repo TuroYT/rustycrew < aur_ed25519
```

`known_hosts` holds the host keys of `aur.archlinux.org`. Their fingerprints were compared with the ones on
the [front page of the AUR](https://aur.archlinux.org) on 27 December 2026.

## By hand

For a release that is out already, or a package that changes while the version stays (then with `PKGREL=2`):

```sh
gh release download v1.2.3 --repo TuroYT/rustycrew --pattern SHA256SUMS --dir /tmp/rustycrew-aur
sh scripts/aur-packages.sh v1.2.3 /tmp/rustycrew-aur/SHA256SUMS /tmp/rustycrew-aur/packages
AUR_SSH_PRIVATE_KEY="$(cat aur_ed25519)" sh scripts/aur-push.sh /tmp/rustycrew-aur/packages
```
