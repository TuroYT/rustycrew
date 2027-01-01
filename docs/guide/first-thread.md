---
title: First project and first thread
description: Bring in a folder, choose an agent and send the first message.
group: Start
order: 3
---

# First project and first thread

This page starts where [Build and first start](getting-started.md) ends: the page is open in
your browser and at least one agent is installed.

## The first visit

The first time a device opens a server without any project, RustyCrew shows which agents it
found: Claude Code, Codex, OpenCode, Gemini CLI and GitHub Copilot. One that is missing has a **Set up**
button, one that is signed out has **Sign in**. Both show what to run in a terminal on the
computer of the server. Do that, then press **Check again**. One agent that says **Ready** is
enough. **Start without an agent** lets you look around first.

As soon as an agent is ready, **Find my projects** appears below. It reads the session history
of Claude Code and Codex and the usual folders for code in your home, and lists the git
repositories it finds. Nothing is changed on disk. Tick the ones you want, then press the
button at the bottom, **Import 2 projects and start** for instance. **Also bring in their
conversations of the last 30 days** imports your past sessions with them.

## Add a project by hand

Open the command palette with `Ctrl+K` (`Cmd+K` on a Mac) and choose **Add project**:

- **Local folder** adds a folder that exists. Type its path or go through the list.
- **New project** makes a folder with an empty git repository in it.
- **GitHub repository** clones `owner/name`.
- **Git URL** clones any address that git understands.

A clone runs with your own git, so private repositories work if they work in your terminal.

### Do you trust this folder?

RustyCrew asks this before it adds a folder that is not a project yet, a fresh clone included. The
settings in a folder can name programs that git and the agents start by themselves, so a folder
from somebody else could run something just by being opened. Say **Trust and add** if you know
where it comes from.

With **Do not add**, the folder stays as it is on the disk and RustyCrew starts nothing in it.
[Security](security.md#folders-you-did-not-make) has the details.

A folder without git can be a project too. Such a project has no diffs, no worktrees, and no
way to restore files when you go back in a conversation.

## Write the first message

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/new-thread-dark.webp">
  <img src="images/new-thread-light.webp" alt="The new thread screen: a message field with the agent and model below it, and under it the workspace, the branch and the permission mode">
</picture>

Look at four things around the message field before you send:

1. **The project** is in the title, "What should we build in …?". Click its name to change it.
   **or start without a project** gives the thread an empty folder of its own.
2. **The model**, next to the send button, chooses the agent too. The same menu has the
   reasoning effort and **Plan first**.
3. **Where it works**, under the field: **Current checkout** is the project folder, **New
   worktree** is a separate folder with a new branch.
4. **The permission mode**, under the field. **Supervised** asks you before commands and file
   changes, and is where you start unless you changed the settings.

Press `Enter`. `Shift+Enter` starts a new line.

## While it works

The answer appears as the agent writes it, with one line for each command it runs and each
file it changes. When it needs you, a card with **Decline** and **Approve** appears at the end of
the conversation, and the thread is marked **Approval** in the sidebar.

When it ends, the last line of the turn says how many files changed. Click it to read the
diff. From there: [Threads](threads.md) for the conversation, [Changes and
git](changes-and-git.md) for the commit.
