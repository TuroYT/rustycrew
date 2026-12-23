# Web client

`crates/web` is the page the server serves: Leptos, client-side rendered, built with
Trunk. There is no JavaScript apart from the inline script of `index.html` that sets the
theme before the first paint. Looks and wording follow [DESIGN.md](../DESIGN.md).

## Run it

```sh
cd crates/web
trunk build --cargo-profile dev   # writes dist/, which the server serves
trunk serve --cargo-profile dev   # port 4578, forwards /api and /ws to 127.0.0.1:4577
```

Add `?demo=1` to any address to get a made-up server with projects, threads in every
state and a turn that streams. It exists in debug builds only.

```sh
cargo test -p rustycrew-web
cargo clippy -p rustycrew-web --target wasm32-unknown-unknown --all-targets -- -D warnings
cargo clippy -p rustycrew-web --all-targets -- -D warnings
```

Tests run on the host, so logic worth testing goes in plain functions that touch neither
`web_sys` nor `js_sys`. Those panic outside a browser.

## Modules

| Path | What is in it |
|---|---|
| `app.rs` | `App`, everything a component can reach, and the root component |
| `net/` | The WebSocket, calls, reconnection. `net/http.rs`: session, pairing, uploads |
| `state/shell.rs` | Projects, threads, agents, settings, schedules, terminals |
| `state/thread.rs` | One conversation: rows, turns, requests, queue |
| `state/open.rs` | Which conversations are subscribed to |
| `state/terminals.rs` | Terminal output, handed to the views attached to it |
| `state/sidebar.rs` | Grouping, filter, thread marks, page title |
| `prefs.rs` | Preferences of this device, in `localStorage` |
| `router.rs` | Addresses, links, panel tab |
| `commands.rs`, `keys.rs` | Command catalog, shortcuts |
| `palette.rs`, `fuzzy.rs` | Command palette, matching and ranking |
| `layout.rs` | Sidebar, screen, right panel, drawer, `TopBar` |
| `ui/` | Buttons, fields, menus, pickers, dialogs, toasts, tooltips, splitters |
| `sidebar/`, `thread_actions.rs` | The sidebar, and what can be done to a thread |
| `clock.rs` | `Ago`, `Elapsed`, durations and dates |
| `notify.rs` | Desktop notifications |
| `connection.rs`, `pairing.rs` | Banner and splash, pairing screen |
| `demo/` | The made-up server |

The following files work but only do the minimum. Each has a doc comment on its props
and its own stylesheet. Rewrite the inside, keep the props.

| Files | Stylesheet |
|---|---|
| `thread/{view,timeline,markdown,tool,request,queue}.rs` | `thread.css` |
| `composer/{mod,pickers,mentions,attachments}.rs`, `new_thread.rs` | `composer.css` |
| `panel/diff.rs`, `files.rs`, `terminal.rs`, `git.rs` | `diff.css`, `files.css`, `terminal.css`, `git.css` |
| `settings/*.rs`, `usage.rs`, `schedules.rs` | `settings.css`, `usage.css`, `schedules.css` |
| `highlight.rs` | `.syntax-*` in `tokens.css` |

## Reach the app

```rust
let app = use_app();
```

Call it in the body of a component, not in an event handler, where it panics. `App` is
`Copy`: move it into as many closures as needed.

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

Files go through `net::http::upload`, which returns an `Attachment` for `MessageInput`.

## Read state

Inside `view!`, a `Memo` or an `Effect`, reads are tracked and rerun when the value
changes. In event handlers use `get_untracked` and `with_untracked`.

```rust
let thread = Memo::new(move |_| app.shell.thread(&id));       // Option<Thread>
let agents = move || app.shell.agents.with(|list| list.len()); // borrows, no copy
let theme = app.prefs.memo(|p| p.theme);
app.prefs.update(|p| p.wrap_code = true);                      // saved
```

`app.shell.settings` never holds secret values: the server replaces them by a marker and
puts them back when the marker returns. Send the `Settings` you received, changed where
needed.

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
the text of all rows. `.item` has `content-visibility: auto`, so rows off screen cost no
layout.

Gaps in the sequence, a lagging connection and reconnections are handled below this
level. Components only see `phase` go through `Loading`, `Ready` and `Failed`.

### Terminals

```rust
let key = app.terminals.attach(&id, move |feed| { /* Feed: a reset, bytes, the exit */ });
on_cleanup(move || app.terminals.detach(key));
```

