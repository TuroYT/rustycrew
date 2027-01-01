# Changelog

All notable changes to this project are written here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.5.0] - 2027-01-02

Not tried yet: the list of all machines in a real browser, with real machines; the app for iPhone and
iPad on a real device, with a real machine, a camera or Face ID.

### Added

- Merge, comment, approve or request changes on a GitHub pull request from its tab, check out its
  branch, and start a thread on any pull request of the list. A thread can also wake its agent when a
  check fails or a review arrives: off until you turn it on.
- **Add provider** can add a second account of Claude Code or Codex. Each account has a folder of its own
  for its sign-in, its settings and its skills.
- The page of a provider installs the agent, signs in to it and updates it, in a terminal that you see.
- **Settings > MCP & skills**: MCP servers that every agent gets, and the servers and skills of Claude Code
  and Codex, each of which can be turned off for RustyCrew. The agents' own files are not changed.
- Codex: plan mode. The plan is a card that waits for your decision, and until then its sandbox lets
  Codex write nowhere.
- Codex: **Auto-accept edits**. Changes to files in the folder of the thread go through, commands still
  ask. Files outside of it, `.git`, `.codex` and `.agents` ask as well.
- Codex: `/compact` summarizes the conversation, and `/goal` gives Codex a goal that it works on turn
  after turn. **Stop** pauses the goal.
- Side conversations. `/side` and a question, or `/btw`, asks about a thread in a tab beside it. The
  agent knows what was said in the thread; the thread goes on with its work and nothing is added to it.
  Selected words of an answer can be asked about the same way, and **Add to thread** puts an answer
  from the side in your next message.
- An agent can ask for a password or a key on a card outside the conversation, with the new tool
  `request_secret`. It gets the path of a private file, deleted after 24 hours.
- A message that holds an API key or a private key says so before it is sent, and can put the key in
  such a file instead.
- Connect: the owner can delete the account of a member, with its sessions, machines and links.
- The computer no longer falls asleep while an agent works (Linux, macOS and Windows). Turn it off
  with "Keep the computer awake" in Settings > General.
- You are told when a newer RustyCrew is out. The server asks GitHub when it starts, then
  once a day, and sends nothing about you. Turn it off with "Look for new versions" in Settings > About.
- PDF files of the folder open page by page, with zoom.
- Answers show the pictures, videos and sounds of the project folder that they name, as a
  Markdown image or as a path on its own line. A picture opens large when clicked. Those
  of websites stay links. Agents are told so.
- A file written in a terminal, such as `src/main.rs:12`, opens with Ctrl+click or from the menu.
- **All machines**, in the sidebar and on the page of a Connect account, lists the threads of every machine that
  approved this browser. Those that wait for you come first. The search of the sidebar and the command
  palette cover the other machines too.
- A machine that is off keeps its last known threads in that list, with the time it was last seen. One that
  has not approved the browser, refuses browsers or does not answer says so.
- GitHub Copilot is listed with the other agents, through `copilot --acp`. It needs Copilot CLI
  installed and signed in. Tried with the fake agent only, not with the real program yet.
- An app for iPhone and iPad with the same core and the same page as the Android app: pairing by QR code, link or
  code, Connect, several machines, sharing from other apps, and a lock with Face ID. You build it
  yourself on a Mac. It has no notifications, because Apple asks for a paid account for them:
  [docs/IOS.md](docs/IOS.md).
- The choices of the snooze menu can be changed in **Settings > Threads**.
- Project actions have an icon and can have a keyboard shortcut.

### Changed

- RustyCrew Connect takes 160 sockets of browsers for each account instead of 64, since a page now has one
  for each machine that is online.

### Fixed

- The list of skills and the past sessions of a second account are read from the folder of that account.
- Agents that their installer put in `~/.local/bin` or `~/.opencode/bin` are found when the server was
  started with a shorter `PATH`.
- **Retry** searches the messages again when a search in the sidebar failed. It did nothing before.
- On a Mac, **Show 30 days** and **Show 90 days** are on `Cmd+Alt+3` and `4`: the system keeps
  `Cmd+Shift+3` and `4` for screenshots.
- The import from T3 Code keeps your shortcut for dictation.

### Security

- Plan mode with Claude Code: RustyCrew now asks you before every command, tool or file change that is
  not known to only read. Before, a rule like "always allow" in the settings of Claude Code let a command
  write while it planned.
- Codex no longer keeps what you allowed for the session by itself, except for commands in its sandbox.
  RustyCrew remembers it, and asks again in plan mode.

## [0.4.5] - 2027-01-01

### Security

- A thread that an agent started no longer runs the setup commands of its project while it plans,
  even with full access.

## [0.4.4] - 2026-12-31

### Fixed

- A message that was refused no longer comes back and gets answered twice after a restart.
- A message sent while an agent was starting a new conversation is no longer marked as read without
  having reached it. It goes back to the front of the queue.
