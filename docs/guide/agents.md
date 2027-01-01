---
title: Agents
description: Install and sign in to Claude Code, Codex, OpenCode, Gemini CLI, GitHub Copilot or any ACP agent, choose a model, and fix what goes wrong.
group: Work
order: 11
---

# Agents

RustyCrew does not come with an agent and does not sell access to one. It starts the agents
that are installed on the computer of the server, under your user account, with the sign-in
and the configuration they already have. What you use is counted by the agent's provider as if
you had typed in a terminal.

**Settings > Providers** lists them with their state. **Check again** looks for them anew, which
takes up to 20 seconds and sends nothing to a model.

| Agent | Command RustyCrew starts | How they talk |
|---|---|---|
| Claude Code | `claude` | its own JSON protocol |
| Codex | `codex app-server` | its own JSON-RPC protocol |
| OpenCode | `opencode acp` | Agent Client Protocol |
| Gemini CLI | `gemini --acp` | Agent Client Protocol |
| GitHub Copilot | `copilot --acp` | Agent Client Protocol |
| One you add | the command you give | Agent Client Protocol |

## Install, sign in and update

The page of a provider has the buttons **Install**, **Sign in** and **Update**, when they make sense for
its state. The command that each one runs is written under it. A button opens a terminal in RustyCrew
where the command runs, so you see what it does and answer its questions. When it ends, RustyCrew
checks the providers again.

- **Install** downloads the official installer of Claude Code, Codex or OpenCode and runs it as the user
  that runs the server. Gemini CLI, and OpenCode on Windows, come from npm, which must be there.
- **Sign in** runs the sign-in of the agent. RustyCrew does not see your password. Gemini CLI has none: start
  `gemini` in a terminal and choose there.
- **Update** asks the agent to update itself. Gemini CLI is updated the way it was installed.

From another device, the sign-in of Codex shows a code to type on its website, because its usual page
opens only on the computer of the server. A device that may only watch has none of these buttons, and
neither does a provider whose **Command** is a program of another name.

## Several accounts

To use two accounts of Claude Code or Codex, for example one for work and one of your own, open
**Settings > Providers > Add provider**, choose the agent and give the account a name. RustyCrew suggests an
id and a folder; you can change both. Then press **Sign in** on the page of the new provider.

Each account has its own folder, with its sign-in, settings, skills and past sessions. RustyCrew passes it to the agent
as `CLAUDE_CONFIG_DIR` or `CODEX_HOME`. Two providers cannot share one. If you already have a second
account in a folder, type that folder and it is used as it is. Removing the provider leaves the folder
on the disk.

## MCP servers and skills

**Settings > MCP & skills** has two parts.

