---
title: Tools for agents
description: What an agent can do in RustyCrew by itself, such as handing a part of the work to another agent.
group: Reference
order: 33
---

# Tools for agents

RustyCrew offers its agents a few tools, over the Model Context Protocol. With them an agent can
start another thread, wait for it and read its result, or make a scheduled task. You can ask for
it in plain words: "Have Codex review this change and fix what it finds."

Threads made this way show under the thread that made them. You can open them, answer them and
stop them like any other.

## Limits

- An agent gets no more rights than its own thread has. A **Supervised** thread cannot start one
  with **Full access**.
- While its thread plans, what it starts or schedules plans too, and it cannot message or stop a
  thread that does not plan. An agent without a plan mode, such as Codex, then gets no work from it.
- It cannot answer approvals, neither its own nor those of another thread. Those come to you.
- One thread has at most 8 unfinished threads below it, and there are at most 3 levels. The runs of
  a scheduled task that it made count too: when there is no place, the run waits.
- Each agent has a key for its own thread, which it gets through its environment and which stops
  working when the thread is deleted.

To take the tools away from all agents, turn off **Give agents the RustyCrew tools** in
**Settings > General**. An agent that is already running keeps them until it is started again.

The tools whose name begins with `preview_` use the [built-in browser](browser.md). They have a setting of
their own, **Agents may use the browser**.

## Secrets

When an agent needs a password or a key, it can ask for it with `request_secret`. A card shows at
the end of the conversation, with the name of the secret and the reason. What you type there does not
go into the conversation: [Threads](threads.md#secrets) says what becomes of it. While the tools are
off, agents cannot ask this way.

## The tools

Values in bold are required. This list is made from the program.

<!-- generated: tools -->

| Tool | What the agent is told | Parameters |
|---|---|---|
| `crew_overview` | Lists the projects, the agents with their models, the limits of delegation and this thread's own state. Call it before starting or delegating work. | none |
| `thread_list` | Lists threads, most recent first. Filter by project, status, words of the title or branch, or the threads this one started (children_of: "me"). | `archived`, `children_of`, `limit`, `offset`, `project_id`, `query`, `status` |
| `thread_read` | Reads the newest items of a thread, a page at a time. Long texts are cut: read one item whole with item and offset. Use before to go further back. | `before`, `item`, `limit`, `max_chars`, `offset`, **`thread_id`**, `view` |
| `thread_start` | Starts a new thread that works on a prompt by itself, without telling you when it ends. Use delegate_task when you need its answer. | `agent`, `base_branch`, `effort`, `isolation`, `mode`, `model`, `plan`, `project_id`, `prompt`, `title` |
| `delegate_task` | Starts a child thread on a task. When it ends you receive its last answer as a message, unless you waited for it. With wait set, this call waits up to 45 seconds and returns the answer if it is ready. You cannot answer its questions or approvals: a person does. At most 8 children work at once and tasks go 3 levels deep. | `agent`, `base_branch`, `effort`, `isolation`, `mode`, `model`, `plan`, `project_id`, **`task`**, `timeout_seconds`, `title`, `wait` |
| `thread_wait` | Waits until a thread is done, or needs a person, or the time is up. Returns its last answer when it is done. | **`thread_id`**, `timeout_seconds` |
| `thread_send` | Sends a message to another thread. It is queued behind the running turn, or with delivery steer handed to the agent at once. Refused for archived threads, threads with more rights than this one, and threads waiting for a person. | `client_request_id`, `delivery`, **`message`**, **`thread_id`** |
| `thread_stop` | Stops the turn a thread is working on. Queued messages wait until a person resumes them. | **`thread_id`** |
| `schedule_create` | Sends a prompt on a schedule: to a new thread each time (default), or to an existing thread with thread_id (this thread's own id works). A thread's schedule never has more rights than this thread. | `agent`, `base_branch`, `effort`, `enabled`, `every_minutes`, `isolation`, `mode`, `model`, **`name`**, `plan`, `project_id`, **`prompt`**, `recurrence`, `thread_id`, `title` |
| `schedule_list` | Lists every schedule with its next run and the last error. | none |
| `schedule_delete` | Deletes a schedule made by this thread or by a thread it started. The threads it ran in stay. | **`schedule_id`** |
| `request_secret` | Asks the person for a password, an API key or a token on a private card, outside the conversation. You get the path of a file that holds it, readable for 24 hours, and never the secret itself. Never ask for a secret in chat. While the status is waiting, call again with the same name. | **`name`**, **`reason`**, `timeout_seconds` |

<!-- end of tools -->
