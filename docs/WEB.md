# Web client

`crates/web` is the page the server serves: Leptos, client-side rendered, built with
Trunk. There is no JavaScript apart from the inline script of `index.html` that sets the
look before the first paint. Looks and wording follow [DESIGN.md](../DESIGN.md).

## Run it

```sh
cd crates/web
trunk build --cargo-profile dev   # writes dist/, which the server serves
trunk serve --cargo-profile dev   # port 4578, forwards /api and /ws to 127.0.0.1:4577
```

Add `?demo=1` to any address to get a made-up server with projects, threads in every
state and a turn that streams. It exists in debug builds only. More states to ask for:
`&fresh=1` is the first visit, `&readonly=1` a device that may only read, and with
`&edited=1` somebody else changes the first file you save.

```sh
cargo test -p rustycrew-web
cargo clippy -p rustycrew-web --target wasm32-unknown-unknown --all-targets -- -D warnings
cargo clippy -p rustycrew-web --all-targets -- -D warnings
```

Tests run on the host, so logic worth testing goes in plain functions that touch neither
`web_sys` nor `js_sys`. Those panic outside a browser.

`crates/cli/tests/e2e/browser.rs` drives a real Chrome through a Connect server. It uses `dist/` as it is,
so build the client first:

```sh
RUSTYCREW_BROWSER_TESTS=1 cargo test -p rustycrew --test e2e browser -- --test-threads=1
```

## Modules

| Path | What is in it |
|---|---|
| `app.rs` | `App`, everything a component can reach, and the root component |
| `net/` | The WebSocket, calls, reconnection. `net/http.rs`: session, pairing, uploads |
| `state/` | `shell` (projects, threads, agents, settings…), `thread` and `open` (conversations), `terminals`, `pages` (pictures of the browser), `git` (running operations), `sidebar` (sections, order, status labels, page title), `review` |
| `prefs/` | Preferences of this device. `look.rs` puts them on the page, `storage.rs` is the browser's storage |
| `router.rs` | Addresses, history, links |
| `commands/` | `catalog` of commands with their default shortcuts, `rules` in force, `when` conditions |
| `keys.rs` | Reading and writing a chord such as `mod+shift+k` |
| `layout/` | The frame: sidebar, `WorkspaceHeader`, right panel, drawer, `RouteModal`, F6 areas |
| `ui/` | Buttons, fields, menus, pickers, dialogs, toasts, tooltips, icons |
| `panel/` | The right panel: tabs, `diff/`, `files/` (tree, editor, file picker, project search), `terminal/`, `browser/` (`screen` the picture, `input` mouse and keys, `bar`, `ask` what pages ask, `pick` elements for the message). `git/` holds the git actions of the details card, their dialogs and the pull request tab |
| `thread/`, `composer/`, `new_thread/` | The conversation, the message field, the start screen |
| `sessions/` | The dialog that lists past sessions of the agents and imports them: `pick` (what is listed and ticked), `bring` (importing), `rows`. `offer` is the line of the sidebar about the past sessions of projects nobody was asked about yet: the answer is `Prefs::sessions_offered` |
| `welcome/` | The first visit: agents to set up, projects and recent sessions to bring in. Shown once, on an empty home page. `?demo=1&fresh=1` shows it |
| `sidebar/` | `list` and `row` (cards and shelves), `folder` (folder mode), `filter`, `search`, `drafts`, `snooze`, `drag`, `undo`, `state` |
| `thread_actions.rs` | What can be done to threads: changes that show at once, menus, commands |
| `palette/` | The command palette: `items` (what is listed), `score` (in which order), `add_project` (folder, new, clone), `cursor` (the highlighted row, shared with other lists) |
| `fuzzy.rs` | Matching and ranking for the other searches |
| `settings/`, `schedules.rs`, `usage.rs`, `pull_requests.rs` | The other pages |
| `clock.rs` | `Ago`, `Timestamp`, `Elapsed`, durations and dates |
| `highlight.rs`, `notify.rs`, `connection.rs`, `pairing.rs` | Code colours, notifications, lost connection, pairing |
| `connect/` | The pages of a Connect server, shown when it serves the page: setup, sign-in, machines, settings. They have their own addresses (`page.rs`) and calls (`api.rs`) |
| `remote/` | A machine opened through Connect: `line` (the encrypted session on a WebSocket), `link` (calls, files and pairing over it), `vault` (the keys of this browser, in IndexedDB), `switcher` |
| `phone/` | The Android app around the page, when there is one: `link` (the connection), `switcher` (machines), `share` (what other apps send), `settings` (lock, updates), back, safe areas, clipboard, saving files |
| `demo/` | The made-up server |