- A sub-agent that cannot be saved no longer holds back the next turn of its thread.
- On Windows, two checkpoints taken at the same moment no longer make one of them fail.

## [0.4.3] - 2026-12-31

Not tried yet: these fixes with real agents inside RustyCrew, and on Windows and macOS by hand.

### Security

- Plan mode now holds with OpenCode, Gemini CLI and the other agents of the Agent Client Protocol,
  also in **Accept edits** and **Full access**. Until you approve the plan, only reading and searching
  in the folder of the thread go without a question. An agent that has no plan mode, or does not enter
  it, is not sent your message, and the thread says so.
- An agent that plans can no longer get work done through other threads: what it starts or schedules
  plans too, and it cannot message or stop a thread that does not plan.
- The runs of a task that an agent scheduled now count among the threads it may have, 8 at work and 3
  levels. They never get more rights than its thread has when they start.
- With the GitHub CLI signed in, the install scripts check that GitHub built the archive from the tag
  of the release. `RUSTYCREW_SKIP_ATTESTATION=1` leaves that out.
- The guide tells that a browser sends the session cookie to every server on the same host name, and
  how to give RustyCrew a name of its own.

### Fixed

- Starting RustyCrew while another process is creating or updating the same database now waits for
  it, up to a minute, instead of failing with "database is locked" after 5 seconds.
- RustyCrew started right after its server was killed no longer says that it is already running.
- A thread no longer stays "working" when the database fails at the end of a turn. Messages waiting
  in the queue are kept and leave once it works again.
- An agent that fails to restart keeps its conversation. A new one starts only when the agent says
  the old one does not exist, or refuses it twice in a row.
- One damaged row no longer stops the server from starting. Removing a project or cloning is refused
  while a row cannot be read.
- Stopping an agent by force no longer loops while the database fails.
- A turn cut off by a crash is resumed by itself according to its last sign of life, not its start.

## [0.4.2] - 2026-12-31

Not tried yet: the question in the desktop and Android apps, and on Windows and macOS by hand.

### Security

- RustyCrew asks "Do you trust this folder?" before a folder becomes a project: added by hand, cloned,
  found on the computer, or brought in with past sessions or from T3 Code. Until you say yes it
  starts nothing there. A project received as an archive could name a program in its git settings,
  and git started it when a thread in that project listed the changed files. Projects you already have
  are not asked about.
- `rustycrew import-t3-code --yes` adds new projects only with `--trust-folders`.
- RustyCrew no longer clones to the place of a project whose folder is gone: the old project would have
  taken the new files for its own. Remove the project first. The same goes for the folder of a thread.
- A thread that goes on in a worktree RustyCrew did not make starts nothing there once the folder is no
  longer a worktree of its project.

## [0.4.1] - 2026-12-31

### Fixed

- The Code Mode switch of 0.4.0 was locked by mistake: Claude Code does offer it to RustyCrew. It
  works again. Claude in Chrome does not work with it.

## [0.4.0] - 2026-12-31

Not tried yet: the French screens of the desktop and Android apps, resuming with a real agent after a
restart, and video playback in the desktop window.

### Added

- The interface is in French and in English. It follows the language of the system, and a setting
  changes it.
- Threads that a restart cut off resume by themselves at the next start. Each can be cancelled, and a
  setting turns this off.

### Changed

- Snapshots leave out files over 1 MB that git does not follow, instead of 50 MB. They filled `.git`
  with a second copy of renders and photos. Going back leaves these files as they are.
- The Code Mode switch is locked: Claude Code only offers Code Mode in a terminal.

### Fixed

- A thread stays "Working" while a command it left in the background runs for more than 10 minutes.
  Only a command that answers on a port is taken for a server. On Windows, this holds for the commands
  that Claude Code watches with Monitor.
- Opening a thread, or coming back to the window, lands at its very end.

### Security

- Connect limits the sockets that one network opens to add machines, closes a socket that floods it
  with pings, and drops connections that send their headers or body too slowly.
- Connect counts sign-ins per network, so a stranger can no longer block everyone else.
- A cloned repository can no longer make RustyCrew run a program through a folder dressed up as a git
  repository. This needs git 2.38 or later.
- A Codex approval now always says when it asks to write anywhere in a folder.

## [0.3.2] - 2026-12-29

Not tried yet: video playback in the desktop window, the sounds by ear, and resuming after a real
usage limit.

### Added

- A thread stopped by the usage limit resumes by itself after the reset. It can be cancelled, started
  at once, or turned off in Settings > Threads.
- A sound when a thread is finished, and another when it needs you. Both can be turned off.
- Pictures, videos and sounds of a project show in the file panel. On Linux, the desktop window needs
  GStreamer plugins to play them. Through Connect and on Android, files up to 20 MB.

### Changed

- Typing in a very long message is faster.
- Many turning gears cost about as much as one.

### Fixed

