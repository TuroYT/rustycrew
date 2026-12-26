---
title: Windows and macOS
description: What is different from Linux, and what has been tested on each system.
group: Set up
order: 23
---

# Windows and macOS

RustyCrew is written and used on Linux.

## Windows

The server runs natively on Windows 10 (1809 or later) and 11, without WSL. It has been tested on
GitHub's Windows machines only, not yet by someone who works with it all day. Please
[tell us](https://github.com/TuroYT/rustycrew/issues) what breaks.

- Install [Git for Windows](https://git-scm.com). RustyCrew needs its `git`, and Claude Code runs
  commands in its Bash. `rustycrew doctor` says whether both were found.
- Terminals use PowerShell or the shell written in **Settings > General**.
- The data folder is `%LOCALAPPDATA%\rustycrew`.
- `Ctrl+C` stops the server and everything it started. If the server crashes, Windows ends its
  agents and terminals too.
- Snapshots of a turn leave junctions out. If a revert finds one in its way, it stops and says so.
- The [desktop window](desktop-window.md) works on Windows too. The installer needs no administrator, and
  removing RustyCrew keeps your data in `%LOCALAPPDATA%\rustycrew`.
  Download the installer from the [latest release](https://github.com/TuroYT/rustycrew/releases/latest). It is not signed, so SmartScreen may warn:
  choose **More info**, then **Run anyway**.

A project inside WSL works best with a server that runs inside WSL too, built as on Linux.

## macOS

The server is tested on GitHub's macOS machines. The desktop window is compiled there but has
never been run.

- `Cmd` takes the place of `Ctrl` in most shortcuts.
- A program that an agent started in a session of its own, or that keeps running after the shell
  of its terminal ended, is not stopped with its owner. Look for it in Activity Monitor. On
  Linux, RustyCrew finds and stops these.
- macOS may ask whether the program may use folders such as Documents, or may be reached from
  the network. The agents run with what you allow there.
