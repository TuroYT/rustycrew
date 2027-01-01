<h1 align="center">
  <a href="https://turoyt.github.io/rustycrew/demo/"><picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/app-dark.webp">
    <img src="assets/readme/app-light.webp" alt="RustyCrew. On a phone, an agent asks before it runs a command. On the desktop beside it, the diff of what it changed after the approval, and the tests below. The projects are made up." width="1000">
  </picture></a>
</h1>

<p align="center">
  <b>An unofficial, lighter T3 Code in Rust, without telemetry.</b><br>
  It runs Claude Code, Codex and other coding agents on your own machine. You answer them from a browser, a desktop window or a paired phone.
</p>

<p align="center">
  <b><a href="https://turoyt.github.io/rustycrew/demo/">Try the demo in your browser</a></b>, with made-up projects and no agent behind it
</p>

<p align="center">
  <a href="https://turoyt.github.io/rustycrew/">Site</a> |
  <a href="docs/guide/">Guide</a> |
  <a href="#install">Install</a> |
  <a href="#build-and-run">Build it</a> |
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

<p align="center">
  <a href="https://github.com/TuroYT/rustycrew/actions/workflows/ci.yml"><img src="https://github.com/TuroYT/rustycrew/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue" alt="MIT licence"></a>
</p>

