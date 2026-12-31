---
title: Scheduled tasks
description: Send a prompt at a set time, once or again and again.
group: Work
order: 14
---

# Scheduled tasks

A scheduled task sends a prompt for you, for instance "Update the dependencies and run the
tests" every Monday at 8. The server must be running at that time: the
[background service](background-service.md) helps.

## Make one

**Settings > Scheduled tasks > New task** asks for:

- **Name**, **Project** and **Prompt**.
- **Destination**: a new thread for each run, or the same thread each time.
- **Workspace**: a new worktree, or the project checkout.
- The agent, its model, the effort and the permissions, as for any thread.
- **Schedule**: **On days** with an hour and a time zone, **At intervals**, or **Once**.

Nobody may be there to answer when it runs. In **Supervised**, the thread waits at its first
approval until you come back.

**Run now** tries the task at once.

## What happens at the time

- A task never runs twice at the same time. If the previous run is still working, the next one
  waits. **Run now** then says "The previous run of this task is still working."
- If the server was off at the time, the task runs once when it starts again, even if several
  times were missed.
- Each run is listed as **Queued**, **Running**, **Succeeded** or **Failed**, with its thread.

An interval is at least 5 minutes. There can be 200 tasks.

Agents can make tasks too, with the [tools they get from RustyCrew](agent-tools.md). Such a task
never has more rights than the thread that made it has when the task runs, and it plans while that
thread does. If you edit the task and save it, it becomes yours and these limits end.
