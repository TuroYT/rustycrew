---
title: Questions
description: Cost, subscriptions, local models, closing the page, and other things people ask first.
group: Help
order: 42
---

# Questions

## What does it cost?

RustyCrew is free, under the MIT licence. You pay the company behind your agent as before, with a
subscription or an API key.

## Do I need an API key?

Not if your agent works with a subscription in the terminal. RustyCrew starts the same program with
the same sign-in. If you do use a key, put it in the page of the agent in **Settings > Providers**.

## Can I use a local model?

It depends on the agent, since RustyCrew never calls a model itself. If your agent can use a local
model, set it up there. The model then shows in the menu if the agent lists it, or after you add its id under **More models**.

## Can I close the page while an agent works?

Yes. The work goes on in the server, and the page shows it when you come back. Stopping the server
or letting the computer sleep does stop it.

## Can two people use one server?

Several devices can, and they all see the same threads. The server has no accounts of its own:
everybody with full access acts as the user who runs it.

## Can it run on a server without a screen?

Yes. Over SSH it prints a link instead of opening a browser. See
[Pair a phone or another computer](pairing.md) for how to reach it, and
[Background service](background-service.md) to keep it running after you log out.

## Does it change my repository without asking?

The agent does what its permission mode allows. RustyCrew itself adds snapshots under
`refs/rustycrew/`, which are on no branch and are not pushed, and makes a branch and a worktree
when you choose **New worktree**. It commits and pushes only when you press the button.

## Why is it called a transcription?

Because the design is T3 Code's, written again in another language. See
[Differences from T3 Code](differences-from-t3-code.md).
