---
title: Settings and data folder
description: What each setting does, where it is kept, and what is in the data folder.
group: Set up
order: 24
---

# Settings and data folder

`Ctrl+,` opens the settings. The search field at the top finds one by its name.

Some belong to the device you use, and stay in its browser: **General**, **Appearance**, **Chat**
and **Diffs & pull requests**, except the shell, the RustyCrew tools and **Keep the computer awake**. The others are kept by
the server and are the same on every device.

A project can have its own values for the agent, the permissions and the workspace of new threads,
in **Settings > Projects**.

## Every setting

This list is made from the program.

<!-- generated: settings -->

### General

| Setting | What it does |
|---|---|
| Thread notifications | System alerts when a thread finishes, fails, or needs input or approval. Applies to this device while the page is hidden. |
| Only when a thread needs you | Approvals, questions and failures. Finished turns stay quiet. |
| In-app notifications | Show a toast when another thread finishes, fails, or needs input or approval while you are in another thread. |
| Sounds | A short sound when a thread finishes, fails, or needs input or approval. Applies to this device. |
| Try the sounds | One for a finished turn, one for a thread that needs you. |
| Project order | Order of projects in the sidebar project picker and command palette. |
| Working section | Fold working and monitoring threads into a Working section. |
| Unpin confirmation | Ask before unpinning a thread from the pinned section. |
| Archive confirmation | Require a second click on the inline archive action before a thread is archived. |
| Delete confirmation | Ask before deleting a thread and its chat history. |
| Terminal close confirmation | Ask before closing terminals and stopping their running processes. |
| Language | System follows the language of your browser or of your system. The page starts again when it changes. |
| Show usage consumed | Fill usage limit bars from 0% to 100% used instead of draining the remaining allowance. |
| Time format | System default follows your browser or OS clock preference. |
| Keep the computer awake | The machine that runs RustyCrew does not fall asleep by itself while an agent works. Its screen may still turn off. |
| Give agents the RustyCrew tools | Lets an agent list threads, hand work to another thread and schedule prompts. |
| OpenRouter key | Kept on the machine in a file that only you can read. It is never shown again. |
| Models on offer | Reads the list from OpenRouter, with your key. |
| Model while you speak | Writes the words as they are said. OpenRouter counts the time it is connected, silence included. |
| Model after a pause | Writes each piece of sound when there is no live model or it does not answer. |
| Spoken language | A code such as fr or en. Empty lets the model find out. |
| Agents may use the browser | An agent can open pages in the panel of its thread, look at them and act on them. It asks first as its permission mode says, and only looks in plan mode. A project can say otherwise. |
| Links to localhost open in | Links in messages and terminals to servers of the machine. Hold Ctrl or Cmd on a link in a message to use your own browser for once. Applies to this device. |
| Search engine | For words typed in the address field of a page. |
| Browser program | The path of a Chrome, Chromium, Edge or Brave on the machine, which gets a profile of its own. Empty takes the first one found. |
| Shell for terminals | A path or a command name. Empty uses your login shell, or PowerShell on Windows. |
| Import from T3 Code | Takes over its projects, agents, settings and keyboard shortcuts. A preview shows every change first. |
| Notifications on this phone | News when a thread finishes, fails, or needs input or approval, also while the app is closed. RustyCrew then stays connected to your machines, shows that it does, and uses some battery all day. A machine that sleeps or that this phone cannot reach tells its news later. |
| Android blocks these notifications | Allow notifications for RustyCrew in the settings of Android. |
| Only when a thread needs you | Approvals, questions and failures. Finished turns stay quiet. |
| Battery optimization | Many phones stop apps that stay in the background, to save battery. An exemption keeps RustyCrew connected. |
| Machines |  |
| App lock | Ask for the fingerprint, the face or the PIN of this phone when RustyCrew opens, and after a minute away from it. Notifications then leave out the command that an agent wants to run. |
| Version of the app | The button asks GitHub for a newer one. Nothing is asked before you press it, and nothing is installed before you agree. |
| Notifications on iPhone and iPad | This app shows news of your threads only while it is open. Apple passes notifications on to a closed app only if its maker has a paid developer account, which RustyCrew does not have. |
| App lock | Ask for Face ID, Touch ID or the passcode of this device when RustyCrew opens, and after a minute away from it. |
| Version of the app | On iPhone and iPad it does not update itself: build a newer one and install it over this one. |

### Appearance

| Setting | What it does |
|---|---|
| Color scheme |  |
| Themes | Pick a palette for light mode and one for dark mode. |
| Contrast | Adjust the contrast of colors and borders across the interface. |
| Shared panel width | Use one right panel width in every thread. When off, each thread keeps its own width. |
| Chat width | Set how wide messages and the composer can grow on large screens. |
| Effort display | Show reasoning effort in the composer as its name, such as High, or as bars. |
| Motion | How much panels, menus and messages move. Reduced only lets them fade. It is off while your system asks for less movement. |
| Composer context | Keep branch and worktree controls below the composer after a thread starts. |
| Interface text size | Scales the whole interface. |
| Message text size | The size of messages and of what you type in the composer. |
| Code text size | Code blocks, diffs and files. |
| Terminal text size |  |
| Interface font | Put before the default fonts. Use the name of a font installed on this device. |
| Prompt font | For messages and the composer. Empty follows the interface font. |
| Code font | For code, diffs and files. |
| Terminal font | Empty follows the code font. |
| Font smoothing | Render text with crisper edges. Turn it off if text looks thin. |
| Word wrap | Wrap long lines of code instead of scrolling sideways. |

