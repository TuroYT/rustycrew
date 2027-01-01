# Documentation

## To use RustyCrew

Start with [Build and first start](guide/getting-started.md).

| Start | |
|---|---|
| [What RustyCrew is](guide/introduction.md) | The parts, and the words used here |
| [Build and first start](guide/getting-started.md) | From a clone to the open page |
| [First project and first thread](guide/first-thread.md) | The first message to an agent |

| Work | |
|---|---|
| [Threads](guide/threads.md) | Permissions, approvals, plans, the queue, going back |
| [Agents](guide/agents.md) | Claude Code, Codex, OpenCode, Gemini CLI, GitHub Copilot and others |
| [Changes and git](guide/changes-and-git.md) | Worktrees, diffs, commits, pull requests |
| [Files, search and terminal](guide/files-search-terminal.md) | |
| [The built-in browser](guide/browser.md) | Pages next to the conversation, shared with the agent |
| [Scheduled tasks](guide/schedules.md) | Prompts at a set time |
| [Usage](guide/usage.md) | Limits, tokens, estimated cost |

| Set up | |
|---|---|
| [Pair a phone or another computer](guide/pairing.md) | Local network, Tailscale, HTTPS, read-only devices |
| [Background service](guide/background-service.md) | Without a terminal, started with your session |
| [Desktop window](guide/desktop-window.md) | |
| [Windows and macOS](guide/windows-and-macos.md) | What differs, what was tested |
| [Settings and data folder](guide/settings-and-data.md) | |
| [Update, back up, remove](guide/update-backup-remove.md) | |

| Reference and help | |
|---|---|
| [Keyboard shortcuts](guide/keyboard-shortcuts.md) | |
| [Command line](guide/command-line.md) | |
| [Tools for agents](guide/agent-tools.md) | |
| [Security](guide/security.md) | |
| [Troubleshooting](guide/troubleshooting.md) | By message and by symptom |
| [Differences from T3 Code](guide/differences-from-t3-code.md) | |
| [Questions](guide/faq.md) | |

## To change RustyCrew

| | |
|---|---|
| [CONTRIBUTING.md](../CONTRIBUTING.md) | What to install, how to test, how to send a change |
| [ARCHITECTURE.md](ARCHITECTURE.md) | The crates, the path of a message, how to add a call or an agent, how to debug |
| [WEB.md](WEB.md) | The web client |
| [DESIGN.md](../DESIGN.md) | Colours, sizes, wording |

The relay to host yourself and the apps: [CONNECT.md](CONNECT.md), [ANDROID.md](ANDROID.md) and [IOS.md](IOS.md),
with how they work, how to deploy them and what was tested.

## How the guide is made

Each page of `guide/` starts with its title, description, group and order, which the site uses for its
menu. Links between pages are relative and end in `.md`, so that they work on GitHub too. Parts between
`<!-- generated: … -->` and `<!-- end of … -->` are written by the tests:
[ARCHITECTURE.md](ARCHITECTURE.md#debug) says how. Do not edit them by hand.
