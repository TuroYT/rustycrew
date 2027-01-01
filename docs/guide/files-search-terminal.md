---
title: Files, search and terminal
description: Read and edit project files, search in them, and run commands next to the conversation.
group: Work
order: 13
---

# Files, search and terminal

These work in the folder of the open thread: its worktree if it has one, else the project folder.

The right panel holds files, diffs, terminals, [web pages](browser.md) and the pull request as tabs. Its **+** button
adds one. In an empty panel, the letters `T`, `B`, `F`, `D`, `C` and `P` open them.

## Files

**Files** shows the tree of the folder. `Ctrl+P` (**Go to file**) finds a file by a part of its
name. `main.rs:12` goes to line 12.

A text file can be edited in place, up to 2 MiB. Edits save on their own. `Tab` indents, and
`Shift+Tab` leaves the text. Files in `.git` cannot be saved.

Pictures, videos and sounds open in the same panel, from the tree or from a file name in a message.
Press a picture to see it larger. Videos do not start by themselves. Which formats play depends on
the browser or the [desktop window](desktop-window.md). When one cannot be shown, the page says so.
On the server's own computer, **Open in system app** hands it to the usual program. SVG files are
shown as pictures without running their scripts.

Through [Connect](pairing.md) and in the Android app, a file is loaded whole, so only files up to
20 MB are shown. Read-only devices see no files.

If an agent changes a file while you edit it, the page says "The file changed on disk while you
were editing it. Saving replaces that change." You then choose **Compare**, **Save anyway** or
**Drop my changes**.

Select lines and choose **Comment on the selected lines** to send them to the agent with a
remark. In the message field, `@` mentions a file without opening it.

## Open it in your editor

The thread details have a button for the editors found on the computer, **Open in Visual Studio
Code** for instance. It is there only when the browser runs on the same computer as the server.

## Search in the project

`Ctrl+Shift+F` searches the text of the files. It can match the case, whole words or a regular
expression. Files that git ignores are left out. A search stops after 5 seconds or 500 matches
and says so when it was cut.

To search in the conversation, press `Ctrl+F`.

## Terminal

`Ctrl+J` opens a terminal at the bottom, in the folder of the thread. It runs your own shell, or
the one written in **Settings > General**. It can be split into up to four parts.

Terminals run on the server. They go on when you close the page, and their recent output is
there again when you come back. They end with the server.

Select text in a terminal and choose **Add to chat** to give it to the agent.

## Project actions

An action is a command you run often, such as `npm test`. Add one with **Add project script** in
the thread details, or in **Settings > Projects > Edit actions**. It gets a button in the thread
details, and runs in a terminal.

Each action has an icon, and can have a shortcut: click the field in the dialog and press the keys.
They need `Ctrl`, `Alt` or `Cmd`, unless it is a function key. The shortcut works while a thread of
the project, or a new one, is on screen, but not in a terminal or in a page of the
[built-in browser](browser.md). If a command uses the same keys, the action wins.
