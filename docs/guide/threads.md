---
title: Threads
description: Permission modes, approvals, questions, plans, steering, the queue, going back, and keeping the list in order.
group: Work
order: 10
---

# Threads

A thread is one conversation with one agent in one folder. Several can work at the same time.

## Permission modes

The mode says what the agent may do without asking. It is under the message field of a new
thread, in the model menu of an open one, and `Ctrl+Shift+A` opens it. A change made during a
turn may only count from the next one.

| Mode | What happens |
|---|---|
| **Supervised** | You are asked before commands and file changes. The default. |
| **Auto-accept edits** | File edits go through, commands ask. With Claude Code, file commands such as `rm` and `mv` inside the folder go through as well. |
| **Auto** | The agent's own reviewer approves what it finds routine and asks about the rest. |
| **Full access** | Nothing asks. |

Not every agent has every mode:

| | Claude Code | Codex | ACP agents |
|---|---|---|---|
| Supervised | yes | yes | yes |
| Auto-accept edits | yes | yes | yes |
| Auto | yes | yes | no |
| Full access | yes | yes | yes |

These modes are the agents' own. RustyCrew passes your choice on and shows what they ask; it
does not put them in a sandbox. Codex brings one: outside of **Full access** it may write in
the folder of the thread only. For an ACP agent, RustyCrew answers the permission requests
that the agent sends, so an agent that does not ask is not held back.

Codex has no mode of its own for **Auto-accept edits**. It asks about every change, and RustyCrew
says yes when all the files are in the folder of the thread. It still asks you about a file outside of
it, and about `.git`, `.codex` and `.agents`.

## Approvals

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/approval-dark.webp">
  <img src="images/approval-light.webp" alt="A card that asks for approval of the command rm -r migrations/2024, with the buttons Decline and Approve">
</picture>

The card shows the whole command or the change to a file. **Approve** allows it once. The
**…** button has more, depending on what the agent offers:

- **Always allow this session** or **Always allow in this project**. The card says what this
  would cover, in the agent's words.
- **Accept edits for this thread**, which changes the permission mode.
- **Cancel**, which stops the turn.

To refuse with a reason, write it in the message field and send it. The agent gets your text
with the refusal.

Any device with full access can answer. The first answer counts.

## Questions

Some agents ask you to choose. The options are in a card at the end of the conversation: click one,
press its number (`Alt` and the number while you are in the field), or type an answer of your
own. With several questions, **Next question** and
**Previous** go through them, and **Submit answers** sends them all.

## Secrets

An agent that needs a password, an API key or a token can ask for it on a card of its own. Type or
paste the secret and press **Give secret**, or **Decline**. A private key of several lines can be pasted
whole.

- The secret goes to a file on the machine that only your user can read. The agent is given the path
  of the file. The conversation, the database and the log do not get the secret.
- The file is deleted after 24 hours, or with the thread.
- The card closes when the turn ends. If you need time to find the key, decline and give it later.
- The agent can read the file, or it would be of no use. It is told not to print it. If it does so
  anyway, the secret shows in the conversation like any other output.

RustyCrew also looks for keys in what you write. When your message holds one, a line above the field
says so, and nothing is sent before you choose:

- **Secure and send** puts the key in such a file, and its path in the message instead.
- **Send as is** leaves the message alone. The key then stays in the conversation.

The answers you type to questions are checked the same way. It knows the keys of common providers, private
keys, and values after a name such as `API_KEY=`. It cannot know every key, and it does not look into
attached files. Until you secure it, a pasted key is also in the unsent message that this browser
keeps.

## Plans

Turn on **Plan first** in the model menu, press `Alt+P`, or send `/plan`. The agent reads the
code and proposes a plan without changing anything. On the card you then choose:

- **Start working**, with the permission mode it should work in;
- **Ask for changes**: write what is wrong with the plan in the message field.

The **…** menu of the plan copies it, downloads it as Markdown or saves it in the workspace.

Until you start the work, RustyCrew holds the agent back, also in **Auto-accept edits**, **Auto** and
**Full access**:

