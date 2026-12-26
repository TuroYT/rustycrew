---
title: Background service
description: Keep the server running without a terminal, and start it with your session.
group: Set up
order: 21
---

# Background service

Stop a server you started by hand, then run:

```sh
rustycrew service install
```

```text
RustyCrew runs in the background and starts with your session.
Logs are in /home/sam/.local/share/rustycrew/logs.
Run `rustycrew pair` to let a browser in.
```

It needs no administrator. `--dry-run` shows the file and the commands without running them.

| System | What it sets up |
|---|---|
| Linux | A systemd user service, `~/.config/systemd/user/rustycrew.service`, started again 5 seconds after a crash |
| macOS | A launchd agent, `~/Library/LaunchAgents/dev.rustycrew.server.plist` |
| Windows | A scheduled task that starts at logon and is tried again every minute |

A Linux without systemd has no service here. Start `rustycrew serve --no-open` with the service
manager you have.

## Options

The options of `rustycrew` work here too and are kept in the service:

```sh
rustycrew service install --host 0.0.0.0 --port 4600
```

To change them, install again: this replaces the service and restarts it. Two other things are
kept as they are at that moment:

- **The place of the program.** If you move it, install again.
- **Your `PATH`.** If you install an agent in a new folder and the server does not find it,
  install the service again from a terminal where the agent works.

## After you log out

On Linux, systemd ends your services when your last session closes. To keep the server on a
computer without a screen:

```sh
loginctl enable-linger
```

On Windows, the task needs you to be logged on.

## See and remove it

```sh
rustycrew service status
rustycrew service uninstall
```

Removing the service stops the server and keeps your data.

If it says "the service was installed but does not answer", run `rustycrew serve` with the same
options in a terminal. It prints the reason.
