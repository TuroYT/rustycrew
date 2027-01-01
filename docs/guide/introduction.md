---
title: What RustyCrew is
description: An unofficial, lighter T3 Code in Rust, without telemetry. It runs coding agents on your computer, and you steer them from a web page.
group: Start
order: 1
---

# What RustyCrew is

RustyCrew is an unofficial port of [T3 Code](https://github.com/pingdotgg/t3code) to Rust. It takes
less room than the original, has no telemetry, and does less. It is not affiliated with T3 Tools and
is not endorsed by them. [Differences from T3 Code](differences-from-t3-code.md) says what each of
the two has.

It runs coding agents such as Claude Code and Codex on your computer and shows their
work in a browser. You write to them there, approve or refuse what they want to do, read
their changes and commit them. A paired phone or another computer shows the same threads.

You can [install it](getting-started.md) on Linux, macOS or Windows, or build it from source.

## The parts

- **The server** is one program, `rustycrew`. It starts the agents, runs git and terminals,
  and keeps the conversations in a database in your data folder.
- **The web client** is a page that the server sends to your browser. It is compiled into
  the program, so there is nothing else to install or to host.
- **The agents** are programs you install and sign in to yourself. RustyCrew starts them
  the way you would in a terminal, with your account and your configuration.

An optional [desktop window](desktop-window.md) shows the same page outside of the browser. There are
also an [Android app](pairing.md#with-the-android-app), one for
[iPhone and iPad](pairing.md#with-the-iphone-and-ipad-app), and a [relay to host
yourself](pairing.md#from-anywhere-without-tailscale), for when you are away.

Closing the page does not stop an agent. Stopping the server does.

## The words used in this guide

| Word | Meaning |
|---|---|
| Project | A folder on the computer that runs the server, usually a git repository. |
| Thread | One conversation with an agent, in the folder of a project. |
| Turn | Your message and all the work the agent does until it stops. |
| Checkout | The project folder itself, with the branch that is checked out there. |
| Worktree | A second folder of the same git repository, with a branch of its own. A thread can have one. |
| Provider | The name of an agent in the settings: Claude Code, Codex, OpenCode, Gemini CLI, GitHub Copilot, or one you add. |
| Device | A browser, a phone or a window that was paired with the server. |

## Where to go next

- [Build it and start it](getting-started.md)
- [Open a project and send a first message](first-thread.md)
- [What it can do to your computer](security.md), before you let another device in