RustyCrew is an unofficial port of [T3 Code](https://github.com/pingdotgg/t3code) to Rust. It is
not affiliated with T3 Tools and is not endorsed by them. The server is written in Rust, and so
is the web client, which is compiled to WebAssembly.

On Linux the desktop app is one file of 39 MB. T3 Code 0.1.16 takes 723 MB there, 288 of them for
Electron, the browser and the Node that it brings along. RustyCrew uses the web view of the system
instead: WebKitGTK, a package of 145 MB that other programs share.

RustyCrew has no code for telemetry. T3 Code sends usage events by default, without your prompts,
the responses or the contents of files, and lets you turn them off:
[its page on telemetry](https://github.com/pingdotgg/t3code/blob/main/docs/user/telemetry.md).

T3 Code does more. It has access through its own cloud with no server to set up, an app
for iOS in the App Store, and support of its own for more agents.
[What is missing here](docs/guide/differences-from-t3-code.md)

**Status: early, version 0.4.5.** Much of the program was written in December 2026, so expect bugs.

## What it does

- Projects and threads, with approvals, questions, plans and a message queue.
- Claude Code, Codex, OpenCode, Gemini CLI, GitHub Copilot, and any other agent that speaks the
  [Agent Client Protocol](https://agentclientprotocol.com). You install and sign in to the
  agents yourself.
- One git worktree per thread if you want it, a diff for each turn, and revert.
- A terminal, a file editor, search in project files, commits and GitHub pull requests.
- A browser beside the conversation, for you and the agent. It uses the Chrome, Chromium, Edge or Brave
  that you have.
- Scheduled prompts, and token usage per agent and per model.
- Dictation through your own OpenRouter key, off until you save one.
- Past sessions of Claude Code and Codex, imported from your terminal and continued.
- The subagents and workflows that an agent starts, each with its state and what it does.
- The projects, agents, settings and shortcuts of T3 Code, imported after a preview.
- Pairing, to open the same threads from a phone or another computer on your network.
- Away from home: a relay you host yourself, an Android app, and one for iPhone and iPad that you build yourself.

## State of each platform

| | Server and command line | Desktop window | Notes |
|---|---|---|---|
| Linux | Developed and used here | Tried by hand | |
| macOS | Tested on GitHub's machines only | Compiled only, never run | A program that an agent starts in a session of its own (`setsid`), or that keeps running after its terminal shell exited, is not stopped with its owner |
| Windows 10 (1809) and 11 | Native, without WSL; tested on GitHub's machines only | Tested on GitHub's machines only | Needs [Git for Windows](https://git-scm.com), because Claude Code runs its commands in its Bash |
| Android app | | | Tried on emulators with Android 16 and 17, not on a real phone: [android/README.md](android/README.md) |
| iPhone and iPad app | | | Runs in the simulator of GitHub's machines only. No notifications, and no file to install: [docs/IOS.md](docs/IOS.md) |
| RustyCrew Connect | A container for Linux, as a ready image or built from source | | Access from anywhere through a server you host yourself or one that somebody opens to you: [docs/CONNECT.md](docs/CONNECT.md) |

## Install

| System | How |
|---|---|
| Windows 10 (1809) and 11 | Run `rustycrew-…-setup.exe` from the [latest release](https://github.com/TuroYT/rustycrew/releases/latest). It needs no administrator. |
| Linux, desktop window | Unpack `rustycrew-desktop-….tar.gz` from the [latest release](https://github.com/TuroYT/rustycrew/releases/latest), put the program where it can stay, and run `rustycrew-desktop --add-to-menu`. It needs GTK 3 and WebKitGTK 4.1. |
| Android 12 or later | Open `rustycrew-…-android.apk` from the [latest release](https://github.com/TuroYT/rustycrew/releases/latest) on the phone, and allow your browser to install apps. In a new release it can arrive a few minutes after the other files. |
| iOS 18 or later | Build it on a Mac, with a free Apple account: [ios/README.md](ios/README.md). |
| Arch Linux | From the [AUR](https://aur.archlinux.org): `yay -S rustycrew-desktop-bin` for the window, `yay -S rustycrew-bin` for the server and command line. |
| Linux and macOS, server and command line | `curl -fsSL https://raw.githubusercontent.com/TuroYT/rustycrew/main/scripts/install.sh \| sh` |

The Linux programs need glibc 2.35 or newer. The Windows programs are not signed, so SmartScreen may
warn: choose **More info**, then **Run anyway**. Each release has a `SHA256SUMS` file, and
`gh attestation verify FILE --repo TuroYT/rustycrew` tells whether GitHub built a file from this source.
The install scripts ask it themselves when the GitHub CLI is there and signed in.

You also need at least one agent, installed and signed in, such as Claude Code.

## Build and run

To build it from the source you need:

- Git, and [rustup](https://rustup.rs), which fetches the Rust version that the repository asks for.
- A C compiler, and on Linux for x86_64 the linker `lld`. On Debian and Ubuntu:
  `sudo apt install build-essential lld`. The [guide](docs/guide/getting-started.md) has the other systems.
- [Trunk](https://trunkrs.dev), which builds the web client: `cargo install --locked trunk`.
- For pull requests, the GitHub CLI, `gh`.

```sh
git clone https://github.com/TuroYT/rustycrew
cd rustycrew/crates/web && trunk build --release && cd ../..
cargo build --release -p rustycrew
target/release/rustycrew
```

The first build compiles more than 500 libraries and can take many minutes. The last line starts
the server and opens the browser. While it runs, in a second terminal in the same folder:

```sh
target/release/rustycrew doctor    # checks what is installed on the machine
target/release/rustycrew pair      # prints a link and a QR code for another device
```

The result is one file. Copy it to a folder of your `PATH`, such as `~/.local/bin`, to call it
`rustycrew` as the guide does.

To keep the server running in the background, `rustycrew service install` sets up a systemd
user service on Linux, a launchd agent on macOS or a scheduled task on Windows, none of which
needs an administrator (`--dry-run` shows what it would do).

The desktop window is a program of its own. Build it after the web client, with
`cargo run --release -p rustycrew-desktop`. On Linux it needs the development files of GTK 3,
WebKitGTK 4.1 and D-Bus (macOS and Windows need nothing more):

- Debian and Ubuntu: `sudo apt install libgtk-3-dev libwebkit2gtk-4.1-dev libdbus-1-dev`
- Fedora: `sudo dnf install gtk3-devel webkit2gtk4.1-devel dbus-devel`
- Arch: `sudo pacman -S --needed gtk3 webkit2gtk-4.1 dbus`

On Linux, `target/release/rustycrew-desktop --add-to-menu` adds it to your applications menu. The
other options are in the [guide](docs/guide/desktop-window.md).

## Security in short

RustyCrew runs commands with your rights, so access to it is access to your machine. It
listens on 127.0.0.1 unless you ask otherwise. Another device needs a pairing code that
works once and expires after 15 minutes. The agents are not sandboxed by RustyCrew.

There is no telemetry, and the server downloads no list of models. By itself it makes one request on
the internet: when it starts, then once a day, it asks GitHub whether a newer RustyCrew is out. Turn that off in
**Settings > About**. If you link it to a RustyCrew Connect server, it also connects to that one.
Two more features call out, both off until you turn them on:
[dictation](docs/guide/dictation.md) sends what you say to OpenRouter when you press the microphone,
and [Claude rate limit resets](docs/guide/usage.md#rate-limit-resets) ask `api.anthropic.com` when
you check for them or use one. The agents do send your messages to the company that runs their model.
[The guide](docs/guide/security.md) says what leaves the computer and what is stored. To report a
vulnerability, read [SECURITY.md](SECURITY.md).

## Contributing

Bug reports, questions and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md).
Please follow the [code of conduct](CODE_OF_CONDUCT.md). The crates and the rules between them
are in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Licence and origin

[MIT](LICENSE). The features, their places and parts of the behaviour come from
[T3 Code](https://github.com/pingdotgg/t3code), which is MIT too. [NOTICE](NOTICE) has the
licences of T3 Code, the Lucide icons and the fonts, and says whose marks the agent logos
are. Every release archive will carry `THIRD_PARTY_LICENSES.txt`, the licences of the Rust
crates inside the program.