### Chat

| Setting | What it does |
|---|---|
| Send shortcut | Choose when Enter sends a prompt or inserts a new line. |
| Follow-up behavior | Queue follow-ups while the agent runs or steer the current run. Press Alt+Enter to do the opposite for one message. |
| Tool calls in chat | Choose which tool calls the conversation shows. |
| Open threads at your last message | Start at the message you sent last instead of the end of the thread. |
| Resize image attachments | Shrink large images before they are sent, to spare tokens. |
| Open file links in | The editor that "Open in" uses. |

### Diffs & pull requests

| Setting | What it does |
|---|---|
| Diff layout | Show changes in one column or side by side. |
| Diff colors | Blue and orange stay readable with red-green color blindness. |
| Hide whitespace changes | Leave out lines that only differ in spaces and tabs. |
| Collapse files by default | Open the changes with every file folded. |
| Open changes panels proactively | Open the changes or the pull request when a turn made some. |

### MCP & skills

| Setting | What it does |
|---|---|
| MCP servers | Programs and sites that give agents more tools. RustyCrew passes them to each agent when it starts, from the next message on, and leaves the agents’ own files alone. |
| Provider and project | Shows the MCP servers and skills that this provider has there. One that you turn off is left out of the threads of RustyCrew, and stays on in your terminal. |

### Threads

| Setting | What it does |
|---|---|
| Settle idle threads after | A settled thread leaves the list of active threads and comes back with its next message. 0 turns it off. |
| Settle when the pull request ends | Settle a thread when its pull request is merged or closed. |
| Snooze options | The choices of every snooze menu, listed soonest first. A weekday means the next one after today. |
| Resume when the usage limit resets | A thread stopped by the usage limit goes on by itself once the limit is over. It never uses a reset or extra credit. |
| Resume after a restart | Threads that were still working when RustyCrew closed go on by themselves once it starts again, one after the other. Threads you stopped stay stopped. |
| Agent, model and permissions | Used when you start a thread. You can change them for each thread. |
| Where threads work | A worktree gives the thread its own branch and folder, so threads do not step on each other. |

### Source control

| Setting | What it does |
|---|---|
| Commit and pull request instructions | Added to what the agent is told when it writes a commit message or a pull request. |
| Who writes them | An agent names new threads and drafts commit messages and pull requests. Without one, Claude Code names its threads with Haiku, other threads keep their first words, and messages come from the file names. |
| Wake agents for their pull request | The agent of a thread gets a message when its pull request needs work. Each such turn uses your agent's limits. A thread can choose otherwise in its Pull request tab, and threads started by an agent are left out. |
| Wake on failed checks | Applies to the threads that are woken for their pull request. Pull requests of outsiders are left out. |
| Wake on reviews and comments | From owners, members and collaborators of the repository, and from the bots you name below. What the GitHub account of the server writes does not count. |
| Bots that may wake an agent | Names of their GitHub accounts, with commas between them. Their reviews are then read by your agents, except on pull requests where an outsider or another bot wrote. Empty ignores all bots. |

### Worktrees

| Setting | What it does |
|---|---|
| Branch prefix | Put before the name of the branches that threads create. |
| Worktree folder | Where worktrees go. Empty uses the RustyCrew data folder. |

### Sharing & access

| Setting | What it does |
|---|---|
| Connect server | Lists this machine on a Connect server, where you sign in from any device. |
| Browsers through Connect | A browser runs the pages that your Connect server sends it, so whoever controls that server could change them. The app does not depend on it. |

### About

| Setting | What it does |
|---|---|
| Look for new versions | The server asks GitHub when it starts, then once a day, whether a newer RustyCrew is out. Nothing is sent about you and nothing is installed. |

<!-- end of settings -->

## The data folder

| System | Folder |
|---|---|
| Linux, macOS | `~/.local/share/rustycrew`, or `$XDG_DATA_HOME/rustycrew` if that is set |
| Windows | `%LOCALAPPDATA%\rustycrew` |

`--home` or the variable `RUSTYCREW_HOME` chooses another one. Two servers with two folders and
two ports can run side by side; one folder has one server. **Settings > About** shows which
folder is in use.

| In it | What it holds |
|---|---|
| `rustycrew.sqlite` | Projects, conversations, settings, paired devices, usage |
| `attachments/` | Files that were sent with messages |
| `secrets/` | Secrets you gave to agents, each in a file readable by your user only. A file is deleted after 24 hours, or with its thread. |
| `worktrees/<project>/<branch>/` | The worktrees of threads, unless you chose another place |
| `scratch/<name>/` | The folders of threads without a project |
| `logs/` | One file a day, 7 of them |
| `browser/` | The profile of the [built-in browser](browser.md): its cookies and its cache |
| `server.json` | The address and the key of the running server. It is gone when none runs. |
| `machine.key` | The private key of this machine, for devices that come through Connect. If you delete it, they have to be paired again. |
| `connect.token` | Only when the machine is linked to a Connect server: the key it signs in with there. |
| `openrouter.key` | Only when you saved a key for [dictation](dictation.md): your OpenRouter key, readable by your user only. |

The database is private to your user but not encrypted. It holds everything agents said and the
output of their commands, so treat it like your source code.

Your projects stay where they are. In their repositories, RustyCrew adds commits under
`refs/rustycrew/`, and the branches and worktrees you asked for.

## Logs

The terminal shows warnings only. The files in `logs/` have more, and `RUST_LOG` sets how much:

```sh
RUST_LOG=debug rustycrew
```
