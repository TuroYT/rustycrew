---
title: Security
description: With whose rights agents run, who can reach the server, and what leaves the computer.
group: Reference
order: 34
---

# Security

## What runs, and as whom

The server, the agents, the terminals and git run as you. They can read, change and delete what
you can, also outside of the project.

RustyCrew adds no sandbox. The [permission modes](threads.md#permission-modes) are those of the
agents, and what holds an agent back is its own code. If you want a wall between an agent and
your files, run the whole server under another user account, in a container or in a virtual
machine.

[Plan mode](threads.md#plans) is the exception: RustyCrew asks you itself before an agent changes
something, also when the settings of the agent would allow it. It reads the commands to do so, which is
a safeguard against haste and not a wall either.

**Full access** means that the agent asks nothing. A repository, a web page or an issue that the
agent reads can contain instructions meant for it, so think of this before you give full access
to one that works on the code of strangers.

## Folders you did not make

A project that you got as an archive or a copy can hold a `.git/config` that names a program, which
git then starts when it only lists changes. Settings of agents in the folder can start programs too.
So RustyCrew asks **Do you trust this folder?** before a folder becomes a project, wherever you add
it from. Before you say yes, it reads file names and a few files there, and starts no git, agent,
terminal or script in it.

- The question also names the repository that git would use, when it is outside of the folder.
- The answer holds for that one path. RustyCrew does not notice when you later put other files there.
  A folder inside of it, or around it, is asked about when you
  add it. The question names the real folder when you typed a link.
- Worktrees of a project need no question. If other files take the place of a worktree that RustyCrew
  did not make, it starts nothing there.
- Projects you had before this question existed stay as they are.
- When you remove a project, RustyCrew forgets the answer. It does not clone to the place of a project
  whose folder is gone: remove that project first.
- Agents cannot add a folder or answer the question through the
  [tools](agent-tools.md) that RustyCrew gives them.

The question does not make a trusted project safer. What is in it afterwards, a branch of somebody
else for instance, runs with your rights.

## Who can reach it

- The server listens on `127.0.0.1` unless you pass `--host`.
- Every page of data and every command needs a paired device. What is open to anybody who
  reaches the address is the empty web client, a health check, the pairing form and a proof that
  this is the right server.
- A pairing code works once and for 15 minutes. After too many wrong codes, an address has to
  wait.
- Only fingerprints of codes and session keys are stored, not the codes and keys themselves.
- A web page open in another tab cannot use your session: the server checks where each request
  comes from and which name it was sent to.
- A device with **full access** can do what you can do at the keyboard. A **read-only** one reads
  the conversations, which can contain secrets that an agent printed.

On plain `http://`, anybody on the way can read the traffic, and the session key with it. Use it
on a network you trust, through Tailscale, or put HTTPS in front:
[Pair a phone or another computer](pairing.md).

### Other servers under the same name

A browser keeps the session of RustyCrew in a cookie, and cookies belong to a host name, not to a
port. So the browser also sends it to every other server that you open under the same name: a
development server on `localhost:3000`, or another service on the address of the same machine. The
pages there cannot read it, but the program that answers can, and could then use your session. That
includes a development server that an agent started, or one from a project that you do not trust.

If you open such servers in the same browser, give RustyCrew a name that nothing else uses:

- On the same computer, open `http://rustycrew.localhost:4577` instead of `localhost` and pair the
  browser there. Most browsers take every name that ends in `.localhost` for this computer, and
  RustyCrew accepts them.
- From elsewhere, put it behind HTTPS with [a name of its own](pairing.md#behind-https).

Then revoke the device that was paired under the old name, which makes its cookie useless. A browser
profile only for RustyCrew works too.

## What leaves the computer

RustyCrew has no telemetry, and the project has no server of its own that it could talk to.

By itself the server makes one request: when it starts, then once a day, it asks `api.github.com` for the latest release of
RustyCrew. The request carries no version and no id, but GitHub sees the address of your network, as
with any page. Nothing is downloaded or installed. Turn it off with **Look for new versions** in
**Settings > About**. The server does not look for new versions of the agents, and it downloads no
list of models: the menu shows those that your agent reports. If you link the server to a Connect
server, it also connects to that one: see below. The Android app asks GitHub for a newer version only
when you press the button for it.

Two more features call out, and both are off until you turn them on.

The first is [Claude rate limit resets](usage.md#rate-limit-resets). With **Look for Claude
resets** on, the server calls `api.anthropic.com` when you press **Check for resets** or use a reset,
with the sign-in that Claude Code keeps on the machine. It calls it at no other time.

The second is [dictation](dictation.md), which is off until you save an OpenRouter key. With a key, the server calls `openrouter.ai` when you press the microphone, to send it what you say,
and when you press **Get the list** in the settings, to read its models. It calls it at no other
time.

Other programs do use the network:

- **The agents** send your messages and what they read to the company that runs their model,
  under the terms you have with it. Commands that an agent starts can use the network too. RustyCrew
  also starts an agent without a message, to ask for its models and its state. What the agent's own
  program sends then, or at any other time, is up to that program.
  With no writer chosen, the first message of a thread of Claude Code goes to Claude a second
  time, to its Haiku model, which writes the title.
- **git** talks to your remotes when you fetch, push or clone, and when a thread starts in a new worktree
  from a branch of the remote, to have its newest commits.
- **`gh`** talks to GitHub about pull requests. While pages are open, their state is read again
  from time to time. With [waking](changes-and-git.md#wake-the-agent-for-its-pull-request) on, the checks
  and remarks of those threads are also read with no page open, and the agent gets what others wrote
  there. With **Full access** nobody is asked before it acts on that. RustyCrew merges, comments and reviews
  only when you click.
- **The built-in browser** loads the pages that you and the agents open in it, and nothing before that.
- **Links and images** in a conversation: a link opens when you click it. Images from other
  sites are not loaded. Pictures of the folder of the thread are shown, to a device with full
  access only.
- **PDF files** are drawn into pictures by the server. A script, a link or a remote file that a
  PDF holds is never run, followed or loaded.

## Pages of the built-in browser

The [built-in browser](browser.md) shows sites as any browser does, on the computer of the server.

- It has a profile of its own and no session of RustyCrew. Its pages cannot reach the port of the server.
- It opens no port for other programs.
- An agent that reads a page can be misled by what is written there, as with any file or issue. With
  **Full access** nobody is asked before it acts on that.

[Claude in Chrome](agents.md#claude-in-chrome) is different. It is your own browser with your own accounts,
so a misled agent could act in your name there. It is off until you turn it on.

## If you link it to a Connect server

RustyCrew Connect is a relay that somebody hosts, you for instance, to reach your machine from
outside. It is off until you run `rustycrew connect link` or link the machine in **Settings > Sharing
& access**. There the address field already holds a server run by the maintainer of RustyCrew.
Nothing is sent to it until you press **Show QR code**, and you can type the address of another
server. A server that takes new accounts shows who runs it and what it
stores, on its own pages. From then on:

- Your machine keeps a connection open to that server.
- You have an account there, with a name and a password.
- That server sees the names of accounts and machines, network addresses, times and the size of
  what passes. What you and the agents write is encrypted between the device and the machine.
- In a browser, the page itself comes from that server. Whoever controls the server could change
  the page, and then do on your machine what that browser may do. **Browsers through Connect** in the
  same settings limits browsers to watching, or blocks them.

- A browser that lists [all your machines](pairing.md#all-your-machines-in-one-list) remembers the titles, projects and branches of
  their latest threads, for when one is off. They stay in that browser until you sign out.

[The design of Connect](https://github.com/TuroYT/rustycrew/blob/main/docs/CONNECT.md) has the whole list.

## What is stored

The [data folder](settings-and-data.md) holds the conversations, the output of commands, the
files you attached, and the environment variables you gave to agents. It is not encrypted. Only
your user can read it, which also means that every program you run can, agents included.

Secrets that you give to an agent [on a card](threads.md#secrets) are files in `secrets/`, readable by
your user only, for 24 hours. The agent can read them, and so can the other programs you run.

The page never shows the value of a stored variable again, not even to a device with full access.

## Report a problem

Please do not open a public issue for a vulnerability. How to report one, and what counts as
one, is in [SECURITY.md](https://github.com/TuroYT/rustycrew/blob/main/SECURITY.md).
