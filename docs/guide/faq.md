---
title: Questions
description: T3 Code, telemetry, cost, subscriptions, local models, closing the page, and other things people ask first.
group: Help
order: 42
---

# Questions

## Why use this and not T3 Code?

For its weight, or because you want no telemetry. On Linux the desktop app is one file of 34 MB, and
T3 Code 0.1.16 takes 723 MB there, 288 of them for Electron, the browser and the Node that it brings
along. RustyCrew uses the web view of the system, WebKitGTK, a package of 145 MB that other programs
share.

T3 Code does more: it has a built-in browser, voice input, access through its own cloud without a
server to set up, and an app for iOS. It also has releases, which RustyCrew does not have yet. If you
need one of these, take T3 Code. [The whole list](differences-from-t3-code.md)

## Is it made by the people of T3 Code?

No. RustyCrew is unofficial, and T3 Tools has nothing to do with it. Please report its bugs
[here](https://github.com/TuroYT/rustycrew/issues), not to them.

## Does it have telemetry?

No, there is no code for it. T3 Code sends usage events by default, with hashed ids and without your
prompts, the responses or the contents of files, and you can turn them off:
[its page on telemetry](https://github.com/pingdotgg/t3code/blob/main/docs/user/telemetry.md) says
what is in them. [What leaves the computer](security.md#what-leaves-the-computer) with RustyCrew.

## What does it cost?

RustyCrew is free, under the MIT licence. You pay the company behind your agent as before, with a
subscription or an API key.

## Do I need an API key?

Not if your agent works with a subscription in the terminal. RustyCrew starts the same program with
the same sign-in. If you do use a key, put it in the page of the agent in **Settings > Providers**.

## Can I use a local model?

It depends on the agent, since RustyCrew never calls a model itself. If your agent can use a local
model, set it up there. The model then shows in the menu if the agent lists it, or after you add its id
under **More models**.

## Can I go on with a conversation from the terminal?

Yes, for Claude Code and Codex: [Import past sessions](threads.md#go-on-with-a-session-from-the-terminal).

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

Because the features, their places and the shortcuts are T3 Code's, written again in another language.
The look is our own. See
[Differences from T3 Code](differences-from-t3-code.md).
