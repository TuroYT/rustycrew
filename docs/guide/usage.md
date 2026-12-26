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
- **Tokens** and **Cost** cover the last 24 hours, or 7, 30 or 90 days, for each agent and model.

Costs are estimates at the public API prices. With a subscription you do not pay them.

Only turns made in RustyCrew are counted. What you do in the agent's own terminal program is not
in **Tokens** and **Cost**, but it does count towards the limits.

In a thread, the ring next to the model shows how full the context of the agent is. The command
`/usage-limits` shows the limits without leaving the conversation.
