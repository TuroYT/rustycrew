---
title: Troubleshooting
description: Messages of the program and of the page, what causes them, and what to do.
group: Help
order: 40
---

# Troubleshooting

Start with `rustycrew doctor`. It names what is missing on the computer.

## The server does not start

| What you read | What to do |
|---|---|
| `RustyCrew is already running on this data folder, at …` | One server is enough. Open that address, or run `rustycrew pair`. |
| `another program uses this port, choose one with --port` | `rustycrew --port 0` takes a free one. |
| `ports below 1024 need special rights` | Take a higher port. |
| `Windows keeps this port for something else, choose one with --port` | Take another port. |
| `the database was written by a newer RustyCrew` | You started an older program than last time. Build the newer one again. |
| `Not running (data folder …).` | The answer of `rustycrew status`. If you started the server with `--home`, give the same folder here. |

## The page does not open or stays empty

| What you read | What to do |
|---|---|
| `The server runs, but its web client was not built` | Run `trunk build --release` in `crates/web`, then `cargo build --release -p rustycrew`. |
| `RustyCrew does not answer` | The server is stopped, or the network is down. The page goes on by itself when it answers. |
| `Reconnecting to the server` | The same, while a page is open. What you typed is kept. |
| `This page and RustyCrew do not match` | One of them was updated. Press **Reload the page**. |
| `This host name is not accepted. Start RustyCrew with --allow-host to add it.` | You use a name instead of an address. `rustycrew --allow-host NAME` accepts it. |
| `This request comes from another site.` | A reverse proxy changes the `Host` header. Make it pass the original one. |

## Pairing fails

| What you read | What to do |
|---|---|
| `The code is wrong, already used or expired. Create a new one.` | Codes work once, for 15 minutes. Run `rustycrew pair` again. |
| `Too many wrong codes. Try again in … min.` | Wait, or use a new and correct code: a valid one always works. |
| `This device is not paired.` | Its session was revoked, or the browser deleted its cookies. Pair it again. |
| `This link only works on this machine.` | The server listens on `127.0.0.1`. See [Pair a phone](pairing.md). |
| The phone loads for a long time, then gives up | A firewall blocks the port, or the phone is on another network, such as a guest Wi-Fi. |
| `This device can only watch.` | It was paired as read-only. Pair it again with full access. |

## An agent does not work

The messages of agents are in [Agents](agents.md#when-an-agent-does-not-work). The most common
one is an agent that works in your terminal and is "not installed or not on PATH" here. The
server only knows the `PATH` of the moment it was started, and the background service the one of
the moment it was installed. Give the full path in **Settings > Providers**, or start the server
again from a terminal where the agent works.

| What you see | What to do |
|---|---|
| The thread shows **Approval** and nothing moves | The agent waits for you. Open the thread and answer. |
| Messages stay above the field and are not sent | The queue is paused, which happens after a stop, and after a restart for threads that do not resume by themselves. Press **Resume**. |
| The turn was interrupted | The server was stopped while the agent worked. Send a message to go on. |
| A new skill or MCP server is missing | **Restart the agent** in the menu of the thread's title. |

## The computer falls asleep while agents work

**Keep the computer awake** in **Settings > General** says under the switch what is wrong, and the log
of the server gives the system's own words.

- Linux needs `systemd-inhibit`. Over SSH, or in a service of a user who is not logged in, the system
  may refuse to let a program block sleep.
- Closing the lid of a laptop, or asking for sleep yourself, may still put it to sleep.
- A server inside WSL cannot keep Windows awake. Run the Windows version instead.

## Git and pull requests

See [When it refuses](changes-and-git.md#when-it-refuses).

- **There is no commit button**: right-click the thread details and tick **Git actions**.
- **A turn shows no diff**: the folder has no git repository, or no file changed that git
  follows.
- **The worktrees take much disk space**: each has its own copy of the files and of folders such
  as `node_modules` or `target`. Delete finished threads with **Delete with worktree**.

## Notifications do not come

They need HTTPS or `localhost`, and the permission of the browser. Turn them on in
**Settings > General** on each device.

## The background service

| What you read | What to do |
|---|---|
| `a server already runs on this data folder. Stop it first` | Press `Ctrl+C` where you started it, then install again. |
| `the service was installed but does not answer. Look in …` | Run `rustycrew serve` with the same options in a terminal to see the reason. |
| `It stops when you log out. To keep it running, use loginctl enable-linger.` | Do so if the computer should serve while you are logged out. |

## Report a bug

Open an [issue](https://github.com/TuroYT/rustycrew/issues) with what you did and what you saw.
**Settings > About > Copy details for a bug report** has the versions and the system. The logs
are in the `logs` folder of the [data folder](settings-and-data.md). Read both before you post
them: logs can contain names of folders and projects.