## From one area to another

Each area is reached through one function, so that none has to know the inside of another.

| Call | What it does |
|---|---|
| `panel::open(app, surface)` | Shows a `Surface` in the right panel of the open thread: `Diff { scope, path }`, `Files`, `File { path, line }`, `Terminal(id)`, `PullRequest(number)`, `Browser(id)`. `panel::toggle` closes it when it shows |
| `composer::insert(app, text)` | Puts text at the end of the draft on screen, and the focus in it |
| `composer::edit_queued(app, &thread, &message)` | Puts a queued message in the field to change it. `composer::queued_edit(&thread)` says which one is there, `composer::cancel_queued_edit(&thread)` gives up |
| `composer::restore(app, &thread, text, attachments, comments)` | Puts a whole message back in the field, after what is written there |
| `composer::dropping()` | Whether files are dragged over the page. The composer takes them wherever they are dropped |
| `composer::remember_place()` | Call it right before going to the thread a message starts: the composer then glides from where it was |
| `new_thread::project_of(app, asked)` | The project a new thread is for: the one asked for, else the last used, else the first |
| `composer::draft::unsent(app)` | New threads begun and not sent: project, first line, attachments, date. Newest first |
| `composer::start_fresh(&thread)` | What `/clear` does: the next message of the thread starts a new session of its agent |
| `settings::open(app, Section::…)` | Opens a page of the settings |
| `app.open_terminal(&project, command)` | Starts a terminal and shows it |
| `panel::browser::open_link(app, url)` | Opens a link where the person wants it: an address of the machine in the panel, any other in the browser around the page. Links with an `href` need nothing: `follow_links` takes them |
| `app.git.of(&target)` | The push, pull, clone or pull request that runs for a thread, if any |
| `app.panels.update_current(\|panel\| …)` | Changes the right panel of the open thread. Tabs, width and size are remembered for each thread |

`thread::details::ThreadDetails`, `panel::git::GitActions` and `panel::git::ChangesRow` take a
`thread_id` and are mounted anew for each thread. A git action belongs to its thread and not
to the card that started it (`panel/git/work.rs`): it goes on when the card closes, and ends
with a toast if nothing else shows it. Views that depend on the files of a workspace follow
`panel::workspace_changes`, which also counts these actions.

`app.ui.show(Overlay::GoToFile)` and `Overlay::ProjectSearch` open the searches in files,
`Overlay::Git(thread_id, dialog)` the dialogs about a repository.

## Reach the app

```rust
let app = use_app();
```

Call it in the body of a component, not in an event handler, where it panics. `App` is
`Copy`: move it into as many closures as needed.

The address of the machine is `app.address()`. The page's own origin is another one in the Android app.

## Call the server

Every call is a struct of `rustycrew_proto::rpc`.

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

- A call fails at once when the connection is down, and fails when it drops before the
  answer. In that second case the server may have done the work. `MessageSend` has a
  `client_key` for that reason (`composer::client_key`): reuse it when retrying.
- `RpcError::message` is written to be shown as it is.
- Do not update state by hand after a call: the server sends the change to everyone.
- The component may be gone when the answer comes. Use `try_set` on its own signals.
- `app.net.call_then` runs its callback before the next frame is read. Use it when the
  answer has to be applied in order with the changes that follow.
- Read-only devices are refused every call whose `FULL_ACCESS` is true. Hide those
  controls with `app.shell.full_access()`.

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

Inside `view!`, a `Memo` or an `Effect`, reads are tracked and rerun when the value
changes. In event handlers use `get_untracked` and `with_untracked`. The body of a component
runs once and tracks nothing: put what may change in a closure.

An `Effect` that only waits for a `Memo` to change must read it, with `memo.with(|_| ())`.
`memo.track()` does not compute the memo, so one that nobody else reads never fires.

