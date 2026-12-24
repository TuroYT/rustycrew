# RustyCrew

RustyCrew is an unofficial Rust transcription of [T3 Code](https://github.com/pingdotgg/t3code).
It runs coding agents on your machine, and you follow and steer them from a browser.
The screens and their behaviour are ported from T3 Code. The server is written in Rust,
and so is the web client, which is compiled to WebAssembly.

RustyCrew is not affiliated with T3 Tools and is not endorsed by them.

**Status: work in progress.** The screens were rewritten recently and are still being
compared with the original. It is developed and tested on Linux only. There is no
release yet, so you have to build it.

## What it does

- Projects and threads, with approvals, questions, plans and a message queue.
- Claude Code, Codex, and agents that speak the [Agent Client Protocol](https://agentclientprotocol.com).
  You install and sign in to the agents yourself.
- One git worktree per thread if you want it, a diff for each turn, and revert.
- A terminal, a file editor, search in project files, commits and GitHub pull requests.
- Scheduled prompts, and token usage per agent and per model.
- Pairing, to open the same threads from a phone or another computer.

T3 Code's mobile apps, cloud relay and built-in browser are not ported.

## Build and run

You need Git, a stable Rust toolchain (rustup reads `rust-toolchain.toml`) and
[Trunk](https://trunkrs.dev). Pull requests also need the GitHub CLI, `gh`.

```sh
git clone https://github.com/TuroYT/rustycrew
cd rustycrew/crates/web && trunk build --release && cd ../..
cargo run --release -p rustycrew
```

This starts the server and opens the browser. `rustycrew doctor` checks what is
installed on the machine, and `rustycrew pair` prints a link for another device.

## Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): the crates, the engine and the security rules
- [docs/WEB.md](docs/WEB.md): how the web client is organised
- [DESIGN.md](DESIGN.md): colours, sizes and components

## License

[MIT](LICENSE). [NOTICE](NOTICE) has the licences of T3 Code, the Lucide icons and the
Inter font.