- Code in a line and file names are copied without their backticks.
- Claude Code reads the text of the pages of the built-in browser, not only their address and title.
- A message just sent no longer shows at its final place before it flies there.
- In Add project, pasting a full path after `~/` opens that path, not one under the home folder.
- A project with gigabytes of files outside git no longer fills the memory. A diff reads up to 64 MB
  of them, smallest first, and lists the others without their content.
- The count of changes is asked for once at a time instead of piling up while an agent works.

## [0.3.1] - 2026-12-28

The new phone layout was not tried on a real phone.

### Added

- RustyCrew Connect can be opened to anyone, with limits, an overview for its owner, and pages for the
  legal notice, privacy and terms. It stays on invitation until the owner opens it.
- Adding a phone through Connect shows a QR code in one click.

### Changed

- On a touch screen, buttons and rows are larger, and the right panel takes the width of a phone.
- Long code blocks stay smooth while they are written.

### Fixed

- A thread stays "Working" while the agents it started in the background still run.
- The wheel and the touchpad scroll up past a long message.
- No QR code is offered for an address that only the computer itself can open.
- Importing from T3 Code turns `--chrome` into the Claude in Chrome switch instead of keeping it as an
  argument.
- The preview of an import no longer lists an agent as changed when T3 Code only repeats its usual name
  or program.

## [0.3.0] - 2026-12-27

Not tried yet: the Android app on a real phone, dictation with a real OpenRouter key, and recording
with a real microphone in the desktop window.

### Added

- Dictation: speak a message and the words appear while you talk, in the browser, the desktop window
  and the Android app. It is off until you save an OpenRouter key, and OpenRouter charges that key.
- An Ultracode switch beside the effort levels, for the Claude Code models that have it.
- Lists and quotes in the message field continue by themselves, and your own messages sit on the right.
- Colours for what each thing is doing (working, finished, failed, waiting for you), and a colour for
  each project and crew member.
- Packages on the AUR for Arch Linux: `rustycrew-bin` and `rustycrew-desktop-bin`.
- A ready image of RustyCrew Connect, `ghcr.io/turoyt/rustycrew-connect`.
- Threads of Claude Code get a title written by its Haiku model when no writer is chosen. It uses a
  little of your plan or API credit. A chosen writer still comes first, and commit messages do not
  change.
- Usage counts the whole history of Claude Code and Codex on this machine, from the terminal, T3 Code
  or anywhere: their session files are read in the background, with their real dates and models. Only
  token counts, models, ids and dates are read. What was done outside RustyCrew has no price, so it
  counts in tokens.
- An "All time" range, with the chart by week or month over long spans.
- Rate limit resets under Limits: see what your Claude Code and Codex subscriptions hold, and use one
  after a confirmation. For Claude Code this is off until you turn it on, because it reads its
  sign-in and calls `api.anthropic.com`.

### Fixed

- A title written by a chosen Claude Code writer no longer leaves a session that shows up among the
  ones you can import.
- On Linux, the icon of the desktop window shows in the menu even when an older icon cache is there.

## [0.2.0] - 2026-12-27

### Added

- A built-in browser in the right panel, shared by you and the agent. It uses the Chrome, Chromium,
  Edge or Brave of the computer, with a profile of its own. A page, an element or a picture of it can go
  into a message.
- A switch for each Claude Code entry to start every session with Claude in Chrome.
- A switch for Code Mode of Claude Code. Its scripts are shown as code, with the calls they made.
- The Android app is in the release, signed.

### Fixed

- `Esc` closes a page question or a picker before it stops the agent.
- Text written by accessibility tools could not be sent.
- In the Android app: the password of Connect was shown while typed, fields sat under the keyboard,
  and the web view asked a Google server about each field.

## [0.1.1] - 2026-12-27

### Fixed

- Some answers of OpenCode, Gemini CLI and other Agent Client Protocol agents never ended, and the
  conversation stayed at "Working": 8 of 1,200 in a test with many short turns. Claude Code and
  Codex were not affected.
- On Windows, `rustycrew service status` said that the background server was not running once it
  had run for a minute, and `rustycrew service install` then refused to replace it.

## [0.1.0] - 2026-12-27

### Added

- The server, the `rustycrew` command (`serve`, `pair`, `status`, `devices`, `service`,
  `doctor`) and a web client compiled to WebAssembly, ported from T3 Code.
- Claude Code, Codex, OpenCode, Gemini CLI and other Agent Client Protocol agents.
- A desktop window, `rustycrew-desktop`, that shows the same client, on Linux, macOS and Windows.
- Past sessions of Claude Code and Codex can be imported and continued.
- RustyCrew Connect, a relay to host yourself, and an Android app.
- A native Windows server, started as a scheduled task with `rustycrew service install`.
- Release archives for Linux, macOS and Windows and an installer for Windows, built on a version tag
  with checksums and build attestations. Each carries `LICENSE`, `NOTICE` and `THIRD_PARTY_LICENSES.txt`.
- `cargo deny` in CI, for licences, advisories and the sources of crates.