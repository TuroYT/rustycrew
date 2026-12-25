# RustyCrew

RustyCrew is an unofficial Rust transcription of [T3 Code](https://github.com/pingdotgg/t3code).
It runs coding agents on your machine, and you follow and steer them from a browser.
The screens and their behaviour are ported from T3 Code. The server is written in Rust,
and so is the web client, which is compiled to WebAssembly.

RustyCrew is not affiliated with T3 Tools and is not endorsed by them.

**Status: work in progress.** The screens were rewritten recently and are still being
compared with the original. It is developed on Linux and tested on Linux, macOS
and Windows.
There is no release yet, so you have to build it.

## What it does

- Projects and threads, with approvals, questions, plans and a message queue.
- Claude Code, Codex, and agents that speak the [Agent Client Protocol](https://agentclientprotocol.com).
  You install and sign in to the agents yourself.
- One git worktree per thread if you want it, a diff for each turn, and revert.
- A terminal, a file editor, search in project files, commits and GitHub pull requests.
- Scheduled prompts, and token usage per agent and per model.
- Pairing, to open the same threads from a phone or another computer.

T3 Code's mobile apps, cloud relay and built-in browser are not ported.

## Install

There is no release yet, so there is nothing to download today. The project is set up to
publish them: a version tag builds archives for Linux (x86_64 and aarch64, glibc 2.35 or
newer) and macOS (Apple silicon and Intel), with a `SHA256SUMS` file and build
attestations. Until the first one exists, `scripts/install.sh` stops with the message
"there is no release yet". Once a release is published, this installs it in `~/.local/bin`
after checking its SHA-256:

```sh
curl -fsSL https://raw.githubusercontent.com/TuroYT/rustycrew/main/scripts/install.sh | sh
```

Windows 10 (1809 or newer) and 11 run it natively, without WSL. There is no archive for it
yet, so [build it](#build-and-run). Install [Git for Windows](https://git-scm.com) first:
Claude Code also runs its commands in the Bash that comes with it.

On macOS, two kinds of program are not stopped with their owner, because finding them reads
`/proc`: one that an agent starts in a session of its own (`setsid`), and one that keeps
running after its terminal shell has exited. Linux has no such gap.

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

To keep it running in the background, `rustycrew service install` sets up a systemd user
service on Linux, a launchd agent on macOS or a scheduled task on Windows, none of which
needs an administrator. Add `--dry-run` to see what it would write
and run. `rustycrew service status` and `rustycrew service uninstall` do what they say.
Without lingering, systemd stops user services when you log out: see `loginctl enable-linger`.

## Desktop app

`rustycrew-desktop` shows the same client in a window of its own. It uses the server that
already runs on your data folder, or else starts one that ends with the window. It is not
in the releases yet, so build it, after the web client as above:

```sh
cargo run --release -p rustycrew-desktop
```

macOS needs nothing more. Linux needs the development files of GTK 3, WebKitGTK 4.1 and D-Bus:

- Debian and Ubuntu: `sudo apt install libgtk-3-dev libwebkit2gtk-4.1-dev libdbus-1-dev`
- Fedora: `sudo dnf install gtk3-devel webkit2gtk4.1-devel dbus-devel`
- Arch: `sudo pacman -S --needed gtk3 webkit2gtk-4.1 dbus`

On Linux, `rustycrew-desktop --add-to-menu` puts it in your applications menu and
`--remove-from-menu` takes it out again.

## Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): the crates, the engine and the security rules
- [CONTRIBUTING.md](CONTRIBUTING.md): build, test and conventions
- [docs/WEB.md](docs/WEB.md): how the web client is organised
- [DESIGN.md](DESIGN.md): colours, sizes and components

## License

[MIT](LICENSE). [NOTICE](NOTICE) has the licences of T3 Code, the Lucide icons and the
Inter font.
