# Architecture

RustyCrew is one binary. It serves a web client, runs coding agents as child
processes and keeps every conversation in SQLite. The browser only renders state
and sends calls.

```
browser (crates/web, Leptos, wasm)
   |  WebSocket /ws: ClientFrame -> ServerFrame   (crates/proto)
crates/server   http, auth, hub, engine, mcp, scheduler
   |-- crates/store    SQLite, one writer thread
   |-- crates/agents   Claude Code, Codex and ACP drivers
   |-- crates/git      worktrees, checkpoints, diffs, commits, pull requests
   |-- crates/term     pseudo-terminals with replay
   `-- crates/browser  a Chromium browser of the machine, steered over a pipe
crates/cli      the `rustycrew` command
crates/peer     encrypted channel between a machine and its clients (docs/CONNECT.md)
crates/connect  the `rustycrew-connect` server, to reach machines from anywhere (docs/CONNECT.md)
crates/assets   the web client, embedded in the server and in Connect
crates/fake-agent  scripted agent speaking all three protocols, for tests
crates/platform  what differs between Unix and Windows, used by all of the above but proto
```

`proto` is the contract. Libraries (`store`, `agents`, `git`, `term`, `browser`) never
depend on each other or on `server`.

## Rules

1. The server owns side effects. A client never decides from its own clock or files.
2. UI and engine read `Capabilities`, never agent names.
3. A reply to a mutating call means "recorded", not "finished". Progress arrives as changes.
4. Changes carry whole entities and are idempotent. Only `Append` is a delta, and
   `seq` protects it: on a gap the client subscribes again.
5. Commit to the store first, then publish.
6. Never delete a worktree, branch or folder the user did not ask to delete.
7. Text is truncated on `char` boundaries.
8. Secrets (pairing codes, tokens) are stored hashed and never logged. The key made from a code
   is stored as it is until the code ends, because an encrypted pairing needs it.

## Engine

One actor (tokio task) per active thread, reached through an `mpsc` mailbox. It
owns the `agents::Session`, so everything about a thread is serialized. Calls to
different threads never wait for each other. The registry starts an actor on
demand and stops it after 15 idle minutes, which also ends the agent process.

A turn:

1. `MessageSend` is deduplicated by `client_key`, stored, answered.
2. Worktree creation if the thread needs one (`Starting`).
3. Baseline checkpoint `before turn N` as a hidden ref.
4. Agent spawned or reused, `Configure` if the config changed, `Prompt`.
5. Events become items. Text deltas are published at once and written to the store
   at most every 500 ms and when the row completes.
6. `TurnEnded`: open tool rows are closed, open requests are cancelled, the turn
   gets its status, usage and end time. The UI stops showing work here.
7. End checkpoint and change counts. The next queued message waits for it.
8. The next queued message starts, unless the queue is paused.

Stop pauses the queue. If the agent does not confirm within 10 seconds its process
is killed. After a server restart, running turns become `Interrupted`, their
requests are dropped and queues are paused.

Revert first refuses while a turn runs. Files are restored from the checkpoint
only if asked. The native conversation cannot be rewound by every agent, so the
next prompt starts a fresh native session carrying a bounded transcript of the
turns that remain. Switching agent and forking without native support use the same
transcript handoff.

A message marked `fresh` (`/clear`) also starts a new native session, but with nothing of
the turns before it. It is queued rather than given to a running turn, and a later handoff
begins at the last fresh message.

## Git

The `git` executable, never libgit2, so the user's config, hooks and credentials
apply. Every call has a timeout, `GIT_TERMINAL_PROMPT=0` and
`GIT_OPTIONAL_LOCKS=0`. Checkpoints are commits made with a temporary index and
kept under `refs/rustycrew/<thread>/<name>`; the user's index, HEAD and branches
are never touched.

Long operations (push, pull, pull request creation, clone) report to every client with
`GitProgress` frames: a step label, the last line git printed with any address cleaned of
its credentials, then one end frame (`done`, `failed` or `cancelled`). `GitCancel` ends
the program and what it started. One operation per thread, and one per clone address.

Reads that must stay cheap on big repositories (`GitTotals`, `GitBranches` pages, the
lines between hunks, `FilesGrep`) are bounded in time, size and count, and say when
they cut. Text search runs through a linear-time regular expression engine over the
files git would list, so `.gitignore` is respected.

## Machine access

- `EditorOpen` opens the folder of a thread or of a project in an editor of a fixed list found in the `PATH`, with arguments given
  one by one (no shell). It is offered only to a browser on the server's own machine: the
  peer must be loopback, the `Host` a loopback name, and no proxy header present.
- `SourceToolsGet` runs `git` and `gh` to say their versions and whether `gh` is signed in.
- `ProjectsScan` reads session folders of agents and the usual code folders, within a
  time and count limit, and never writes. Addresses are returned without credentials.
- `SessionsList` and `SessionImport` read the transcripts of Claude Code and Codex, and never
  write there. See [Past sessions](#past-sessions).
- `SkillsList` reads the head of `SKILL.md` files in the folders each agent uses. Skills
  linked from a project to somewhere outside it are ignored.
- `GET /api/projects/{id}/icon` serves a favicon found at fixed paths inside the project,
  typed from its content, under `nosniff` and a sandbox policy (an SVG can hold script).
- Terminals name themselves after the program in front of the shell (`busy` is set),
  else `Terminal 1`, `Terminal 2`, … in opening order for the thread.

## Browser

A thread and its agent share the pages of one browser. It is the Chrome, Chromium, Edge or
Brave of the machine, or the program of the settings; nothing is downloaded. It runs without a
window, with a profile of its own in `browser/` of the data folder, and speaks the DevTools
protocol over two pipes (`--remote-debugging-pipe`), so no port is opened. When the pipes close
the browser ends, whatever ended the server.

- `crates/browser` finds and starts the program and holds the few messages of the protocol that
  are used, written by hand. `crates/server/src/browser` holds the tabs. A tab is a record of the
  server: it outlives the browser, which stops after 5 minutes without anybody and opens the page
  again when somebody looks. Tabs are not stored: a restart of the server closes them.
- `BrowserWatch` starts the pictures (`Page.startScreencast`) for one client. The server sends a
  `Browser` frame and waits for `BrowserSeen` before the next one, so a slow client gets fewer
  pictures and piles up none. At most 30 a second; quality and size go down while the pictures
  take long to arrive, and a page that has come to rest is sent once more, sharp. The browser
  draws nothing when nobody watches.
- Several clients may watch one page. It takes the size of the panel that was used last.
- Lists of choices, questions (`alert`, `confirm`) and refused downloads are not in the picture.
  They are fields of the tab, and the client draws them.
- The tools `preview_*` of `/mcp` see the tabs of their own thread only. Whether a person is asked
  before one is used is up to the agent and the permission mode of the thread, as for every other
  tool. The server itself refuses them when the settings or the project say so, refuses what acts
  on a page while the thread plans, and refuses it while a person has control (`BrowserHold`).

## Windows

It runs natively on Windows 10 (1809) and 11. `crates/platform` holds what differs, one
module per concern, and the only calls to the Windows API made by hand are in its `win32.rs`.

- Every agent, terminal and git command runs in a job object that Windows ends with the
  server, even when that crashes. So there are no orphans to look for at the next start.
  The first process is created suspended and put in its job before it can start others.
- Stopping closes stdin, then sends Ctrl+Break, then ends the job. A git that was ended may
  leave `index.lock`; ours removes it unless another git may own it.
- `stop` asks a server to end: SIGTERM on Unix, a named event on Windows. Ctrl+C, closing the
  console and logging off count too, but Windows gives only five seconds for the last two.
- Programs are looked for on `PATH`, on the one in the registry, and where installers put
  them. For the script that npm writes (`claude.cmd`), the program behind it is started.
- Paths are shown and passed on as `C:\folder`, never `\\?\C:\folder`. The file API refuses
  device names, `file:stream`, `C:relative` and names with a final dot, compares without
  capitals, and sees through short names such as `GIT~1`.
- Junctions count as links. Git takes them for folders, so a checkpoint does not keep one,
  and a revert that finds one in its way stops and says so.
- The data folder, the database and `server.json` allow only the user and the system.
- `service install` writes a task that starts at logon and is tried again every minute,
  which is how a server that crashed comes back.

## Security

RustyCrew runs commands as the user, so access to it is access to the machine.

- Binds to 127.0.0.1 unless asked otherwise.
- `/peer` carries the encrypted link of [CONNECT.md](CONNECT.md) for the app. It refuses web
  pages, limits unfinished handshakes to 8 for each address, and knows a device by its key.
- Every route but `/healthz`, `/peer`, `/api/pair`, `/api/proof` and static files needs a device session.
- Pairing codes work once, expire after 15 minutes and go with the device that made them.
  Wrong codes are rate limited; a valid one always works, since everybody behind a proxy
  shares one address.
- The WebSocket upgrade and cookie-authenticated writes require an `Origin` equal to
  the `Host`, and `Host` must be a loopback name, an IP address or an allowed host
  name (DNS rebinding).
- Read-only devices follow conversations and the changes of each thread, not of other
  branches, commits and pull requests, which are not listed to them either. They cannot
  change anything, open or see a terminal, read the commands of a project, or browse files,
  folders and devices.
- `/api/proof/{challenge}` is open too. It shows that the server knows the key in
  `server.json` without telling it. The desktop app asks before it sends its session:
  another program may have the port of a server that crashed.
- Pages of the browser are strangers. The browser has no session of RustyCrew, and a rule of its
  resolver keeps every page from the port of the server, on top of the `Origin` check. Only
  `http` and `https` addresses open. An agent may open this machine and the internet, not the
  local network, unless the person opened that host in the same tab; the address that the
  page really came from is checked again before each use. Texts of a page reach the agent marked
  as not to be trusted. Nothing of a page or an agent gets into the arguments of the browser.
  Read-only devices do not know that there are pages.
- Agent environment variables are write-only: clients receive a placeholder.
- File calls resolve symlinks and refuse to leave the workspace.
- Uploaded files are served with `nosniff`, a restrictive CSP and `attachment`
  unless they are images.
- Calls that show file text or search the machine (`FilesGrep`, `GitFileLines`,
  `SkillsList`, `ProjectsScan`, `SessionsList`, `PrSearch`, `FilesResolve`) need a full-access device.

## Models

RustyCrew keeps no list of models and downloads none. It offers what the agent reports when it is
started without a prompt (`agents/probe`), and any id the user types.

- Claude Code answers `initialize` with its rows. A name such as `opus` and the model it stands for
  are one row, under the id of the model. On a cloud or a gateway the row keeps the value that the
  program gave, since the other id may be refused there. Names, levels, fast mode and thinking
  come from the fields of the row; an option it does not mention is not shown. Rows marked
  `overflow` are `legacy`.
- Codex answers `model/list`, with its default, the default level and the service tiers of each
  model. One with an `upgrade` is `legacy`.
- `agents/models` turns a `RunConfig` into the words of the program (`Native`). A level or an option
  that the model does not have is left out. A model that is not listed goes as it is, with its
  level when another model of the agent has that level.
- A new thread starts with the default model that the program names. If it names none, nothing is sent.

## Network

RustyCrew calls no address on the internet by itself. The server opens connections to the Connect
server that the user linked (`server/connect/dial`) and to nothing else. Agents, `git` and `gh` are
programs of their own. The Android app asks GitHub for a new version when the user presses the button.

A thread can change its project (`ThreadMove`): it goes on in the folder of that project and
tells the agent the conversation again. `ProjectFromThread` makes a project of the folder of a
thread that has none, which keeps its session.

## Past sessions

`agents/history` reads what Claude Code and Codex keep on disk; `server/api/sessions` lists it
by project and `engine/import` makes threads of it.

- A list looks at the head and the tail of each file. The result is kept in `session_files` by
  size and date, so that the next list only asks for the dates. Messages are counted in the
  background (`counting`), from where the last count stopped.
- Files are read line by line. An import keeps the first message, the newest 4,000 rows and at
  most 48 MB, and says how much was left out. Lines over 32 MB and broken ones are skipped.
- An imported thread arrives read. The ten newest of the last three days stay among the active
  threads, the others arrive settled. What was taken back in Claude Code (a branch that no longer
  leads to the last message) is left out.
- Before each message, what was said elsewhere since is brought in. Then the message resumes the
  same session. If the session is open somewhere else at that moment, the agent goes on with a
  copy, and the thread says so, even when an agent of the thread was still running here.
- That a session is open is known from `~/.claude/sessions` for Claude Code, and on Linux from the
  files that running `codex` programs hold. On macOS and Windows an open Codex is not noticed.
  The agents of this server do not count.
- `imports` remembers the session of each thread: importing it again gives that thread, with
  what was said elsewhere since then. Agents that share their files count as one.
- Sessions started here (`own_sessions`, which outlives their threads), those of a worktree of the
  data folder and one-shot prompts of this server are not listed.
- A worktree that is gone counts for its repository. Sessions whose folder is gone, and that no
  project can be found for, are listed together at the end, and are imported into a project of
  the user's choice or into none.
- A thread that works in a worktree the user made has `workspace.borrowed`: deleting the thread
  never removes that worktree.

## Data folder

`$RUSTYCREW_HOME`, else `$XDG_DATA_HOME/rustycrew`, else `~/.local/share/rustycrew`
(on Windows `%LOCALAPPDATA%\rustycrew` instead of the last two):
`rustycrew.sqlite`, `machine.key` (the identity of the machine for phones: back it up with the
database), `attachments/`, `worktrees/<project>/<branch>/`, `scratch/<name>/`,
`logs/`, `browser/` (the profile of the browser). Threads without a project belong to one hidden project whose folder is `scratch/`,
and each works in a folder of its own there. It is no git repository, unless the data folder
is inside one: then it is its own, so that the thread leaves the one around it alone.
