---
title: Usage
description: Limits, tokens and estimated cost for each agent and model.
group: Work
order: 15
---

# Usage

`Ctrl+U`, or the chart at the bottom of the sidebar, opens **Usage**.

- **Limits** shows what is left of your subscription and when it starts again. Agents report
  this while they work, so the page says "No agent has reported a limit yet." until one has.
- **Tokens** and **Cost** cover the last 24 hours, 7, 30 or 90 days, or all time, for each agent
  and model. Over long spans a bar of the chart is a week or a month.

Costs are estimates at the public API prices. With a subscription you do not pay them.

**Tokens** also count what you did with Claude Code and Codex outside RustyCrew, in the terminal or
in another program. RustyCrew reads their session files on this computer in the background and takes
only token counts, models, ids and dates from them. Those files hold no price, so that part is not
in **Cost**. The first read can take a while, and the page shows how far it is.

## Rate limit resets

Some subscriptions hold resets: each one refills a limit once. Under **Limits**, **Check for
resets** lists what Claude Code and Codex hold, and **Use** spends one after you confirm. A used
reset cannot be taken back. This needs a device with full access.

- **Codex** is asked itself, and talks to OpenAI as it always does.
- **Claude Code** has no way to be asked. Turn on **Look for Claude resets** first: RustyCrew then
  reads the sign-in that Claude Code keeps on the server and calls `api.anthropic.com` the way
  Claude Code does, when you check or use a reset and at no other time. It does not work on macOS,
  where that sign-in is in the Keychain, nor with an API key, another provider or another address
  for the API.

If an answer is lost, try the same reset again: the same request is sent, so it cannot use two.

In a thread, the ring next to the model shows how full the context of the agent is. The command
`/usage-limits` shows the limits without leaving the conversation.