```rust
let thread = Memo::new(move |_| app.shell.thread(&id));       // Option<Thread>
let agents = move || app.shell.agents.with(|list| list.len()); // borrows, no copy
let theme = app.prefs.memo(|p| p.theme);
app.prefs.update(|p| p.wrap_code = true);                      // saved
let late = app.prefs.with(|p| p.confirm_delete);               // tracked, borrows
```

`app.shell.settings` never holds secret values: the server replaces them by a marker and
puts them back when the marker returns. Send the `Settings` you received, changed where
needed.

A preference is a field of `PrefsData` with its default in `Default`. Add `checked` limits if
it is a number. Only what differs from the default is stored. What changes the look goes
through `prefs/look.rs`, and through the inline script of `index.html` when it shows on the
first paint. What paints outside CSS, such as the terminal, follows the memo `app.prefs.look`.

### Conversations

`app.open.open(&thread_id)` subscribes until the calling component is unmounted, and
returns a `ThreadState`. The last few closed conversations stay subscribed so that
going back to them is instant.

```rust
let state = app.open.open(&thread_id);
let rows = RwSignal::from(state.rows.clone()); // Copy, for closures
```

Speed with long conversations rests on this: streamed text changes `Row::text` of one
row and nothing else. The body in `Row::body` has an empty text. Read `text` in the
smallest closure that shows it, key `<For>` by `row.id`, and never build a `Memo` over
the text of all rows.

A part of the conversation (`thread/part.rs`) is drawn while it is within 900 pixels of the
view, and is an empty box of the same height the rest of the time. What you put in a part
loses its local state when it leaves: keep it in `chat.memory()`, as the folds do. A part the
reader clicked in, selected or gave the focus to stays. `Lazy` in `panel/lazy.rs` does the
watching, for the lines of the files and diffs too.

Two things made scrolling slow and are easy to bring back: a `:has()` rule on an element
around the conversation, which has styles worked out again for each part that comes or goes,
and reading a position after changing the page, once per part. See `docs/PERFORMANCE.md`.

Gaps in the sequence, a lagging connection and reconnections are handled below this
level. Components only see `phase` go through `Loading`, `Ready` and `Failed`.

### Terminals

```rust
let key = app.terminals.attach(&id, move |feed| { /* Feed: a reset, bytes, the exit */ });
on_cleanup(move || app.terminals.detach(key));
```

`attach` replays the scrollback first, then follows. `Ui::terminal` is the terminal to
show, set by `App::open_terminal`.

### Pages of the browser

```rust
let key = app.pages.watch(&id, room, move |sight| { /* Sight: it begins, a picture, a failure */ });
on_cleanup(move || app.pages.unwatch(&key));
```

`app.pages.seen(&id, number)` once a picture is on the screen brings the next one. The tabs are
`app.shell.browser_tabs`; `panel::browser::follow` keeps the tabs of the panel in step with them.
Places are sent in pixels of the page, whatever the size of the picture (`panel/browser/place.rs`).

## Dialogs, menus, messages

A dialog is open while it is mounted:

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

It keeps the focus inside, gives it back on closing, and closes on Escape or on a press
outside. To open one from anywhere, add a variant to `ui::Overlay` and a line in
`ui::Hosts`, then call `app.ui.show(Overlay::…)`.

Whatever has `data-layer` and does not come from `ui/` calls `crate::phone::layer()` when it is
mounted. Android's back gesture then closes it, with an Escape, before anything behind it.

Rows of the settings that only the app has are in `phone/settings.rs` and listed in `OF_APP` of
`settings/index.rs`, so that a browser's search does not find them. To put text and files from outside the
page in a message, call `Draft::give`: the composer checks them once it is on screen.

```rust
app.ui.ask(
    Question::new("Delete this thread?", "Its messages are deleted too."),
    vec![Choice::danger("Delete thread", move || delete(app, &id))],
);                                                       // Cancel is added for you
app.ui.toasts.success("Branch renamed");
app.ui.toasts.error(error.message);
app.ui.toasts.with_action("Thread archived", "Undo", undo);
app.ui.toasts.show(Toast::error("Push failed").text(error.message).details(output));
app.ui.context_menu(&event, vec![MenuEntry::item("Rename", rename).icon(Icon::Pencil).into()]);
```