**Servers for every agent** are [MCP servers](https://modelcontextprotocol.io) that RustyCrew passes to each agent when
it starts. A server is a program on the computer of the server, or a web address. A change applies from the next
message of each thread, which starts the agent again with the same conversation. Nothing is written
to the files of your agents, so your terminal does not see these servers.

- Put keys in **Variables** or **Headers**. Those values are never shown again. Arguments and addresses are,
  to every device with full access.
- If an agent already has a server of the same name in its own files, it uses its own.
- Some agents of the Agent Client Protocol do not take web addresses. The thread then says which servers were left out.
- A server that asks you to sign in on a web page cannot be used from here. Add it in the agent itself.

**What an agent works with** lists the servers and the skills that an agent finds in its own files and in those of a
project. For Claude Code and Codex, you can turn each one off. That holds in RustyCrew only: your
terminal keeps it. Servers that plugins or an account on claude.ai bring are not in the list. For the other agents,
only the servers of RustyCrew can be turned off, and the skills can only be read.

If the arguments of a Claude Code provider name a settings file (`--settings file.json`), what you turn off stays on,
because Claude Code takes one only. The thread says so. It also says when RustyCrew could not read a file of Codex
and may have missed a server that you turned off.

## Claude Code

Use the buttons above, or do it by hand:

1. Install it as [its documentation](https://code.claude.com/docs/en/setup) says.
2. Run `claude auth login` in a terminal on the computer of the server.
3. Press **Check again**.

On Windows, Claude Code runs its commands in Git Bash, which comes with
[Git for Windows](https://git-scm.com).

**Settings > Providers > Claude Code** has two switches, both off at first. If Claude Code is listed
several times, as after an [import from T3 Code](differences-from-t3-code.md#bring-your-setup-over)
with more than one account, each entry has its own. Only a device with full access can change them.

### Claude in Chrome

Claude can use your own browser: open pages, read them, click, type and send forms. It acts there as you,
with every account you are signed in to. You choose in the extension on which sites. If you only want
Claude to look at the app it builds, the [built-in browser](browser.md) keeps your accounts out of it.

It needs, on the computer that runs RustyCrew:

- Chrome, open, with the [Claude extension](https://chromewebstore.google.com/detail/claude/fcoeoabgfenejglbffodgkkbkcdhcgfn).
  Edge and other browsers made from Chromium work if the extension does.
- The extension and Claude Code signed in to the same account, with a paid Claude plan. An API key is
  not enough.

A change applies from the next message of each thread, and Claude Code then starts with the browser each time.
If the extension is not found, or Claude Code leaves the browser out, the thread starts all the same and a
line in it says why.

### Code Mode

Claude writes a short script that calls many tools in one go, where it otherwise makes one call at a
time. This is an [experiment of Claude Code](https://code.claude.com/docs/en/code-mode), which not every model can do.

A call that comes from a script has an identifier of its own, and the list of tools that Claude Code
announces never names the script tool: look at a thread, not at that list.

In the thread, a script has a line of its own. Open it to read the code and what came out of it. The
commands, reads and edits that it made follow it, and ask for your approval like any other. In the mode
**Auto**, Claude Code judges the script as a whole. In plan mode, every script asks first.

Turned on, it applies to new threads: one that began without it goes on without it. Turned off, every
thread leaves it with its next message.

Claude Code lets an "off" of your own win over this switch. If the thread says that Code Mode is not
available because of an off value, remove the line `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE` from
`~/.claude/settings.json`, on the computer that runs RustyCrew.

Claude Code says that its browser and Code Mode do not go together yet. You can turn on both, and a line
in the thread tells you if the browser was left out.

## Codex

Use the buttons above, or do it by hand:

1. Install the [Codex CLI](https://developers.openai.com/codex/cli).
2. Run `codex login` in a terminal on the computer of the server.
3. Press **Check again**.

All permission modes and plan mode work with Codex, and so do its commands
[`/compact` and `/goal`](threads.md#commands-of-codex). They need a recent version: an older one says so
when you send the command. If your own Codex configuration sets other permissions than the ones you chose, the thread says "Codex runs with
its own permissions".

## GitHub Copilot

You need a [Copilot plan](https://github.com/features/copilot), or a model provider of your own set
in the variables of [Copilot CLI](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference).

1. Install [Copilot CLI](https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli).
2. Run `copilot login` in a terminal on the computer of the server.
3. Press **Check again**.

Instead of signing in, you can add `COPILOT_GITHUB_TOKEN` to the variables of the provider in
**Settings > Providers**. It takes a fine-grained token of your own account with the permission
**Copilot Requests**. Classic tokens (`ghp_…`) do not work.

RustyCrew has no Copilot quota, sub-agent lines or sign-in button of its own: see your usage with
`/usage` in Copilot CLI or on github.com. A branch of a Copilot thread starts a new conversation with a
copy of this one. If Copilot loses its session, the turn fails and the next message starts it again.

If you had added Copilot yourself under the id `copilot`, your entry stays as you wrote it. Remove it
to use the built-in one.

## OpenCode, Gemini CLI and other ACP agents

Any program that speaks version 1 of the [Agent Client Protocol](https://agentclientprotocol.com)
over standard input and output can work here. OpenCode, Gemini CLI and GitHub Copilot are listed already. For
another one, open **Settings > Providers > Add provider**, choose **Other** and fill in:

- **Id**: a short name in lowercase letters. It cannot be changed later.
- **Command**: the program, or its full path.
- **Arguments**: one per line, for example `--acp`.

What an ACP agent can do depends on the agent. In all of them, messages written during a turn
wait in the queue, and the mode **Auto** is not available. Sign in with the agent's own
command; the message of a signed-out agent says which.

## Models and effort

The button next to the send button shows the model. Its menu lists the models each agent
reports, with a search field and stars for favourites. A model that has reasoning levels shows
them there too, and so does **Speed** where the agent offers a fast mode for it. `Ctrl+Shift+M` opens
the menu, `Ctrl+Shift+E` the effort. **Show more** lists the older models.

RustyCrew has no list of models of its own and downloads none. After an update of an agent, press
**Check again** to see its new models.

A model that exists but is not listed can be typed in full in the search field: **Use …** takes it as
it is. To keep it in the menu, add it in **Settings > Providers**, under **More models**: one id per
line, as the agent expects it.

You can change the model in the middle of a thread. If you change to another agent, the new one
starts with a copy of the conversation, shortened when it is long.

The agent, model and permissions that new threads start with are in **Settings > Threads**, and
each project can have its own in **Settings > Projects**.

## API keys and options

Each provider has a page with its command, its arguments and its environment variables. A
variable written there, such as an API key, is given to that agent only. Values are
write-only: the page shows `••••••` afterwards, to you too. They are stored in the database of
your data folder, which is readable by your user only but is not encrypted.

## When an agent does not work

`rustycrew doctor` shows the same states in a terminal.

| What you read | What to do |
|---|---|
| `claude is not installed or not on PATH. Install it, or give its full path in the agent's settings.` | The server looks for the program on the `PATH` it was started with. If the agent works in your terminal, write the full path (`which claude`) in the field **Command**. |
| `Claude Code is not signed in. Run claude auth login in a terminal on the machine that runs RustyCrew, then try again.` | Do that as the same user that runs the server. |
| `… To sign in, open a terminal on the machine that runs RustyCrew …` with GitHub Copilot | Run `copilot login` as the user that runs the server. |
| `Codex is not signed in. Run codex login in a terminal on the machine that runs RustyCrew, then try again.` | The same, for Codex. |
| `… did not answer within 20 seconds.` | Start the program in a terminal and see what it waits for. |
| `… did not start within … seconds. Is it an Agent Client Protocol agent?` | The program started but does not speak the protocol. It often needs an argument such as `--acp`. |
| `… answered with version … of the Agent Client Protocol, and RustyCrew speaks version 1` | Install a version of the agent that speaks version 1. |
| `The agent … is turned off or not set up. Check it in the settings, or choose another one.` | The thread uses an agent that was removed or turned off. |
| `Usage limit reached. Retry after ….` | The limit of your subscription. The thread is marked **Limited**, and **Retry** sends the message again. |

After you installed something new, such as a skill or an MCP server, a running agent does not
know it yet. **Restart the agent**, in the menu of the thread's title, starts it again with the
same conversation.