`attach` replays the scrollback first, then follows. `Ui::terminal` is the terminal to
show, set by `App::open_terminal`.

## Dialogs, menus, messages

A dialog is open while it is mounted:

```rust
let open = RwSignal::new(false);
view! {
    <Button on:click=move |_| open.set(true)>"Rename branch"</Button>
    <Show when=move || open.get()>
        <Dialog title="Rename branch" on_close=move |()| open.set(false)>
            <TextField label="Name" value=name mono=true autofocus=true/>
            <Button kind=Kind::Primary on:click=save>"Rename"</Button>
        </Dialog>
    </Show>
}
```

It keeps the focus inside, gives it back on closing, and closes on Escape or on a press
outside. To open one from anywhere, add a variant to `ui::Overlay` and a line in
`ui::Hosts`, then call `app.ui.show(Overlay::…)`.

```rust
app.ui.ask(
    Question::new("Delete this thread?", "Its messages are deleted too."),
    vec![Choice::danger("Delete thread", move || delete(app, &id))],
);                                                       // Cancel is added for you
app.ui.toasts.info("Branch renamed");
app.ui.toasts.error(error.message);
app.ui.toasts.with_action("Thread archived", "Undo", undo);
app.ui.context_menu(&event, vec![MenuEntry::item("Rename", rename).icon(Icon::Pencil).into()]);
```

`MenuButton` opens the same entries from a button, `Select` picks one of many and gains
a search field from eight options on. `data-tip="…"` on any element gives it a tooltip.
Attributes and handlers put on `Button` and `IconButton` reach the `<button>`.

## Add a panel tab

1. Add a variant to `PanelTab` in `router.rs`, with its slug and label. The slug is what
   the address shows, `?panel=slug`.
2. In `layout.rs`, give it an icon and a line in the `match` of `Panel`. If its calls
   need full access, leave it out of `tab_allowed`.
3. For a shortcut, add a command and give it `app.toggle_panel(PanelTab::…)` in `Layout`.

A screen works the same way: a variant of `Route`, its address in `Address::parse` and
`href`, a line in `layout::Screen`, and its title in `app::follow_title`. Plain
`<a href>` links stay in the page. Build them with `app.router.href(route)`.

## Add a command

1. Add a `spec(…)` to `CATALOG` in `commands.rs`: id, group, title, default shortcut and
   when it applies. `mod` is Cmd on a Mac and Ctrl elsewhere. Browsers keep Ctrl+N, T, W
   and 1 to 9.
2. Give it an effect in the component that can do it:

   ```rust
   app.commands.on("thread.find", move || searching.set(true));
   ```

It then shows in the palette and in the keyboard settings, where it can be rebound. The
effect lasts as long as the component. With several, the latest one runs; with none, the
key goes to the browser. Tests fail if two default shortcuts clash.

Some catalog entries have no effect yet: `thread.find` and `composer.model`,
`.permissions`, `.plan`, `.attach`. They belong to the thread and the composer.

Text zones say what they are, since shortcuts depend on it: `data-keys="composer"` and
`data-keys="terminal"` on their root. A floating layer that handles its own keys carries
`data-layer`, which turns shortcuts off while it is there.

## CSS

- Plain CSS, one file per area, each linked in `index.html`. A new file needs its link.
- Colours, sizes and durations come from `styles/tokens.css`. No raw colour elsewhere.
  `light-dark()` handles both themes, so there is no dark block to write.
- `--attention` means that an agent waits for the user. The request cards and the thread
  mark use it, and nothing else may.
- Text is `--ink` or `--ink-2`. Both keep 4.5:1 on every surface and tint of the tokens,
  as do `--accent`, `--ok`, `--bad`, `--attention` and the syntax colours.
- Class names are flat and start with the component: `.row`, `.row-title`. States are
  separate classes or, better, ARIA attributes: `[aria-selected="true"]`.
- `--control` is the height of anything pressed. It becomes 44px on touch screens.
- Use `var(--fast)` for state changes and `var(--slow)` for panels. Nothing animates on
  load. `base.css` removes motion when the system asks for it.
- Widths that matter are 899px and 639px. `.only-narrow` and `.only-wide` switch at the
  second one.
- Paths, commands and branches get `.mono` or `<code>`. Text written by people or agents
  gets `dir="auto"`.
- Inline `style` attributes pass the server's content policy. Inline scripts pass only
  when they are in `index.html`. Images come from this server, `data:` or `blob:`.
