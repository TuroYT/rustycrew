# Architecture

RustyCrew is one program. It serves a web client, runs coding agents as child processes and keeps
every conversation in SQLite. The browser shows the state and sends calls; it decides nothing.

New here? Read [The crates](#the-crates) and [The path of a message](#the-path-of-a-message), then
the recipe for what you want to add. [WEB.md](WEB.md) has the details of the web client.

- [The crates](#the-crates)
- [Rules](#rules)
- [The path of a message](#the-path-of-a-message)
- [Add a call](#add-a-call), [an agent](#add-an-agent), [a screen](#add-a-screen)
- [Debug](#debug)
- [Reference](#reference): engine, git, machine access, Windows, security, data folder

## The crates

An arrow means "depends on". `cli` and `desktop` also use `proto` directly, and `cli` uses `git` and
`store` for `doctor` and `devices`; these are left out.

```mermaid
flowchart TD
    web["web<br>the page, Leptos, wasm"]
    cli["cli<br>the rustycrew command"]
    desktop["desktop<br>the window"]
    server["server<br>http, auth, hub, engine, mcp, scheduler"]
    connect["connect<br>the Connect server"]
    store["store<br>SQLite"]
    agents["agents<br>Claude Code, Codex, ACP"]
    git["git<br>worktrees, diffs, pull requests"]
    term["term<br>terminals"]
    browser["browser<br>web pages"]
    proto["proto<br>the contract"]

    web --> proto
    cli --> server
    desktop --> server
    server --> store & agents & git & term & browser
    server --> proto
    store & agents & git --> proto
    web -. "WebSocket /ws" .-> server
    server -. "dials out, if linked" .-> connect
```

| Crate | What it does |
|---|---|
| `proto` | The contract: plain data that compiles for the server and for `wasm32`. Calls are in `rpc.rs`, frames in `wire.rs`. |
| `server` | Ties the others together. `http` and `auth` let clients in, `api` answers calls, `engine` runs threads, `hub` tells clients what changed, `mcp` gives tools to agents, `scheduler` starts tasks. |
| `store` | SQLite, with one thread that writes. The schema and its migrations are in `schema.rs`. |
| `agents` | One driver for each protocol. It turns what an agent says into `AgentEvent`s and knows nothing about threads or clients. |
| `git` | Runs the `git` and `gh` programs. |
| `term` | Pseudo-terminals that can replay their recent output. |
| `browser` | Finds a Chromium browser of the machine and steers it over a pipe. |
| `web` | The page. It is compiled apart. |
| `assets` | The compiled page, embedded in the server and in Connect. |
| `cli`, `desktop` | The two programs that start a server. |
| `platform` | What differs between Unix and Windows, used by most native crates. The diagram leaves it out. |
| `fake-agent` | A scripted agent that speaks the three protocols, for tests. |
| `connect` | The `rustycrew-connect` server, to reach machines from anywhere: [CONNECT.md](CONNECT.md). `connect/api` has the types it shares with the page. |
| `peer` | The encrypted channel between a machine and its clients, through Connect. |
| `mobile` | The core of the two apps: [ANDROID.md](ANDROID.md), [IOS.md](IOS.md). |

`store`, `agents`, `git`, `term` and `browser` never depend on each other or on `server`.

## Rules

1. The server owns side effects. A client never decides from its own clock or files.
2. UI and engine read `Capabilities`, never agent names.
3. A reply to a mutating call means "recorded", not "finished". Progress arrives as changes.
4. Changes carry whole entities and are idempotent. Only `Append` is a delta, and `seq` protects
   it: on a gap the client subscribes again.
5. Commit to the store first, then publish.
6. Never delete a worktree, branch or folder the user did not ask to delete.
7. Text is truncated on `char` boundaries.
8. Secrets (pairing codes, tokens) are stored hashed and never logged. The key made from a code
   is stored as it is until the code ends, because an encrypted pairing needs it.
   What a user hands to an agent is a `SecretText` on the way and then a private file for a day
   (`secrets.rs`): no row, event or log line has it.

## The path of a message

```mermaid
sequenceDiagram
    participant C as Composer (web)
    participant S as Socket and api (server)
    participant E as Thread actor (engine)
    participant D as Store
    participant A as Agent driver
    participant H as Hub

    C->>S: MessageSend
    S->>E: Engine::send
    E->>D: save the message and its turn
    E->>H: publish the change
    E-->>C: reply, "recorded"
    H-->>C: Thread frame, seq N
    E->>E: worktree, setup commands, snapshot
    E->>A: Prompt
    loop while it works
        A-->>E: AgentEvent (Item, Append, Request)
        E->>D: save the row
        E->>H: publish
        H-->>C: Thread frame, seq N+1, N+2, …
        Note over E,D: streamed text is published at once and saved at most every 500 ms
    end
    A-->>E: TurnEnded
    E->>D: status, usage, snapshot after the turn
    E->>H: publish the end
```

| Step | Where |
|---|---|
| The field builds the call | `web/src/composer/mod.rs` |
| It goes over the WebSocket | `web/src/net/mod.rs`, then `server/src/http/socket.rs` |
| The device is checked, the call is dispatched | `server/src/http.rs`, `server/src/api/mod.rs` |
| The thread starts a turn, steers or queues | `server/src/engine/queue.rs`, `turn.rs` |
| The agent's process is started or reused | `server/src/engine/session.rs`, `agents/src/lib.rs` |
| Its lines become events | `agents/src/{claude,codex,acp}/machine.rs` |
| Events become rows, saved and published | `server/src/engine/timeline.rs`, `hub.rs` |
| The page applies the change | `web/src/state/thread.rs` |
| The conversation shows it | `web/src/thread/` |

An approval goes back the same way: `RequestRespond` to the actor, `AgentCommand::Respond` to the
driver.

## Add a call

`ThreadFork` is a small one to copy.

1. **Declare it** in `proto/src/rpc.rs`: one line in `rpcs!` with its fields and the type of its
   reply. `read` lets read-only devices use it. Use `private` if it shows files or devices, `write`
   if it changes something.
2. **Answer it** in `server/src/api/mod.rs`. The compiler points at the `match` that misses it. Put
   the work in the file of its subject. Errors are written for the user, since the page shows them
   as they are: `invalid("…")`, `conflict("…")`, `not_found("…")`.
3. **Tell the others.** If it changes something, save it, then publish a `ShellChange` or a
   `ThreadChange`. Clients update from that and not from the reply.
4. **Answer it in the demo**, `web/src/demo/mod.rs`, so that the screen can be seen without a
   server.
5. **Call it** from the page with `app.run(…)`: [WEB.md](WEB.md#call-the-server).
6. **Test it** in `server/src/api/tests.rs`. `World::new()` is a server in a temporary folder with
   the fake agent.

If an older page can no longer talk to the new server, raise `PROTOCOL_VERSION` in
`proto/src/lib.rs`. The page then asks to be reloaded.

## Add an agent

**It speaks the [Agent Client Protocol](https://agentclientprotocol.com).** Users can add it in the
settings without any code. To list it for everybody, add a line to `BUILT_IN` in
`server/src/catalog.rs`. A logo goes in `web/src/ui/icon.rs`, and only to name the agent.

**It has a protocol of its own.** Then it needs a driver:

1. A variant of `Driver` in `proto/src/agent.rs`.
2. A module in `agents/src/` with `start` and `capabilities`, and its lines in `agents/src/lib.rs`.
   Copy the shape of `codex`: `machine.rs` turns lines into events without any process, so that it
   can be tested with recorded lines. The file next to it owns the process.
3. A probe in `agents/src/probe.rs`: installed, signed in, which models. It must not send a prompt.
4. The protocol in `crates/fake-agent`, and tests in `agents/tests/`.

A driver always ends a turn with `TurnEnded` and a session with `Exited`. The engine reads
`Capabilities` for everything else, so the rest of the code should not need the agent's name.

Tests never call a paid service. The ones that need the real program are in `agents/tests/real.rs`,
marked `#[ignore]`.

## Add a screen

A screen of the page is a `Route`, a settings page is a `Section`, and a tab of the right panel is a
`Surface`. The steps are in [WEB.md](WEB.md#add-a-screen-a-page-or-a-tab). Its look follows
[DESIGN.md](../DESIGN.md).

## Debug

**Run it apart from your own data.** Agents, threads and pairings then stay out of the way:

```sh
cd crates/web && trunk build --cargo-profile dev && cd ../..
cargo run -p rustycrew -- --home /tmp/crew --port 4600
```

**Without a real agent.** Build the scripted one and give it as the command of Claude Code in
**Settings > Providers**. Words in your message choose what it does, such as `edit`, `ask`, `plan` or
`limit`. `rustycrew-fake-agent` alone prints the list.

```sh
cargo build -p rustycrew-fake-agent     # target/debug/rustycrew-fake-agent
```

**Logs** are in `/tmp/crew/logs`. `RUST_LOG=rustycrew_server=debug` says more, also in the terminal.

**The page.** `?demo=1` in a debug build needs no server state. Frames are JSON text: the network tab
of the browser shows them under `/ws`. Panics go to the console.

**The database** is plain SQLite: `sqlite3 -readonly /tmp/crew/rustycrew.sqlite .schema`.

**One test:** `cargo test -p rustycrew-server --lib engine::`. Tests start the fake agent and make git
commits in temporary folders.

**The guide.** Four lists in [docs/guide](guide/) come from the code: settings, shortcuts, commands and
tools. When a test says that a page "no longer says what the code does":

```sh
RUSTYCREW_WRITE_GUIDE=1 cargo test -p rustycrew -p rustycrew-server -p rustycrew-web guide
```

## Reference

### Engine

Each active thread has one actor, a tokio task reached through a mailbox. It owns the
`agents::Session`, so everything about a thread happens in order, and threads never wait for each
other. An actor starts on demand. After 15 idle minutes it stops, and the agent's process with it.

A turn:

1. `MessageSend` is deduplicated by `client_key`, stored, answered.
2. The worktree is created if the thread needs one, and the setup commands of the project run.
3. A checkpoint of the files is taken as a hidden ref.
4. The agent is started or reused, `Configure` if something changed, then `Prompt`.
5. Events become items. Text is published at once and stored at most every 500 ms, and when its
   row is complete.
6. `TurnEnded`: open rows are closed, open requests cancelled, the turn gets its status, usage and
   end time. The page stops showing work here.
7. The end checkpoint and the counts of changes. The next queued message waits for them.
8. The next queued message starts, unless the queue is paused.

Stop pauses the queue. If the agent does not confirm within 10 seconds, its process is killed.
After a restart of the server, running turns become `Interrupted`, their requests are dropped and
queues are paused. Unless `resume_after_restart` is off, `engine/resume.rs` then plans when those
threads go on by themselves.

Revert is refused while a turn runs. Files are restored only if asked. Not every agent can rewind
its conversation, so the next prompt starts a new session with a bounded transcript of the turns
that remain. Switching agent, and forking where the agent cannot, use the same transcript. A
message marked `fresh` (`/clear`) also starts a new session, with nothing of what came before.

A side conversation (`ThreadSide`, `engine/side.rs`) is a thread whose origin is `Side`. It starts in
a copy of the session of its thread when the agent can fork and is idle, else with a transcript, also
while a turn runs there. Nothing is written in the main thread. It shares the workspace without
owning it, so it takes no checkpoints, and it is archived, moved and deleted with its thread.

### Git

The `git` program and never libgit2, so that the user's configuration, hooks and credentials apply.
Every call has a timeout, `GIT_TERMINAL_PROMPT=0` and `GIT_OPTIONAL_LOCKS=0`. Checkpoints are
commits made with a temporary index and kept under `refs/rustycrew/<thread>/<name>`. The user's
index, HEAD and branches are never touched.

Push, pull, clone and pull request creation report to every client with `GitProgress` frames: a
step, the last line of git without credentials, then one end frame. `GitCancel` ends the program and
what it started. There is one operation at a time for each thread and for each clone address.

`PrMerge`, `PrCommentAdd`, `PrReviewAdd` and `PrCheckout` each stand for a click. A merge and a review
name the commit that was on screen, and are refused once there is a newer one. `PrThread` makes a
worktree on the branch of a pull request without the setup commands of the project.

`api/wake.rs` asks `gh` about the open pull requests of watched threads and sends their agent one message
for what is new. What was told is stored by address of the pull request, after the message was accepted
under a key made from the news: neither a restart nor a second thread repeats it. At most 5 in a row
go out without a message of the person. Texts from GitHub only stand inside a JSON block that is announced
as untrusted. Checks and bots are not heard on the pull request of a stranger, nor a bot that the person
did not name. No bot is heard either once anybody unknown wrote on the pull request, or when a part of it
is missing from the answer: a bot can repeat what it was told. `gh pr checkout` and the worktree made for
it run with the git hooks off, since a branch can bring its own. Switching, fetching, pulling and other
new worktrees run hooks only when `core.hooksPath` is not set and the common `hooks` folder is a real one
with nothing but regular files (`git/src/hooks.rs`).

Reads that must stay cheap on big repositories (`GitTotals`, `GitBranches`, `GitFileLines`,
`FilesGrep`) are bounded in time, size and count, and say when they cut.

### Machine access

- `EditorOpen` starts an editor of a fixed list found in the `PATH`, without a shell. Only a browser on
  the server's own machine may ask: loopback peer, loopback `Host`, no proxy header.
- `ProjectsScan` reads the session folders of agents and the usual code folders, within a time and
  count limit, and never writes. Addresses are returned without credentials.
- `SkillsList` reads the head of `SKILL.md` files in the folders each agent uses. Skills linked from a
  project to somewhere outside it are ignored.
- `GET /api/threads/{id}/media` serves a picture, video or sound of a thread's workspace to a device
  with full access, whole or one range of it. Only types told by the first bytes are served, never a
  page or an SVG, under `nosniff` and a sandbox policy.
- `GET /api/threads/{id}/pdf` draws a page of a PDF of the workspace (`server/pdf`, with `hayro`)
  as a PNG, or hands out the file as a download. The file is read and drawn by a short-lived child,
  the same program (`pdf_worker`, first thing in `main`), with a ceiling of memory that it sets on
  itself (on macOS the server watches it), killed after 30 seconds. At most two at once, 50 MB and
  8 million pixels; a file that stopped its child is not tried again until it changes. Clients never
  run what a PDF carries.
- `GET /api/projects/{id}/icon` serves a favicon from fixed paths in the project, typed from its
  content, under `nosniff` and a sandbox policy, because an SVG can hold script.

### Browser

A thread and its agent share the pages of one browser of the machine. It runs without a window, with a
profile of its own in `browser/` of the data folder, and speaks the DevTools protocol over two pipes
(`--remote-debugging-pipe`), so no port is opened. When the pipes close the browser ends, whatever ended
the server.

- `crates/browser` finds and starts the program and holds the few messages of the protocol that are used,
  written by hand. `crates/server/src/browser` holds the tabs. A tab is a record of the server: it outlives
  the browser, which stops after 5 minutes without anybody and opens the page again when somebody looks.
  Tabs are not stored: a restart of the server closes them.
- `BrowserWatch` starts the pictures (`Page.startScreencast`) for one client. The server sends a `Browser`
  frame and waits for `BrowserSeen` before the next, so a slow client gets fewer pictures and piles up
  none. There are at most 30 a second. Quality and size go down while they take long to arrive, and a page
  that has come to rest is sent once more, sharp. The browser draws nothing when nobody watches.
- Several clients may watch one page. It takes the size of the panel that was used last.
- Lists of choices, questions (`alert`, `confirm`) and refused downloads are not in the picture. They are
  fields of the tab, and the client draws them.
- The tools `preview_*` of `/mcp` see the tabs of their own thread only. Whether a person is asked first is
  up to the agent and the permission mode of the thread, as for every other tool. The server itself refuses
  them when the settings or the project say so, and refuses what acts on a page while the thread plans or a
  person has control (`BrowserHold`). Taking control ends an act that waits. It ends by itself when the
  page was on no screen for a minute.
- From the first use by an agent, each request of a tab waits for a word of the server (`guard.rs`): those
  of its frames, workers and popups too. What leads to the local network fails there.

### Windows

`crates/platform` holds what differs, one module for each concern. The calls to the Windows API made
by hand are in its `win32.rs`.

- Every agent, terminal and git command runs in a job object, which Windows ends with the server even
  after a crash. The first process is created suspended and put in its job before it can start others.
- Stopping closes stdin, sends Ctrl+Break, then ends the job. A git that was ended may leave
  `index.lock`; ours removes it unless another git may own it.
- `stop` asks a server to end: SIGTERM on Unix, a named event on Windows.
- Programs are looked for on `PATH`, on the one in the registry, and where installers put them. For
  a script that npm wrote (`claude.cmd`), the program behind it is started.
- Agents start with `NoDefaultCurrentDirectoryInExePath`, so a program in the project is not taken for a
  command. A path on another drive or network share is outside the workspace, and is not looked up.
- Paths are shown as `C:\folder`, never `\\?\C:\folder`. The file API refuses device names,
  `file:stream`, `C:relative` and names with a final dot, compares without capitals, and sees through
  short names such as `GIT~1`.
- Junctions count as links. Git takes them for folders, so a checkpoint does not keep one, and a
  revert that finds one in its way stops and says so.

### Security

Access to RustyCrew is access to the machine. The version for users is in the
[guide](guide/security.md).

- It binds to 127.0.0.1 unless asked otherwise.
- `/peer` carries the encrypted link of [CONNECT.md](CONNECT.md) for the app. It refuses web pages,
  limits unfinished handshakes to 8 for each address, and knows a device by its key.
- Every route but `/healthz`, `/peer`, `/api/pair`, `/api/proof` and static files needs a device
  session.
- Pairing codes work once, expire after 15 minutes and go with the device that made them. Wrong codes
  are rate limited. A valid one always works, since everybody behind a proxy shares one address.
- The WebSocket and writes with a cookie need an `Origin` equal to the `Host`. The `Host` must be a
  loopback name, an IP address or an allowed name, against DNS rebinding.
- Read-only devices follow conversations and the changes of each thread. Calls marked `private` or
  `write` in `proto/src/rpc.rs` are refused to them.
- `/api/proof/{challenge}` shows that the server knows the key in `server.json` without telling it. The
  desktop window asks before it sends its session, since another program may have taken the port.
- Pages of the browser are strangers. The browser has no session of RustyCrew, and a rule of its resolver
  keeps every page from the port of the server, on top of the `Origin` check. Only `http` and `https`
  addresses open. An agent may open this machine and the internet, not the local network, unless the person
  opened that host in the same tab, at the address it had then. The page of a tab that an agent uses can
  load nothing from there either. The addresses that the page and what is in it really came from are
  checked again before each use, which also finds a WebSocket and a name that changed in between: neither
  can be stopped before it is sent. Texts of a page, those in errors included, reach the agent cut and
  marked as not to be trusted. Nothing of a page or an agent gets into
  the arguments of the browser.
- Environment variables of agents are write-only: clients receive a placeholder.
- A folder becomes a project only once a person vouched for it (`server/api/trust`). Git, agents,
  terminals, actions and schedules all need a project, so nothing starts in a folder before that.
  `ProjectAdd`, `ProjectClone`, `SessionImport` and `ImportApply` are refused with
  `RpcError::untrusted`; the client asks, and calls again with that `UntrustedFolder` as `trust`. It
  is compared in full, so a yes to a question that did not show an outside repository does not count.
  That repository is found by reading files, as nothing turns off the settings of a repository for git.
  A `.git` that is neither plainly a repository nor plainly none is refused: do not teach the reader
  more of git's corners.
  `FoldersUntrusted` tells what to ask about several folders at once. Git is not started in the folder
  before that, except by a clone, which reads where its own copy is. A clone is always asked about and
  never lands on the path of a stored project or thread. Before anything starts in a worktree that
  RustyCrew did not make, `trust::check_borrowed` asks again whether the project still names it. No tool of `mcp` adds a folder. Exempt are folders that the server made
  and worktrees that the repository of a project names itself. Every row of `projects` is trusted:
  add no other way to write one.
- `AgentSetupRun` takes the id of an agent and an action. The command comes from a fixed table
  (`server/api/agent_setup`) and runs as the program of a terminal, never typed into a shell. A sign-in
  gets the folder of the account from the entry, not its other variables.
- MCP servers of the settings (`server/tooling`, `agents/tooling`) are given for each session: to Claude Code
  in a private file that is deleted once it has started, to the others through standard input. No value is on a
  command line or in a variable, which every program of the agent would see. A server that is turned off is denied
  to Claude Code by name, found or not. Codex refuses names it does not know, so the thread warns when a file of
  Codex cannot be read. The agents' own files are read for the names of their servers and never written. `AgentToolsGet`
  sends names and kinds only, and an error about such a file says the line, not the text.
- File calls resolve symlinks and refuse to leave the workspace.
- Uploads are served with `nosniff`, a strict policy, and as `attachment` unless they are images.
- Calls that show file text or search the machine (`FilesGrep`, `GitFileLines`, `SkillsList`,
  `ProjectsScan`, `SessionsList`, `PrSearch`, `FilesResolve`) need a full-access device.

### Models

RustyCrew keeps no list of models and downloads none. It offers what the agent reports when it is
started without a prompt (`agents/probe`), and any id the user types.

- Claude Code answers `initialize` with its rows. A name such as `opus` and the model it stands for
  are one row, under the id of the model, and no other row answers to that id. On a cloud or a
  gateway the row keeps the value that the program gave, since the other id may be refused there.
  Names, levels, fast mode and thinking come from the fields of the row; an option it does not
  mention is not shown. Rows marked `overflow` are `legacy`.
- Codex answers `model/list`, with its default, the default level and the service tiers of each
  model. One with an `upgrade` is `legacy`.
- `agents/models` turns a `RunConfig` into the words of the program (`Native`). A level or an option
  that the model does not have is left out. A model that is not listed goes as it is, with its
  level when another model of the agent has that level.
- When no model is chosen, none is sent: the program runs the one that the user set in it. The
  probe asks which one that is, to show it (`get_settings` of Claude Code, `config/read` of Codex;
  the default of the list when there is no answer). `set_model` without a model means the default
  of the account, so a Claude Code that had a chosen model starts again when the choice is
  taken back.
- The models of Claude Code and Codex are those of the last probe, which runs again when the list
  is opened. An ACP agent tells more in a session, so its last session comes first.

### Network

By itself the server makes one request on the internet: `server/updates` asks GitHub for the latest
release at start and once a day, while `check_updates` is on. It sends no version and no id. It also
connects to the Connect server that the user linked (`server/connect/dial`). Agents, `git` and `gh` are
programs of their own, and so are the installers that a person starts from the page of a provider.
The Android app asks GitHub for a new version when the user presses the button.

Rate limit resets (`server/resets`) reach the internet only when a device with full access asks.
For Claude Code, and only with `claude_resets` on, the server reads the sign-in file and calls
`api.anthropic.com`: `GET /api/oauth/usage?cedar_ember=1` to list, `POST
/api/organizations/{id}/reset_rate_limits` to use one. For Codex it starts `codex app-server` and
asks it, which talks to OpenAI by itself. Only a reset named by the last list can be used, one at a
time for each sign-in, and a request without an answer keeps its id for the next try.

The other exception is dictation (`server/dictation`), with an OpenRouter key that the owner saved:
it calls `openrouter.ai` when a device with full access sends sound, or asks for the list of models.

- A client sends 16 kHz samples through `DictationAudio` and gets `ServerFrame::Dictation` events.
  The key never leaves the server, and clients only learn whether there is one.
- The live model is reached over `/api/alpha/realtime` and asked for final words at each pause
  (`dictation/ear`). The pieces it did not write are kept, and written through
  `/api/v1/audio/transcriptions` when it is missing or goes away.
- Only the ElevenLabs Scribe protocol is spoken live (`dictation/scribe`).
- Tests use `dictation/fake`, never OpenRouter. `serve --test-openrouter PORT` (hidden) points a
  server at it, on this computer only.

A thread can change its project (`ThreadMove`): it goes on in the folder of that project and
tells the agent the conversation again. `ProjectFromThread` makes a project of the folder of a
thread that has none, which keeps its session.

### Past sessions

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

### Import from T3 Code

`server/src/t3` reads what T3 Code keeps in `T3CODE_HOME`, or `~/.t3`: `settings.json`,
`client-settings.json`, `keybindings.json` and the projects in its database, which
`store::foreign` opens read-only without creating a file next to it. What is read is compared with
what RustyCrew has by plain functions, one table for each kind (`agents`, `rows`, `prefs`,
`shortcuts`, `projects`). The same pass makes the preview and the import. The client only sends the
ids of the chosen lines: the files are read again, so that nothing can be slipped in between. Values
marked as secret are not read, those of other environment variables are never sent or logged.
Preferences belong to the browser, which compares and writes them itself. Only the machine itself,
with full access, may preview or import: a page on this computer, or `rustycrew import-t3-code`.
Conversations are left to [past sessions](#past-sessions).

### Data folder

`$RUSTYCREW_HOME`, else `$XDG_DATA_HOME/rustycrew`, else `~/.local/share/rustycrew`. On Windows
`%LOCALAPPDATA%\rustycrew` replaces the last two. What is in it is in the
[guide](guide/settings-and-data.md#the-data-folder).

Threads without a project belong to one hidden project whose folder is `scratch/`, and each works in a
folder of its own there. That folder is no git repository, unless the data folder is inside one: then
it is its own, so that the thread leaves the one around it alone.
