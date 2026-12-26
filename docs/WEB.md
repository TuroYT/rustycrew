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

## Find your way

| Path | What is in it |
|---|---|
| `app.rs` | `App`, everything a component can reach, and the root component |
| `net/` | The WebSocket, calls, reconnection; `http.rs` for sessions, pairing, uploads |
| `state/` | What the server said: `shell` (projects, threads, agents, settings), `thread` and `open` (conversations), `terminals`, `git`, `sidebar`, `review` |
| `prefs/` | Preferences of this device. `look.rs` puts them on the page |
| `router.rs` | Addresses, history, links |
| `commands/`, `keys.rs` | The catalog of commands, their shortcuts and conditions |
| `layout/` | The frame: sidebar, header, right panel, drawer, F6 areas |
| `ui/` | Buttons, fields, menus, dialogs, toasts, icons |
| `thread/`, `composer/`, `new_thread/` | The conversation, the message field, the start screen |
| `panel/` | The right panel: `diff/`, `files/`, `terminal/`, `git/` |
| `sidebar/`, `palette/`, `fuzzy.rs` | The list of threads, the command palette, ranking |
| `settings/`, `schedules.rs`, `usage.rs`, `pull_requests.rs`, `welcome/` | The other pages |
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
| `app.git.of(&target)` | The push, pull, clone or pull request that runs for a thread, if any |
| `app.ui.show(Overlay::…)` | Opens the palette, a search in files or a git dialog |

A git action belongs to its thread and not to the card that started it (`panel/git/work.rs`): it goes
on when the card closes. Views that depend on the files of a workspace follow
`panel::workspace_changes`.

## Call the server

```rust
let app = use_app();
```

Call `use_app` in the body of a component, not in an event handler, where it panics. `App` is `Copy`:
move it into as many closures as needed. Every call is a struct of `rustycrew_proto::rpc`.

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
- Files go through `net::http::upload`, which returns an `Attachment`.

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

1. Add a `spec(…)` to `CATALOG` in `commands/catalog.rs`: id, group, title, and default shortcuts, each with
   its condition. `mod` is Cmd on a Mac and Ctrl elsewhere. Conditions use the names of `commands::NAMES`:
   `rightPanelOpen && !terminalFocus`.
2. Give it an effect in the component that can do it:

   ```rust
   app.commands.on("thread.find", move || searching.set(true));
   ```
3. Write the guide again: [ARCHITECTURE.md](ARCHITECTURE.md#debug). A condition the guide has no words
   for yet goes in `src/guide.rs`.

It then shows in the palette and in the keyboard settings. The effect lasts as long as the component. With
several, the latest one runs. With none, the key goes to the next rule, then to the browser. The last
rule that applies wins, and those of the user come after ours.

Text zones say what they are, since shortcuts depend on it: `data-keys="composer"`, `"terminal"` or `"find"`.
A floating layer that handles its own keys carries `data-layer`, which turns shortcuts off.

## CSS

- Plain CSS, one file for each area, each linked in `index.html`. A new file needs its link.
- Colours, sizes and durations come from `styles/tokens.css`. `light-dark()` handles both themes.
- Sizes are in `rem`, or the interface size setting does not reach them. Only lines, focus rings and
  blurs are in `px`.
- `--raw-*` and `--side-*` are inputs. Use the name without the prefix.
- Text is `--foreground` or `--muted-foreground`. A tone is written with its `-foreground` variant.
- Something that floats has `.surface-glass`, `.dropdown-glass` or `.dialog-glass`, and a layer from
  `--z-…`.
- `.lane` is the column of the conversation. Put it on whatever must line up with the messages.
- `--control-height`, `-sm` and `-xs` are larger under 640px. `.button` keeps 44px for fingers.
- Class names are flat and start with the component: `.row`, `.row-title`. States are ARIA attributes where
  possible: `[aria-selected="true"]`.
- Nothing animates on load. `base.css` removes motion when the system asks for it.
- Widths that matter are 980, 767 and 639px.
- Paths, commands and branches get `.mono` or `<code>`. Text written by people or agents gets `dir="auto"`.
- Inline `style` attributes pass the server's content policy. Inline scripts pass only in `index.html`.
  Images come from this server, `data:` or `blob:`.
