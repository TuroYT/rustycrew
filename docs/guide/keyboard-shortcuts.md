---
title: Keyboard shortcuts
description: Every command that can have a shortcut, and how to change it.
group: Reference
order: 30
---

# Keyboard shortcuts

On a Mac, read `Cmd` for `Ctrl` in the tables, unless you see otherwise in the menus.

To change one, open **Settings > Keybindings**, click the command and press the keys. The page
warns when another command uses them. Your changes are kept by the server and apply to all
devices.

In a browser tab, the browser keeps `Ctrl+N`, `Ctrl+T`, `Ctrl+W` and `Ctrl+1` to `Ctrl+9` for
itself. Use the second shortcut of the command where there is one, set another, or use the
[desktop window](desktop-window.md).

Unless a note says otherwise, a shortcut works everywhere but in a terminal and in a page of the
[built-in browser](browser.md), which get the keys first.

<!-- generated: shortcuts -->

### General

| Action | Shortcut |
|---|---|
| Open the command palette | `Ctrl+K` (also in a terminal and a web page) |
| Open settings | `Ctrl+,` |
| Open usage | `Ctrl+U` |
| Open scheduled tasks | none |
| Open pull requests | none |
| Choose a theme | `Ctrl+Alt+A` |
| Switch between light, dark and system theme | `Ctrl+Alt+Shift+A` |
| Close settings or usage | `Esc` (with settings or usage open) |

### Layout

| Action | Shortcut |
|---|---|
| Show or hide the sidebar | `Ctrl+B` |
| Search in the sidebar | none |
| Go to the next area | `F6` (also in a terminal and a web page) |
| Go to the previous area | `Shift+F6` (also in a terminal and a web page) |
| Go back | `Ctrl+[` |
| Go forward | `Ctrl+]` |
| Show or hide the right panel | `Ctrl+Alt+B` (also in a terminal and a web page) |
| Maximize the right panel, or restore it | `Ctrl+Alt+E` (with the right panel open, also in a web page) |
| Open something in the right panel | `Ctrl+T` (with the right panel open, also in a web page), `Alt+T` (with the right panel open, also in a web page) |
| Close the tab of the right panel | `Ctrl+W` (with the right panel open, also in a web page), `Alt+X` (with the right panel open, also in a web page) |
| Reopen the last closed tab | `Ctrl+Shift+T` (with the right panel open, also in a web page), `Alt+Shift+T` (with the right panel open, also in a web page) |
| Show or hide changes | `Ctrl+D` |
| Show or hide files | none |
| Show or hide the crew | none |
| Show or hide the thread details | `Ctrl+Shift+B` |

### Project

| Action | Shortcut |
|---|---|
| Go to a file | `Ctrl+P` |
| Search in the project's files | `Ctrl+Shift+F` |
| Add a project | none |
| Import Claude sessions | none |

### Terminal

| Action | Shortcut |
|---|---|
| Show or hide the terminal | `Ctrl+J` (also in a terminal and a web page) |
| Open a new terminal | `Ctrl+N` (in a terminal), `Alt+N` (in a terminal) |
| Split the terminal side by side | `Ctrl+D` (in a terminal) |
| Split the terminal top and bottom | `Ctrl+Shift+D` (in a terminal) |
| Close the terminal | `Ctrl+W` (in a terminal), `Alt+X` (in a terminal) |
| Next terminal | `Ctrl+Alt+]` (in a terminal) |
| Previous terminal | `Ctrl+Alt+[` (in a terminal) |

### Threads

| Action | Shortcut |
|---|---|
| New thread | `Ctrl+N`, `Alt+N`, `Ctrl+Shift+O` |
| New thread in this project | `Ctrl+Shift+N`, `Alt+Shift+N` |
| New thread without a project | `Ctrl+Alt+N` |
| Next thread | `Ctrl+Shift+]`, `Alt+↓` |
| Previous thread | `Ctrl+Shift+[`, `Alt+↑` |
| Go to the thread that has waited longest | `Alt+W` |
| Go to thread 1 to 9 | `Ctrl+1` to `Ctrl+9`, `Alt+1` to `Alt+9` |
| Undo the last change to a thread | `Ctrl+Z` (outside a text field) |

### This thread

| Action | Shortcut |
|---|---|
| Stop the turn | `Esc` (with an empty message field) |
| Find in the conversation | `Ctrl+F` |
| Settle or reopen | `Ctrl+Shift+S` |
| Pin or unpin | `Ctrl+Shift+P` |
| Rename | `F2` |
| Archive | none |
| Delete | none |
| Copy the link to the thread | `Ctrl+Shift+C` |
| Copy the number of the pull request | `Ctrl+Shift+K` |
| Open the folder in your editor | `Ctrl+O` |

### Message

| Action | Shortcut |
|---|---|
| Write a message | `Ctrl+I` (also in a terminal) |
| Choose the model | `Ctrl+Shift+M` |
| Choose the reasoning effort | `Ctrl+Shift+E` |
| Lower the reasoning effort | `Ctrl+Shift+,` |
| Raise the reasoning effort | `Ctrl+Shift+.` |
| Choose the permission mode | `Ctrl+Shift+A` |
| Plan first, or not | `Alt+P` |
| Choose where the thread works | `Ctrl+Shift+X` |
| Choose the branch | `Ctrl+Shift+G` |
| Use the previous worktree again | `Ctrl+Shift+L` |
| Attach files | none |
| Dictate, or stop dictating | `Ctrl+Alt+M` |
| Put the message aside, or take it back | `Ctrl+S` |
| Send and go to the next thread | `Ctrl+Enter` (in the message field, no turn running) |
| Send the other way: queue instead of steer, or the reverse | `Ctrl+Enter` (in the message field, during a turn) |
| Start the thread and stay here | `Ctrl+Enter` (in the message field of a new thread) |
| Start the thread and write another one | `Ctrl+Alt+Enter` (in the message field of a new thread) |
| Send the first queued message now | `Ctrl+Shift+Enter` |
| Edit the last queued message | `Alt+↑` (in an empty message field) |

### Usage

| Action | Shortcut |
|---|---|
| Show the cost | `C` (on the usage page) |
| Show the tokens | `T` (on the usage page) |
| Show the limits | `L` (on the usage page) |
| Show the past day | `Ctrl+Shift+1` (on the usage page) |
| Show 7 days | `Ctrl+Shift+2` (on the usage page) |
| Show 30 days | `Ctrl+Shift+3` (on the usage page, Windows and Linux), `Ctrl+Alt+3` (on the usage page, on a Mac) |
| Show 90 days | `Ctrl+Shift+4` (on the usage page, Windows and Linux), `Ctrl+Alt+4` (on the usage page, on a Mac) |

<!-- end of shortcuts -->

## Keys that cannot be changed

| Key | Where | What it does |
|---|---|---|
| `Enter` | message field | Sends, unless you chose `Ctrl+Enter` for that in **Settings > Chat** |
| `Shift+Enter` | message field | Starts a new line |
| `Alt+Enter` | message field, during a turn | Queues instead of steering, or the other way round |
| `Up` | empty message field | Takes back your last message |
| `1` to `9` | a question of the agent | Chooses an option; with `Alt` while you are in the message field |
| `T`, `F`, `D`, `P` | empty right panel | Opens a terminal, the files, the diff or the pull request |
