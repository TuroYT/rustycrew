---
title: Update, back up, remove
description: Build a newer version, save your data, and take RustyCrew off a computer.
group: Set up
order: 25
---

# Update, back up, remove

## Update

There is no automatic update. RustyCrew tells you when a newer release is out, once, and
**Settings > About** shows it with a button to look now. It asks GitHub when it starts, then once a day, which
**Look for new versions** on the same page turns off. To update, run the new installer on Windows, or the install line of
[Install and first start](getting-started.md) on Linux and macOS. From source, in its folder:

```sh
git pull
cd crates/web && trunk build --release && cd ../..
cargo build --release -p rustycrew
```

Then stop the server and start the new program. Working agents stop with the old one, so wait
until they are done. If you copied the program to `~/.local/bin`, copy the new one there:

```sh
rustycrew service uninstall                    # only with the background service
cp target/release/rustycrew ~/.local/bin/
rustycrew service install                      # the same options as the first time
```

Then reload the page. One that is older than the server says "This page and RustyCrew do not
match".

A newer version may change the database at its first start. An older program refuses it
afterwards: "the database was written by a newer RustyCrew". Make a backup before you update if
you may want to go back.

After a restart, a turn that was running is marked as interrupted. RustyCrew then goes on with
those threads by itself, one after the other, unless you turned off **Resume after a restart** in
**Settings > Threads**. [After a restart](threads.md#after-a-restart) says which ones wait for you.

## Back up

Stop the server, then copy the [data folder](settings-and-data.md):

```sh
rustycrew status        # shows the folder
cp -a ~/.local/share/rustycrew ~/rustycrew-backup
```

The copy also holds the [secrets](threads.md#secrets) you gave to agents in the last 24 hours. Delete
`secrets/` in it if it goes to another place.

Copy it while the server is stopped: a copy of a database in use can be broken. To restore, stop
the server and put the folder back.

The paths of your projects are stored in full. On another computer, or under another user name,
the conversations open, but the projects have to be at the same place.

## Remove

```sh
rustycrew service uninstall       # if you installed the service
rm ~/.local/bin/rustycrew
rm -r ~/.local/share/rustycrew    # conversations, attachments and worktrees
```

Look into `worktrees/` before the last command: changes there that were not committed are lost.
Conversations also exist in the agents' own folders, which this does not touch.

In each project, git still knows the removed worktrees and keeps the snapshots. To clean them:

```sh
git worktree prune
git for-each-ref --format='delete %(refname)' refs/rustycrew/ | git update-ref --stdin
```

Branches that start with `crew/` are yours to keep or delete.
