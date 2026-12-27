---
title: Install and first start
description: How to install RustyCrew or build it from source, and what happens when it starts.
group: Start
order: 2
---

# Install and first start

## Install it

- **Windows**: run `rustycrew-…-setup.exe` from the
  [latest release](https://github.com/TuroYT/rustycrew/releases/latest). It needs no administrator, and
  adds the [desktop window](desktop-window.md) to the Start menu. It is not signed, so SmartScreen may
  warn: choose **More info**, then **Run anyway**.
- **Linux, desktop window**: see [Desktop window](desktop-window.md).
- **Arch Linux**: the [AUR](https://aur.archlinux.org) has `rustycrew-desktop-bin`, the window, and
  `rustycrew-bin`, the server and command line. With `yay`, or another AUR helper:

  ```sh
  yay -S rustycrew-desktop-bin rustycrew-bin
  ```

- **Linux and macOS, server and command line**:

```sh
curl -fsSL https://raw.githubusercontent.com/TuroYT/rustycrew/main/scripts/install.sh | sh
```

This puts the program in `~/.local/bin`. On Linux it needs glibc 2.35 or newer.

You also need at least one agent, such as Claude Code or Codex. It can come later: see
[Agents](agents.md). Then go on with [Check the machine](#check-the-machine).

## Build it from source

The first build compiles more than 500 libraries and can take many minutes. You need:

- [Git](https://git-scm.com).
- Rust, installed with [rustup](https://rustup.rs). The repository says which version and
  targets it wants, and rustup fetches them on the first build.
- [Trunk](https://trunkrs.dev), which builds the web client: `cargo install --locked trunk`,
  or a package of your system.
- A C compiler. On Linux for x86_64, also the linker `lld`.
- For pull requests only: GitHub's [`gh`](https://cli.github.com), signed in.

| System | For the C compiler and the linker |
|---|---|
| Debian, Ubuntu | `sudo apt install build-essential lld` |
| Fedora | `sudo dnf install gcc lld` |
| Arch | `sudo pacman -S --needed base-devel lld` |
| macOS | `xcode-select --install` |
| Windows | The C++ build tools of Visual Studio, and Git for Windows |

```sh
git clone https://github.com/TuroYT/rustycrew
cd rustycrew/crates/web
trunk build --release
cd ../..
cargo build --release -p rustycrew
```

The order matters: the second build puts the result of the first one into the program. You get
one file, `target/release/rustycrew`, that needs nothing else from the source folder. On
Windows it is `target\release\rustycrew.exe`.

This guide writes `rustycrew` for that program. To be able to type that, copy it to a folder of
your `PATH`:

```sh
mkdir -p ~/.local/bin
cp target/release/rustycrew ~/.local/bin/
```

## Check the machine

```sh
rustycrew doctor
```

It looks at what RustyCrew needs and changes nothing:

```text
Data folder /home/sam/.local/share/rustycrew

ok    Web client   included
ok    Port         4577 is free
ok    Database     created at the first start
ok    git          2.47.3
note  gh           signed out: run `gh auth login`
ok    Claude Code  2.1.0
note  Codex        not installed. codex is not installed or not on PATH. Install it, or give its full path in the agent's settings.
```

A `note` can wait. A line that starts with `BAD` should be fixed first, and the command then
ends with an error. With no agent ready, it says `BAD   Agents       none is ready: install and
sign in to at least one`. The server starts all the same.

## Start it

```sh
rustycrew
```

```text
RustyCrew is running at http://127.0.0.1:4577
Opening your browser.
Press Ctrl+C to stop.
```

The browser that opens is paired with the server at once: it needs no password, now or later.
Where no browser can be opened, over SSH for instance, the program prints a link instead. The
link works once, for 15 minutes.

Leave the terminal open: `Ctrl+C` there stops the server and the agents with it. To have it
without a terminal, install the [background service](background-service.md).

To use another browser, run `rustycrew pair` in a second terminal while the server runs, and
open the link that it prints.

## If it does not start

| What you read | What to do |
|---|---|
| `RustyCrew is already running on this data folder, at …` | Open that address, or run `rustycrew pair` for a link. |
| `cannot listen on …: another program uses this port, choose one with --port` | `rustycrew --port 4600`, or `--port 0` for any free one. |
| `The server runs, but its web client was not built` | Run `trunk build --release` in `crates/web`, then build the program again. |
| The linker says that it cannot find `ld.lld` or `-fuse-ld=lld` | Install `lld`. |

More of them are in [Troubleshooting](troubleshooting.md).

## Next

[First project and first thread](first-thread.md)