- **Claude Code**: commands that only read, such as `ls`, `rg` or `git log`, go through. Everything that
  could change something asks you first, even if a rule in your Claude settings allows it: file changes,
  every command that RustyCrew does not know as harmless, tools of MCP servers, and every script of
  [Code Mode](agents.md#code-mode).
- **Codex**: its sandbox lets it write nowhere, and it asks you to step out of it. What you allowed for the
  session asks again. A command that a rule of your own Codex configuration allows still runs, because
  Codex does not tell anyone.
- **ACP agents**: only reading and searching in the folder of the thread goes without a question.

With Codex, a message that you send while the plan waits counts as a request for changes.

## Write while the agent works

What `Enter` does during a turn depends on **Follow-up behavior** in the
[settings](settings-and-data.md):

- **Steer**, the default, hands the message to the working agent. It reads it between two
  steps, after a running command has ended.
- **Queue** keeps the message above the field until the turn ends, then sends it.

`Alt+Enter` or `Ctrl+Enter` does the other one, for one message. ACP agents cannot be steered,
so their messages always wait in the queue.

A queued message can be moved, edited, removed or sent now. `Ctrl+Shift+Enter` sends the first
one at once.

## Ask on the side

Type `/side` and a question, such as `/side why two queues?`. The answer comes in a tab beside the
thread. The agent there knows what was said in the thread so far, and the thread does not stop, does
not wait and does not see any of it. Files and notes attached to the message go with the question.

There are two more ways in: **+**, then **Side conversation**, in the right panel, and **Ask on the
side** over the words you select in an answer.

- Write on in the tab: a side conversation has its own message field, approvals and model.
- **Add to thread** puts the last question and answer in the message field of the thread. Nothing
  goes to the agent there until you send it.
- Closing the tab keeps the conversation. It is listed under **Side conversations** in the thread
  details. It is not in the list of threads nor in the search.
- It works in the same folder as the thread, with the same permissions, and in plan mode if the
  thread is. An agent that may write files can change them from there too, and no snapshot is taken:
  **Go back** does not undo those changes.
- It is archived, moved and deleted with its thread. It cannot be forked, and has no side
  conversation of its own.

It does not open while the worktree of the thread is being made. Try again once it is ready.

## Subagents and workflows

When Claude Code or Codex calls subagents, the conversation lists them: who works, on what,
and for how long. The same goes for the workflows of Claude Code. Press a line to open the
**Crew** panel at that agent. **+**, then **Crew**, opens it too.

- What waits for you is at the top, in orange, with its buttons.
- **Workshop** shows each workflow phase by phase, with the agents that work, wait, are done or
  failed. **Time** puts them along the hours.
- Press an agent to read its last actions, what it was asked and what it answered.
  **Show all its work** has the rest.
- **Stop** is there for a workflow and for a subagent that runs in the background. **Stop all**
  ends everybody.

With the keyboard, the arrows move, `Enter` opens and `Esc` goes back.

## Work that goes on after the answer

An agent can end its answer while subagents, workflows or commands still run. The thread then
keeps reading **Working**, you can write to it as usual, and you are told that it finished only
when they have.

A server never ends, so it does not count. A command still running after 10 minutes is taken for one
if it answers on a port: the thread then reads as done, and the line above the message field still
lists the command. On Windows, where RustyCrew cannot tell, every command is taken for a server after
10 minutes, except those that the agent watches with its Monitor tool. A command that never ends and
answers on no port, such as `tail -f`, keeps the thread **Working** until you press **Stop**, or for
4 hours without news from the agent.

**Stop** on that line ends everything left running, together with the agent's process. Your next
message starts it again.

## Stop

The square button stops the turn; so does `Esc` when the message field is empty. The queue is
then paused, so that nothing starts behind your back: press **Resume** to go on with it. An
agent that does not stop within 10 seconds is ended, and your next message continues the same
conversation in a new process.

## After a restart

Threads that were still working when RustyCrew closed, or were waiting for their background
agents and workflows, go on by themselves at the next start, one after the other. The line
above the message field says when, with **Cancel** and **Resume now**. The message they get
names the agents and workflows that were lost, and your queued messages follow it.

Threads you stopped, that had finished or failed, or that wait for your approval or answer stay
as they are. A thread that is cut off a second time before you wrote to it, or that was closed
more than a day ago, only goes on when you press **Resume now**. To turn all of this off, use
**Resume after a restart** in the settings.

## Go back

**Edit from here**, next to each of your messages, takes the conversation back to before that
message. Your text and its files return to the message field. You choose what happens on disk:

- **Revert and keep changes** leaves the files as they are.
- **Revert files too** puts the folder back as it was before that turn. This also undoes what
  you changed yourself since then.

The second choice exists only where RustyCrew could take a snapshot, which needs a git
repository. Files that git ignores are not in the snapshots, and neither are files over 1 MB that
git does not follow yet: going back leaves them as they are, and cannot bring one back that was
deleted. Files are not restored while another thread works in the same folder.

After going back, the agent starts a new session with the messages that remain.

**Fork from this response**, under an answer, makes a new thread with the conversation up to
there and leaves the first one alone.

## Go on with a session from the terminal

Claude Code and Codex keep their conversations on the computer. **Import past sessions**, in the menu
of the project list and in the command palette, shows them by folder. Tick the ones you want: each becomes a
thread, and your next message goes on in the same session.

Importing changes nothing in the files of the agent. A long session arrives with its first message
and its newest part, and the thread says what was left out. If you write more in the terminal later,
that part is brought in before your next message here. If the session is still open in a terminal,
the thread goes on in a copy of it.

## Type less

In the message field:

| Type | To mention |
|---|---|
| `@` | a file or a folder of the project |
| `$` | a skill of the agent |
| `/` | a command of the agent or of RustyCrew |
| `#` | a pull request of the repository |

### Commands of Codex

| Command | What it does |
|---|---|
| `/compact` | Summarizes the conversation to free up context |
| `/goal` and what you want | Gives Codex a goal. It begins one turn after another until the goal is reached |
| `/goal` | Shows the goal and how far it is |
| `/goal pause`, `/goal resume` | Stops after the turn that runs, and goes on |
| `/goal clear` | Removes the goal |

They wait for the end of the turn that runs. To stop a goal at once, press **Stop**: that pauses it
too. It is also paused when you change the permission mode or turn on plan mode, and when the server was
restarted. Send `/goal resume` to go on. A goal uses your limits until it is reached, so keep an eye on
it. There are no goals in plan mode.

### Commands of RustyCrew

RustyCrew's own commands:

| Command | What it does |
|---|---|
| `/new` | Starts a new thread in this project |
| `/fork` | Forks from the last response |
| `/side` | Opens a [side conversation](#ask-on-the-side); `/side why this file?` asks at once. `/btw` does the same |
| `/clear` | Starts a fresh session; earlier messages stay visible, but the agent no longer sees them |
| `/plan` | Plan mode for this message |
| `/model` | Switches the model, also by name: `/model opus` |
| `/usage-limits` | Shows what is left of your usage limits |

Files are attached with the paper clip, by dropping them, or by pasting: up to 20 per message,
20 MB each. A message has at most 120,000 characters. A longer pasted text becomes an attached
file.

`Ctrl+S` puts an unfinished message aside and takes it back later. Unsent messages also stay in
this browser for 30 days.

## The list of threads

A thread is named after the first line of your first message. With Claude Code, its Haiku model
then writes a shorter title. To have another agent write titles, choose it in **Settings > Source
control > Who writes them**. **Regenerate title**, in the menu of the thread, asks again.

A thread moves by itself between the parts of the sidebar:

- **Pinned** threads stay on top.
- **Working** groups those whose agent is busy.
- **Snoozed** threads come back at the time you chose, or earlier if they need you. The choices of
  the snooze menu are yours to set, in **Settings > Threads > Snooze options**.
- **Settled** threads are the ones you are done with. A thread settles after 7 days without
  activity, when its pull request is merged or closed, or when you press **Settle**. Your next
  message brings it back.

The labels on a row are **Approval** and **Input** when the thread needs you, **Done** for an
answer you have not seen, **Limited** when the agent's usage limit is reached, and **Failed**.

Right-click a thread for the rest: rename it, copy its link, archive it, delete it. Archived
threads are in **Settings > Archive** and can be restored. Deleting is final; for a thread with
a worktree, **Delete with worktree** removes its folder too, along with changes that were not
committed. The branch stays.