A toast of something that lasts is shown with `Toast::loading`, then replaced: `show` returns
the id that `replace` takes. `of_thread` limits it to the screens of one thread. `ui::copy`
copies and says so next to the button.

| For | Use |
|---|---|
| A menu from a button | `MenuButton`. Entries are items, `submenu`, `heading` and `Separator`; items can be `checked`, `switch`, `chosen`, `danger`, with a `hint`, `detail` or `shortcut` |
| Picking one of many | `Select`; `Combobox` when there is always a search, or something to add |
| A question, a form at the side | `AlertDialog`, `Sheet` |
| A panel next to a button, or on hover | `Popover`, `HoverCard` |
| Fields | `TextField`, `Switch`, `Checkbox`, `Segmented` |
| Small things | `Kbd`, `Badge`, `Skeleton`, `Spinner`, `ScrollFade`, `CollapsibleSectionHeader` |
| Icons | `Glyph` (line), `FilledGlyph` (states), `AgentLogo`, `Logo` (ours), `PrMark` |

`data-tip="…"` on any element gives it a tooltip, `data-tip-keys` adds a shortcut to it.
`IconButton` takes a `command` and does both. Attributes and handlers put on `Button` and
`IconButton` reach the `<button>`. `button_classes(kind, size)` gives a link the same look.

The dialogs take their buttons in `footer`. Look at the doc comments of `src/ui` for the
props: they are complete.

## Add a screen, a page or a tab

A screen is a variant of `Route`, its address in `Address::parse` and `href`, a line in
`layout::Screen`, and its title in `app::follow_title`. It starts with the bar of the frame,
which keeps the room of the fixed buttons:

```rust
view! {
    <WorkspaceHeader
        crumbs=move || view! { <Crumb href="/">"ledger"</Crumb><Crumb>{title}</Crumb> }
        actions=move || view! { <IconButton icon=Icon::Copy label="Copy link"/> }
    />
    <div class="page">"…"</div>
}
```

Settings and usage are `Route::is_modal`: they open in a `RouteModal` over the screen, which
stays mounted. `app.router.workspace` names that screen, `app.router.route` the address.

A page of the settings is a variant of `Section` in `router.rs`, its place in `GROUPS` and its
line in the `match` of `settings/mod.rs`.

A tab of the right panel is a variant of `Surface` in `panel/state.rs`, with its id, title and
icon, and its line in `panel::tabs::PanelBody`.

Plain `<a href>` links stay in the page. Build them with `app.router.href(route)`. A zone F6
goes to carries `data-area="Name"`, and `data-area-focus` marks what gets the focus in it.

## Add a command

1. Add a `spec(…)` to `CATALOG` in `commands/catalog.rs`: id, group, title, and default
   shortcuts, each with its condition. `mod` is Cmd on a Mac and Ctrl elsewhere. Conditions
   read the names of `commands::NAMES`: `rightPanelOpen && !terminalFocus`.
2. Give it an effect in the component that can do it:

   ```rust
   app.commands.on("thread.find", move || searching.set(true));
   ```

It then shows in the palette and in the keyboard settings, where it can be rebound. The
effect lasts as long as the component. With several, the latest one runs; with none, the
key goes to the next rule, then to the browser. The last rule that applies wins, and those of
the user come after ours. Browsers keep Ctrl+N, T, W and 1 to 9 for themselves unless the
page runs as an app: `Commands::shortcut` then gives another shortcut of the command, if it
has one.

Text zones say what they are, since shortcuts depend on it: `data-keys="composer"`,
`"terminal"` or `"find"` (it has a search of its own) on their root. A floating layer that handles its own keys carries
`data-layer`, which turns shortcuts off while it is there.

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
- Paths, commands and branches get `.mono` or `<code>`. Text written by people or agents
  gets `dir="auto"`. `.truncate`, `.tabular`, `.unseen` are in `base.css`.
- Inline `style` attributes pass the server's content policy. Inline scripts pass only
  when they are in `index.html`. Images come from this server, `data:` or `blob:`.
