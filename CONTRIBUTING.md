# Contributing

## What you need

- Git and a stable Rust toolchain. `rustup` reads `rust-toolchain.toml` and installs the
  components and the WebAssembly target.
- [Trunk](https://trunkrs.dev) for the web client.
- The packages of the [desktop app](README.md#desktop-app), if you change `crates/desktop`.
- ShellCheck, if you change `scripts/`.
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
shellcheck -s sh scripts/*.sh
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

## Conventions

- Commits, pull request titles and branch names follow
  [Conventional Commits](https://www.conventionalcommits.org): `feat:`, `fix:`, `docs:`,
  `test:`, `chore:`, `refactor:`, `perf:`, `ci:`, with an optional scope such as
  `fix(web):`. Use `feat!:` for a breaking change. Branches look like `fix/short-name`.
- Release notes and versions come from those prefixes. Do not change a version by hand.
- English everywhere: code, comments, messages and docs. Comments say why, not what.
- Pure logic goes in plain functions with tests, including the edges: empty input, one
  item, the limit and one past it, multi-byte characters where text is cut.
- No `unwrap` or `expect` outside tests. Errors tell the user what to do.
- Remove code that a change makes dead, with its CSS and its tests.
- Keep the name and logos of the original project out of the product. `NOTICE` and the
  README credit it.
