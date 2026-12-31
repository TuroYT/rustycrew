# Contributing

Thank you for looking at RustyCrew. Be kind to others: the [code of conduct](CODE_OF_CONDUCT.md)
applies in issues and pull requests. For a security problem, read [SECURITY.md](SECURITY.md)
and do not open an issue. For a question about setting up, use the issue form for it, with the
output of `rustycrew doctor`.

## What you need

- Git and a stable Rust toolchain. `rustup` reads `rust-toolchain.toml` and installs the
  components and the WebAssembly target.
- [Trunk](https://trunkrs.dev) for the web client.
- The packages of the [desktop app](README.md#build-and-run), if you change `crates/desktop`.
- On Linux for x86_64, `lld`: `.cargo/config.toml` links with it.
- ShellCheck, if you change `scripts/`.
- [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) and
  [cargo-about](https://github.com/EmbarkStudios/cargo-about), if you add or update a
  dependency.
- Linux, macOS or Windows. On Windows, Git for Windows and the C++ build tools of Visual
  Studio. What differs between the systems belongs in `crates/platform`.

## Build and run

```sh
cd crates/web && trunk build --cargo-profile dev && cd ../..   # writes crates/web/dist
cargo run -p rustycrew                                         # serves it and opens the browser
```

A debug build of the server reads `crates/web/dist` from disk, so rebuilding the client
does not rebuild the server. A release build embeds the client: build it with
`trunk build --release` first, or the binary has no web page. `docs/WEB.md` has the
details of the client, including `?demo=1`.

## Test

Run these before you push. CI runs the same.

```sh
cargo fmt --all --check
cargo clippy --workspace --exclude rustycrew-desktop --all-targets -- -D warnings
cargo clippy -p rustycrew-web --target wasm32-unknown-unknown --all-targets -- -D warnings
cargo test --workspace --exclude rustycrew-desktop
sh scripts/test-install.sh
sh scripts/test-release.sh
shellcheck -s sh scripts/*.sh
```

If you add or update a dependency, check its licence and the advisories. CI runs the same, and
fails on a licence that `deny.toml` does not allow. `about.toml` must accept the same licences.

```sh
cargo deny check licenses advisories bans sources
sh scripts/third-party-licenses.sh /tmp/THIRD_PARTY_LICENSES.txt   # the file of the release archives
```

The desktop app is checked apart, because it needs the WebKit packages of the system:

```sh
cargo clippy -p rustycrew-desktop --all-targets -- -D warnings
cargo test -p rustycrew-desktop
```

The tests make git commits, so git needs a user name and an email. They start fake agents
(`crates/fake-agent`) and never call a paid service. Tests that need a real agent are
marked `#[ignore]`.

## Structure

`docs/ARCHITECTURE.md` describes the crates and their rules. In short: `proto` is the
contract between server and client, the libraries (`store`, `agents`, `git`, `term`) never
depend on each other, `server` ties them together and `cli` is the `rustycrew` command.
The web client is in `crates/web`.

## Texts in English and French

What people read is written in both languages, side by side, where it is shown
(`use rustycrew_i18n::{t, tf, plural, common};`):

```rust
t!("Save key", "Enregistrer la clé")                 // a text
tf!("Open {name}", "Ouvrir {name}")                  // with values in it
plural!(n, ["{n} file", "{n} files"], ["{n} fichier", "{n} fichiers"])
common::CANCEL.get()                                 // a word many screens show
const SEND: Text = text!("Send", "Envoyer");         // a constant, read with SEND.get()
```

One language alone does not compile. `cargo test -p rustycrew-i18n` lists the texts that
were never translated. For one that stays English (a name, a command), write
`// not translated` above it. A word written the same in five places belongs in
`crates/i18n/src/common.rs`. Dates and durations are in `crates/web/src/clock.rs`.

## Conventions

- Commits, pull request titles and branch names follow
  [Conventional Commits](https://www.conventionalcommits.org): `feat:`, `fix:`, `docs:`,
  `test:`, `chore:`, `refactor:`, `perf:`, `ci:`, with an optional scope such as
  `fix(web):`. Use `feat!:` for a breaking change. Branches look like `fix/short-name`.
- Leave the version alone. The maintainer makes a release: a new `version` in the `Cargo.toml` at the
  top, a section in `CHANGELOG.md`, then a tag such as `v0.2.0`, which must be that version
  (`scripts/check-tag.sh`). The tag builds everything, publishes the release
  with that section as its notes and updates the packages of the AUR (`packaging/aur`). The Android app
  joins the release when it is ready; if it failed, use "Re-run failed jobs". A tag such as
  `v0.3.0-rc.1` makes a pre-release, which takes its notes from "Unreleased" and stays out of the AUR.
- If people who use RustyCrew will notice your change, add a line under "Unreleased" in `CHANGELOG.md`.
- English in code, comments, logs and docs; the interface is also in French. Comments say why,
  not what.
- Pure logic goes in plain functions with tests, including the edges: empty input, one
  item, the limit and one past it, multi-byte characters where text is cut.
- No `unwrap` or `expect` outside tests. Errors tell the user what to do.
- Remove code that a change makes dead, with its CSS and its tests.
- Keep the name and logos of the original project out of the product. `NOTICE` and the
  README credit it.
