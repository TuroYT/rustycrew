---
title: Differences from T3 Code
description: What was carried over from T3 Code, what was not, and what is new here.
group: Help
order: 41
---

# Differences from T3 Code

RustyCrew carries [T3 Code](https://github.com/pingdotgg/t3code) over to Rust: the server and the
web client are written anew. The features, their places and the shortcuts follow the original; the look,
the name and the icon are our own. It is made without T3 Tools. T3 Code goes on changing, so this page is about the versions we compared, in
December 2026.

## The same idea, built differently

| | RustyCrew |
|---|---|
| Server | One Rust program with the web client inside. It needs no Node. |
| Web client | Rust compiled to WebAssembly |
| Data | Its own SQLite database. Projects and conversations of T3 Code are not imported, but **Find my projects** can find the same folders, and past sessions of Claude Code and Codex can be imported. |
| Desktop window | The web view of the system |

## Not here

- An app for iOS. There is one for Android, which you build yourself for now and which was tried on
  emulators only. Any phone can use the web page.
- Access from anywhere through T3's cloud. In its place there is RustyCrew Connect, a relay that you
  host on a server of your own. [Tailscale or a reverse proxy](pairing.md) work as well.
- The built-in browser and what depends on it.
- Voice input.
- Workflows, and visual replies made by tools.
- Issue trackers such as Jira and Linear, and secret managers.
- Pull requests on other hosts than GitHub.
- Guest links to one thread.
- Themes with your own colours or CSS.
- Dedicated support for more agents than Claude Code and Codex. Others work if they speak the
  Agent Client Protocol, with [fewer possibilities](agents.md).
- Projects made of several repositories.

If you miss one, look in the [issues](https://github.com/TuroYT/rustycrew/issues) and open one if
nobody has asked for it.

## Bugs

A bug in RustyCrew is ours. Please do not report it to T3 Code, even if the same
screen exists there.
