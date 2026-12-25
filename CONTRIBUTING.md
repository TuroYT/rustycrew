# Contributing

## What you need

- Git and a stable Rust toolchain. `rustup` reads `rust-toolchain.toml` and installs the
  components and the WebAssembly target.
- [Trunk](https://trunkrs.dev) for the web client.
- ShellCheck, if you change `scripts/`.
- Linux or macOS. Windows is not supported yet: see the README.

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
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p rustycrew-web --target wasm32-unknown-unknown --all-targets -- -D warnings
cargo test --workspace
sh scripts/test-install.sh
shellcheck -s sh scripts/*.sh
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
- Do not add the names or logos of the project RustyCrew is ported from.
  See `NOTICE` for what is credited.
