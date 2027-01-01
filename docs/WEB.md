# Web client

`crates/web` is the page that the server serves: [Leptos](https://leptos.dev), rendered in the
browser, built with [Trunk](https://trunkrs.dev). There is no JavaScript but the inline script of
`index.html` that sets the look before the first paint. Looks and wording follow
[DESIGN.md](../DESIGN.md).

- [Run it](#run-it) and [find your way](#find-your-way)
- [Call the server](#call-the-server), [read state](#read-state)
- [Dialogs, menus, messages](#dialogs-menus-messages)
- [Add a screen, a page or a tab](#add-a-screen-a-page-or-a-tab), [a command](#add-a-command)
- [CSS](#css)

## Run it

```sh
cd crates/web
trunk build --cargo-profile dev   # writes dist/, which a debug server reads from disk
trunk serve --cargo-profile dev   # or: port 4578, forwards /api and /ws to 127.0.0.1:4577
```

Add `?demo=1` to any address for a made-up server with projects, threads in every state and a turn
that streams. It exists in debug builds only. More states: `&fresh=1` is the first visit,
`&readonly=1` a device that may only read, and with `&edited=1` somebody else changes the first file
you save.

```sh
cargo test -p rustycrew-web
cargo clippy -p rustycrew-web --target wasm32-unknown-unknown --all-targets -- -D warnings
```

Tests run on the host. Put logic worth testing in plain functions that touch neither `web_sys` nor
`js_sys`, which panic outside a browser.

`crates/cli/tests/e2e/browser.rs` drives a real Chrome through a Connect server. It uses `dist/` as it
is, so build the client first:

```sh
RUSTYCREW_BROWSER_TESTS=1 cargo test -p rustycrew --test e2e browser -- --test-threads=1
```

### The feature `demo`

The [site](../site/README.md) has a client of its own, built with `--features demo`. The made-up
server is then always on, settings stay in memory, and the screen is in the query (`?at=/t/abc`),
because a static host knows one page only. Its threads are a story (`demo/crew.json`,
`demo/shelf.json`) instead of one in every state. Releases are built without it.

```sh
cargo clippy -p rustycrew-web --features demo --target wasm32-unknown-unknown --all-targets -- -D warnings
```

## Find your way

| Path | What is in it |
|---|---|
| `app.rs` | `App`, everything a component can reach, and the root component |
| `net/` | Calls and reconnection, over a `Link` (`link.rs`); `direct.rs` is the machine that serves the page |
| `state/` | What the server said: `shell` (projects, threads, agents, settings), `thread` and `open` (conversations), `terminals`, `pages` (pictures of the browser), `git`, `sidebar`, `review` |
| `prefs/` | Preferences of this device. `look.rs` puts them on the page |
| `router.rs` | Addresses, history, links |
| `commands/`, `keys.rs` | The rules in force, and reading a chord such as `mod+shift+k`. The catalog with the default shortcuts and conditions is in `crates/proto/src/shortcuts`, which the server shares |
| `layout/` | The frame: sidebar, header, right panel, drawer, F6 areas |
| `ui/` | Buttons, fields, menus, dialogs, toasts, icons |
| `thread/`, `composer/`, `new_thread/` | The conversation, the message field, the start screen |
| `panel/` | The right panel: `diff/`, `files/`, `terminal/`, `git/`, `browser/` (`screen` the picture, `input` mouse and keys, `ask` what pages ask, `pick` elements for the message), `side` a conversation beside the thread |
| `sidebar/`, `palette/`, `fuzzy.rs` | The list of threads, the command palette, ranking |
| `sessions/` | The dialog that lists past sessions of the agents and imports them: `pick` (what is listed and ticked), `bring` (importing), `rows`. `offer` is the line of the sidebar about the past sessions of projects nobody was asked about yet: the answer is `Prefs::sessions_offered` |
| `t3_import/` | The import of the setup of T3 Code: `pick` (what is compared, proposed and ticked), `rows` (the preview), `row` (Settings > General), `offer` (the welcome and the empty sidebar, once) |
| `settings/`, `schedules.rs`, `usage.rs`, `pull_requests.rs` | The other pages |
| `welcome/` | The first visit: agents to set up, projects and recent sessions to bring in. Shown once, on an empty home page. `?demo=1&fresh=1` shows it |
| `clock.rs`, `highlight.rs`, `notify.rs`, `connection.rs`, `pairing.rs` | Times and dates, code colours, notifications, lost connection, pairing |
| `connect/` | The pages of a Connect server, shown when it serves the page: setup, sign-in, machines, settings. They have their own addresses (`page.rs`) and calls (`api.rs`) |
| `fleet/` | The threads of all machines of a Connect account in one list: `mod` (one connection for each other machine, what is remembered of it), `rows` (order, search and the state of a machine), `search` (asking each machine for messages), `view`. `?demo=1&machines=1` shows it with made-up machines |
| `remote/` | A machine opened through Connect: `line` (the encrypted session on a WebSocket), `link` (calls, files and pairing over it), `vault` (the keys of this browser, in IndexedDB), `switcher` |
| `phone/` | The Android or iPhone app around the page, when there is one: `link` (the connection), `switcher` (machines), `share` (what other apps send), `settings` (lock, updates), back, safe areas, clipboard, saving files |
| `demo/` | The made-up server |

### From one area to another

Each area is reached through a few functions, so that none has to know the inside of another.

| Call | What it does |
|---|---|
| `panel::open(app, surface)` | Shows a `Surface` in the right panel. `panel::toggle` closes it when it shows |
| `composer::insert(app, text)` | Puts text at the end of the draft on screen, and the focus in it |
| `composer::restore(app, &thread, text, attachments, comments)` | Puts a whole message back in the field, after what is written there |
| `composer::remember_place()` | Call it right before going to the thread that a message starts: the field then glides from where it was |
| `new_thread::project_of(app, asked)` | The project a new thread is for |
| `settings::open(app, Section::…)` | Opens a page of the settings |
| `app.open_terminal(&project, command)` | Starts a terminal and shows it |
| `panel::browser::open_link(app, url)` | Opens a link where the person wants it: an address of the machine in the panel, any other in the browser around the page. Links with an `href` need nothing: `follow_links` takes them |
| `app.git.of(&target)` | The push, pull, clone or pull request that runs for a thread, if any |
| `app.ui.show(Overlay::…)` | Opens the palette, a search in files or a git dialog |

A side conversation (`panel/side.rs`) shows a second timeline and message field on the same page. It
gives them an `App` whose commands are `app.commands.beside()`: what they register with `on` runs only
while the focus is in the side conversation, and what they do not answer goes to the page. A component
of a conversation that listens to the whole window asks `app.commands.take(&event)` first, or both
conversations act.

A git action belongs to its thread and not to the card that started it (`panel/git/work.rs`): it goes
on when the card closes. Views that depend on the files of a workspace follow
`panel::workspace_changes`.

## Call the server

```rust
let app = use_app();
```

Call `use_app` in the body of a component, not in an event handler, where it panics. `App` is `Copy`:
move it into as many closures as needed. Every call is a struct of `rustycrew_proto::rpc`.

The address of the machine is `app.address()`. The page's own origin is another one in the apps.

```rust
// Fire it. An error shows as a toast.
app.run(ThreadDelete { id, delete_worktree: false });

// Use the result.
app.run_then(ThreadCreate { .. }, move |thread| app.router.go(Route::Thread(thread.id)));

// Handle the error yourself, for instance next to a field.
spawn_local(async move {
    match app.net.call(ProjectAdd { path }).await {
        Ok(project) => { /* … */ }
        Err(error) => problem.set(Some(error.message)),
    }
});
```

- Do not update state by hand after a call: the server sends the change to everyone.
- `RpcError::message` is written to be shown as it is.
- A call fails when the connection drops before the answer, and the server may have done the work.
  `MessageSend` has a `client_key` for that: use the same one to try again.
- The component may be gone when the answer comes. Use `try_set` on its own signals.
- `app.net.call_then` runs its callback before the next frame is read, for an answer that must be
  applied in order with the changes that follow.
- Read-only devices are refused every call whose `FULL_ACCESS` is true. Hide those controls with
  `app.shell.full_access()`.

Everything goes through a `Link` (`net/link.rs`): `Direct` is the machine that serves the page.
Never write an address of the server in a view, since other links have none:

- `remote::link::Peer` carries everything in one encrypted session, `phone::link` hands it to the app.
- The page is then at `/m/{id}/…`. Write links with `app.router.href(route)`, never by hand, and
  `app.link_to(route)` for one to copy.
- `prefs::storage` keeps what it is given apart for each machine. Only the preferences and the end of
  the welcome are common.
- `app.net.picture(&id)` is the `src` of an attached picture, a signal that is `None` while it loads.
- `net::content::save(app, file, busy)` downloads any other file. No file of a machine opens as a page.
- `app.net.link().upload(name, &file, sent)` returns an `Attachment` for `MessageInput`.
- Dropping one of these tasks stops it. `Running` keeps one going for as long as something needs it.

## Read state

Inside `view!`, a `Memo` or an `Effect`, reads are tracked. In event handlers use `get_untracked` and
`with_untracked`. The body of a component runs once and tracks nothing: put what may change in a
closure.

```rust
let thread = Memo::new(move |_| app.shell.thread(&id));        // Option<Thread>
let agents = move || app.shell.agents.with(|list| list.len()); // borrows, no copy
let theme = app.prefs.memo(|p| p.theme);
app.prefs.update(|p| p.wrap_code = true);                      // saved
```

An `Effect` that only waits for a `Memo` must read it with `memo.with(|_| ())`. `memo.track()` does
not compute the memo, so one that nobody else reads never fires.

`app.shell.settings` never holds secret values, only a marker in their place. Send the `Settings` you
received, changed where needed: the server puts the values back.

A preference is a field of `PrefsData` with its default in `Default`, and `checked` limits if it is a
number. Only what differs from the default is stored. What changes the look goes through
`prefs/look.rs`, and through the inline script of `index.html` if it shows on the first paint.

### Conversations

```rust
let state = app.open.open(&thread_id);         // subscribes until the component is unmounted
let rows = RwSignal::from(state.rows.clone()); // Copy, for closures
```

Gaps, lag and reconnections are handled below this level. Components only see `phase` go through
`Loading`, `Ready` and `Failed`. The last few closed conversations stay subscribed, so that going back
is instant.

Long conversations stay fast because of these:

- Streamed text changes `Row::text` of one row and nothing else. Read it in the smallest closure that
  shows it, key `<For>` by `row.id`, and never build a `Memo` over the text of all rows. The body in
  `Row::body` has an empty text.
- A part of the conversation (`thread/part.rs`) is drawn while it is within 900 pixels of the view, and
  is an empty box of the same height the rest of the time. What you put in it loses its local state when
  it leaves: keep it in `chat.memory()`. A part that the reader clicked in, selected or focused stays.
- No `:has()` rule on an element around the conversation: styles are then worked out again for each
  part that comes or goes. No reading of a position after changing the page, once per part.

### Terminals

```rust
let key = app.terminals.attach(&id, move |feed| { /* a reset, bytes, the exit */ });
on_cleanup(move || app.terminals.detach(key));
```

`attach` replays the recent output first, then follows.

### Pages of the browser

```rust
let key = app.pages.watch(&id, room, move |sight| { /* Sight: it begins, a picture, a failure */ });
on_cleanup(move || app.pages.unwatch(&key));
```

`app.pages.seen(&id, number)` once a picture is on the screen brings the next one. The tabs are
`app.shell.browser_tabs`; `panel::browser::follow` keeps the tabs of the panel in step with them.
Places are sent in pixels of the page, whatever the size of the picture (`panel/browser/place.rs`).

## Dialogs, menus, messages

A dialog is open while it is mounted. It keeps the focus inside, gives it back on closing, and closes on
Escape or a press outside.

```rust
let open = RwSignal::new(false);
view! {
    <Button on:click=move |_| open.set(true)>"Rename branch"</Button>
    <Show when=move || open.get()>
        <Dialog title="Rename branch" on_close=move |()| open.set(false)>
            <TextField label="Name" value=name mono=true autofocus=true/>
        </Dialog>
    </Show>
}
```

To open one from anywhere, add a variant to `ui::Overlay` and a line in `ui::Hosts`.

Whatever has `data-layer` and does not come from `ui/` calls `crate::phone::layer()` when it is
mounted. Android's back gesture then closes it, with an Escape, before anything behind it.

Rows of the settings that only the app has are in `phone/settings.rs` and listed in `OF_APP` of
`settings/index.rs`, so that a browser's search does not find them. To put text and files from outside
the page in a message, call `Draft::give`: the composer checks them once it is on screen.

```rust
app.ui.ask(
    Question::new("Delete this thread?", "Its messages are deleted too."),
    vec![Choice::danger("Delete thread", move || delete(app, &id))],
);                                                       // Cancel is added for you
app.ui.toasts.success("Branch renamed");
app.ui.toasts.with_action("Thread archived", "Undo", undo);
app.ui.toasts.show(Toast::error("Push failed").text(error.message).details(output));
app.ui.context_menu(&event, vec![MenuEntry::item("Rename", rename).icon(Icon::Pencil).into()]);
```

A toast of something that lasts is shown with `Toast::loading`, then replaced: `show` returns the id that
`replace` takes.

| For | Use |
|---|---|
| A menu from a button | `MenuButton` |
| Picking one of many | `Select`; `Combobox` when there is always a search, or something to add |
| A question, a form at the side | `AlertDialog`, `Sheet` |
| A panel next to a button, or on hover | `Popover`, `HoverCard` |
| Fields | `TextField`, `Switch`, `Checkbox`, `Segmented` |
| Small things | `Kbd`, `Badge`, `Skeleton`, `Spinner`, `ScrollFade` |
| Icons | `Glyph` (line), `FilledGlyph` (states), `AgentLogo`, `Logo` (ours), `PrMark` |

`data-tip="…"` on any element gives it a tooltip, and `data-tip-keys` adds a shortcut to it. `IconButton`
takes a `command` and does both. The doc comments of `src/ui` list the props.

## Add a screen, a page or a tab

**A screen** is a variant of `Route`. It needs its address in `Address::parse` and `href`, a line in
`layout::Screen`, and its title in `app::follow_title`. It starts with the bar of the frame:

```rust
view! {
    <WorkspaceHeader
        crumbs=move || view! { <Crumb href="/">"ledger"</Crumb><Crumb>{title}</Crumb> }
        actions=move || view! { <IconButton icon=Icon::Copy label="Copy link"/> }
    />
    <div class="page">"…"</div>
}
```

Settings and usage are `Route::is_modal`: they open in a `RouteModal` over the screen, which stays
mounted. `app.router.workspace` names that screen, `app.router.route` the address.

**A page of the settings** is a variant of `Section` in `router.rs`, its place in `GROUPS` and its line in the
`match` of `settings/mod.rs`. Add each setting to `settings/index.rs` too: the search and the guide
read it.

**A tab of the right panel** is a variant of `Surface` in `panel/state.rs`, with its id, title and icon, and its
line in `panel::tabs::PanelBody`.

Plain `<a href>` links stay in the page. Build them with `app.router.href(route)`. A zone F6 goes to carries
`data-area="Name"`, and `data-area-focus` marks what gets the focus in it.

## Add a command

1. Add a `spec(…)` to `CATALOG` in `crates/proto/src/shortcuts/catalog.rs`: id, group, title, and default
   shortcuts, each with its condition. `mod` is Cmd on a Mac and Ctrl elsewhere. Conditions
   read the names of `commands::NAMES`: `rightPanelOpen && !terminalFocus`.
2. Give it an effect in the component that can do it:

   ```rust
   app.commands.on("thread.find", move || searching.set(true));
   ```
3. Write the guide again: [ARCHITECTURE.md](ARCHITECTURE.md#debug). A condition the guide has no words
   for yet goes in `src/guide.rs`.

It then shows in the palette and in the keyboard settings. The effect lasts as long as the component. With
several, the latest one runs. With none, the key goes to the next rule, then to the browser. The last
rule that applies wins, and those of the user come after ours.

Text zones say what they are, since shortcuts depend on it: `data-keys="composer"`, `"terminal"`,
`"browser"` or `"find"`. An area in which Escape goes back carries `data-takes-escape`, or the key stops
the agent. With the value `everywhere` that holds wherever the focus is.
A floating layer that handles its own keys carries `data-layer`, which turns shortcuts off.

## CSS

- Plain CSS, one file per area, each linked in `index.html`. A new file needs its link.
- Colours, sizes and durations come from `styles/tokens.css`. No raw colour elsewhere.
  `light-dark()` handles both themes, so there is no dark block to write.
- Sizes are in `rem`, or the interface size setting does not reach them. Only lines and focus
  rings are in `px`.
- A palette only replaces the eleven colours at the top of `tokens.css`, from `--page` to
  `--turn-ink`. Everything else is made from them.
- `--raw-*` and `--side-*` are inputs. Use the name without the prefix: inside
  `[data-app-sidebar]` it already is the colour of the sidebar.
- `--primary` and `--turn-text` mean "your turn". What is only chosen, open or on uses
  `--accent`, `--chosen` or `--foreground`.
- Text is `--foreground` or `--muted-foreground`; a tone is written with `--x-foreground`,
  never with `--x`.
- Something that floats has `.floating`, and a layer from `--z-…`, in the order of
  `tokens.css`. Nothing else has a shadow.
- `<Mark state=…/>` is the gear, for the state of a thread or a turn, with its word beside it.
- `.cut`, `.cut-lg` and `.cut-xl` write the few big words. `.tooth-list` and `.tooth-answer`
  are the two teeth.
- `.lane` is the column of the conversation. Put it on whatever must line up with the messages
  and the composer. It handles the chat width, the margins and the room of the details card.
- `--control-height`, `-sm` and `-xs` are larger under 640px. `.button` keeps 44px for fingers.
- Class names are flat and start with the component: `.row`, `.row-title`. States are
  separate classes or, better, ARIA attributes: `[aria-selected="true"]`.
- Set `--icon` where icons need another size than 1rem.
- Nothing animates on load, and no width or height is ever animated. Things that come and go
  are in `motion.css`, which also removes motion when `data-motion` on the page says so. What
  changes place goes through `ui/motion.rs`: `Places` notes where things are, the page
  changes, `after_layout` plays the way there. `Slide` is for what comes from an edge,
  `leave` for what fades once it is gone. From Rust, ask `motion::moves()` first.
  What scrolls by the place of a row measures it with `motion::at_rest`, which leaves out the way
  it still has to go.
- Widths that matter are 980, 767 and 639px.
- What touches an edge of the screen adds `--safe-top`, `-right`, `-bottom` or `-left`: the notch, the
  bars and the buttons of a phone.
- Paths, commands and branches get `.mono` or `<code>`. Text written by people or agents gets `dir="auto"`.
- Inline `style` attributes pass the server's content policy. Inline scripts pass only in `index.html`.
  Images come from this server, `data:` or `blob:`.
