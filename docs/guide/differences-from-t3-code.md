---
title: Differences from T3 Code
description: What was carried over from T3 Code, what was not, and what is new here.
group: Help
order: 41
---

# Differences from T3 Code

RustyCrew carries [T3 Code](https://github.com/pingdotgg/t3code) over to Rust: the server and the
web client are written anew. The features, their places and the shortcuts follow the original; the look,
the name and the icon are our own. It is made without T3 Tools. T3 Code goes on changing, so this page
is about the versions we compared, in December 2026.

## The same idea, built differently

| | RustyCrew |
|---|---|
| Server | One Rust program with the web client inside. It needs no Node. |
| Web client | Rust compiled to WebAssembly |
| Data | Its own SQLite database. [Projects, agents and settings of T3 Code](#bring-your-setup-over) can be imported. Its conversations cannot, but past sessions of Claude Code and Codex can. |
| Desktop window | The web view of the system |
| Codex with **Auto-accept edits** | Commands still ask. In T3 Code they run in the sandbox of Codex without a question. |

## Done differently

- Keeping the computer awake: it is held while an agent works and half a minute more, not while a
  thread waits for you or while checks of a pull request run.
- New versions: on a computer you are told that one is out, with a link to it. It is not downloaded
  or installed for you.

## Not here

- An app in the App Store. Ours for [iPhone and iPad](pairing.md#with-the-iphone-and-ipad-app) has to be built with
  a Mac, was never used on a real device, and has no notifications. The one
  [for Android](pairing.md#with-the-android-app) comes with each release, and was tried on emulators only. Any phone
  can use the web page.
- Access from anywhere through T3's cloud. In its place there is RustyCrew Connect, a relay that you
  host on a server of your own. [Tailscale or a reverse proxy](pairing.md) work as well.
- In the [built-in browser](browser.md): recordings, cookies of your own browser, several profiles and a
  floating window.
- Workflows of its own, and visual replies made by tools. The workflows and subagents that Claude Code
  starts are shown.
- In PDF files: searching and selecting their text.
- Pictures of websites in replies: they stay links.
- Terminal links to files outside the folder of the thread.
- Issue trackers such as Jira and Linear, and secret managers. An agent can still
  [ask you for a secret](threads.md#secrets) outside the conversation.
- Pull requests on other hosts than GitHub. On GitHub you can [merge, review and check out](changes-and-git.md#merge-and-review-a-pull-request)
  from RustyCrew; merging later by itself, closing, marking as ready and resolving remarks are done on the site.
- Guest links to one thread.
- Themes with your own colours or CSS.
- Dedicated support for more agents than Claude Code and Codex. Others work if they speak the
  Agent Client Protocol, with [fewer possibilities](agents.md).
- For [GitHub Copilot](agents.md#github-copilot): its usage limits, signing in from the page, branching
  and rewinding its own conversation, and lines for its sub-agents.
- Projects made of several repositories.

If you miss one, look in the [issues](https://github.com/TuroYT/rustycrew/issues) and open one if
nobody has asked for it.

## Bring your setup over

Open **Settings > General > Import from T3 Code** and press **Preview**. Untick what you do not want, then
press **Import**. It takes projects, agents, settings and keyboard shortcuts. The shortcuts of project
actions do not come along: set them again in **Settings > Projects > Edit actions**. The files of T3 Code are
never changed. Values marked as secret are not read: type them again in **Settings > Providers**. MCP servers are
not imported: add them in **Settings > MCP & skills**.

RustyCrew asks whether you trust the folders that become projects.

In a terminal, `rustycrew import-t3-code` shows the preview and `--yes` imports, except for what belongs
to the browser. New projects also need `--trust-folders`. Only the computer that RustyCrew runs on can import.

## Bugs

A bug in RustyCrew is ours. Please do not report it to T3 Code, even if the same screen
exists there.
