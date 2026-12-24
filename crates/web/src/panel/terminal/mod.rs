//! Terminals of the project on screen. Styles: `styles/terminal.css`.

mod charset;
mod emulator;
mod glyphs;
mod keys;
mod paint;
mod palette;
mod selection;
mod view;

use self::view::Terminal;
use crate::app::{App, use_app};
use crate::ui::{Button, Glyph, Icon, IconButton, Kind};
use leptos::prelude::*;
use rustycrew_proto::rpc::{TerminalClose, TerminalOpen};
use rustycrew_proto::{ProjectAction, TerminalId, TerminalInfo};

/// The one to show: the one asked for, or else the newest.
fn shown(terminals: &[TerminalInfo], asked: Option<&TerminalId>) -> Option<TerminalId> {
    let asked = terminals.iter().find(|t| Some(&t.id) == asked);
    asked.or(terminals.last()).map(|t| t.id.clone())
}

/// The neighbour that takes the place of a closed terminal.
fn after_closing(terminals: &[TerminalInfo], closed: &TerminalId) -> Option<TerminalId> {
    let at = terminals.iter().position(|t| t.id == *closed)?;
    let next = terminals
        .get(at + 1)
        .or_else(|| terminals.get(at.checked_sub(1)?));
    next.map(|t| t.id.clone())
}

/// The action a terminal was opened for. The server names it after its command.
fn action_of<'a>(actions: &'a [ProjectAction], title: &str) -> Option<&'a ProjectAction> {
    actions.iter().find(|action| {
        let line = action.command.trim().lines().next().unwrap_or_default();
        !line.is_empty() && line.chars().take(60).eq(title.chars())
    })
}

/// State shared by the parts of the deck.
#[derive(Clone, Copy)]
struct Deck {
    app: App,
    /// Those of the current project.
    terminals: Memo<Vec<TerminalInfo>>,
    actions: Memo<Vec<ProjectAction>>,
    opening: RwSignal<bool>,
}

impl Deck {
    fn new(app: App) -> Self {
        let project = Memo::new(move |_| app.current_project());
        let terminals = Memo::new(move |_| {
            let project = project.get();
            let mut list = app.shell.terminals.get();
            list.retain(|terminal| Some(&terminal.project_id) == project.as_ref());
            list
        });
        let actions = Memo::new(move |_| {
            let project = project.get().and_then(|id| app.shell.project(&id));
            project.map(|project| project.actions).unwrap_or_default()
        });
        Self {
            app,
            terminals,
            actions,
            opening: RwSignal::new(false),
        }
    }

    /// Opens a terminal here, and closes `replaced` once it is there.
    fn open(self, command: Option<String>, replaced: Option<TerminalInfo>) {
        let app = self.app;
        let Some(project_id) = untrack(|| app.current_project()) else {
            return;
        };
        if self.opening.get_untracked() {
            return;
        }
        let thread_id = match &replaced {
            Some(terminal) => terminal.thread_id.clone(),
            None => untrack(|| app.current_thread()).map(|thread| thread.id),
        };
        let (cols, rows) = replaced.as_ref().map_or((120, 30), |t| (t.cols, t.rows));
        let call = TerminalOpen {
            project_id,
            thread_id,
            cols,
            rows,
            command,
        };
        self.opening.set(true);
        app.net.call_then(call, move |reply| {
            self.opening.try_set(false);
            match reply {
                Ok(terminal) => {
                    app.ui.terminal.set(Some(terminal.id));
                    if let Some(replaced) = replaced {
                        app.run(TerminalClose { id: replaced.id });
                    }
                }
                Err(error) => app.ui.toasts.error(error.message),
            }
        });
    }

    fn close(self, id: &TerminalId) {
        let next = self
            .terminals
            .with_untracked(|terminals| after_closing(terminals, id));
        let app = self.app;
        let shown = self.shown_untracked();
        let id = id.clone();
        app.run_then(TerminalClose { id: id.clone() }, move |()| {
            if shown.as_ref() == Some(&id) {
                app.ui.terminal.set(next);
            }
        });
    }

    fn restart(self, id: &TerminalId) {
        let terminal = self
            .terminals
            .with_untracked(|list| list.iter().find(|t| t.id == *id).cloned());
        if let Some(terminal) = terminal {
            let command = self.actions.with_untracked(|actions| {
                action_of(actions, &terminal.title).map(|action| action.command.clone())
            });
            self.open(command, Some(terminal));
        }
    }

    /// Tracked.
    fn shown(self) -> Option<TerminalId> {
        let asked = self.app.ui.terminal.get();
        self.terminals.with(|list| shown(list, asked.as_ref()))
    }

    fn shown_untracked(self) -> Option<TerminalId> {
        untrack(|| self.shown())
    }
}

/// The terminals of the current project, with tabs.
#[component]
pub fn TerminalDeck() -> impl IntoView {
    let app = use_app();
    let deck = Deck::new(app);
    let shown = Memo::new(move |_| deck.shown());
    view! {
        <div class="terminal-deck" data-keys="terminal">
            <Bar deck shown/>
            {move || match shown.get() {
                Some(id) => {
                    let (again, gone) = (id.clone(), id.clone());
                    view! {
                        <Terminal
                            id
                            on_restart=move |()| deck.restart(&again)
                            on_close=move |()| deck.close(&gone)
                        />
                    }
                    .into_any()
                }
                None => view! { <Nothing deck/> }.into_any(),
            }}
        </div>
    }
}

/// One terminal alone, for a tab of the right panel.
#[component]
pub fn SingleTerminal(
    id: TerminalId,
    /// It was closed, or takes its place elsewhere after a restart.
    #[prop(into)]
    on_close: Callback<()>,
) -> impl IntoView {
    let deck = Deck::new(use_app());
    let (again, gone) = (id.clone(), id.clone());
    view! {
        <div class="terminal-deck" data-keys="terminal">
            <Terminal
                id
                on_restart=move |()| {
                    deck.restart(&again);
                    on_close.run(());
                }
                on_close=move |()| {
                    deck.close(&gone);
                    on_close.run(());
                }
            />
        </div>
    }
}

#[component]
fn Bar(deck: Deck, shown: Memo<Option<TerminalId>>) -> impl IntoView {
    let app = deck.app;
    view! {
        <div class="terminal-bar">
            <div class="terminal-tabs">
                <For each=move || deck.terminals.get() key=|t| t.id.clone() let:terminal>
                    <Tab deck shown id=terminal.id/>
                </For>
            </div>
            <IconButton
                icon=Icon::Plus label="New terminal" command="terminal.new" disabled=deck.opening
                on:click=move |_| deck.open(None, None)
            />
            <Show when=move || deck.terminals.with(|list| !list.is_empty())>
                <div class="terminal-actions"><Actions deck kind=Kind::Ghost/></div>
            </Show>
            <span class="terminal-hide">
                <IconButton
                    icon=Icon::ChevronDown label="Hide the terminal" command="drawer.toggle"
                    on:click=move |_| app.prefs.update(|prefs| prefs.drawer_open = false)
                />
            </span>
        </div>
    }
}

#[component]
fn Tab(deck: Deck, shown: Memo<Option<TerminalId>>, id: TerminalId) -> impl IntoView {
    let id = StoredValue::new(id);
    let info = Memo::new(move |_| {
        deck.terminals.with(|list| {
            list.iter()
                .find(|t| id.with_value(|id| t.id == *id))
                .cloned()
        })
    });
    let chosen = move || shown.with(|shown| id.with_value(|id| shown.as_ref() == Some(id)));
    let title = move || info.get().map_or_else(String::new, |info| info.title);
    let ended = move || info.get().is_some_and(|info| info.exit_code.is_some());
    let close = move || id.with_value(|id| deck.close(id));
    view! {
        <div class="terminal-tab" class:chosen=chosen>
            <button
                type="button" class="terminal-tab-name mono"
                aria-pressed=move || chosen().to_string()
                data-tip=move || info.get().map(|info| info.cwd)
                on:click=move |_| deck.app.ui.terminal.set(Some(id.get_value()))
                on:auxclick=move |event| if event.button() == 1 { close() }
            >
                <span class="terminal-tab-title">{title}</span>
                <Show when=ended><small>"ended"</small></Show>
            </button>
            <button
                type="button" class="terminal-tab-close"
                aria-label=move || format!("Close {}", title())
                on:click=move |_| close()
            ><Glyph icon=Icon::X/></button>
        </div>
    }
}

/// A button for each command of the project.
#[component]
fn Actions(deck: Deck, kind: Kind) -> impl IntoView {
    move || {
        let button = |action: ProjectAction| {
            let command = action.command.clone();
            view! {
                <Button
                    kind icon=Icon::Play disabled=deck.opening
                    attr:data-tip=action.command
                    on:click=move |_| deck.open(Some(command.clone()), None)
                >{action.name}</Button>
            }
        };
        deck.actions.get().into_iter().map(button).collect_view()
    }
}

#[component]
fn Nothing(deck: Deck) -> impl IntoView {
    view! {
        <div class="empty">
            <p>"No terminal is open in this project."</p>
            <div class="terminal-start">
                <Button kind=Kind::Primary icon=Icon::Terminal busy=deck.opening on:click=move |_| deck.open(None, None)>
                    "Open a terminal"
                </Button>
                <Actions deck kind=Kind::Outline/>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal(id: &str) -> TerminalInfo {
        TerminalInfo {
            id: id.into(),
            project_id: "p".into(),
            thread_id: None,
            title: "zsh".into(),
            cwd: "/".into(),
            cols: 80,
            rows: 24,
            exit_code: None,
            busy: false,
            created_at: 0,
        }
    }

    #[test]
    fn the_newest_shows_unless_another_is_asked_for() {
        let list = [terminal("a"), terminal("b")];
        assert_eq!(shown(&list, None), Some("b".into()));
        assert_eq!(shown(&list, Some(&"a".into())), Some("a".into()));
        assert_eq!(shown(&list, Some(&"gone".into())), Some("b".into()));
        assert_eq!(shown(&[], Some(&"a".into())), None);
    }

    #[test]
    fn closing_shows_the_neighbour() {
        let list = [terminal("a"), terminal("b"), terminal("c")];
        assert_eq!(after_closing(&list, &"a".into()), Some("b".into()));
        assert_eq!(after_closing(&list, &"c".into()), Some("b".into()));
        assert_eq!(after_closing(&list[..1], &"a".into()), None);
        assert_eq!(after_closing(&list, &"gone".into()), None);
    }

    #[test]
    fn a_terminal_is_known_by_its_command() {
        let action = |command: &str| ProjectAction {
            name: "x".into(),
            command: command.into(),
            on_worktree: false,
        };
        let long = "é".repeat(61);
        let actions = [action(""), action("  npm run dev\nsecond"), action(&long)];
        let found = |title: &str| action_of(&actions, title).map(|a| a.command.clone());
        assert_eq!(
            found("npm run dev").as_deref(),
            Some("  npm run dev\nsecond")
        );
        assert_eq!(found(&"é".repeat(60)), Some(long));
        assert_eq!(found("zsh"), None);
        assert_eq!(found(""), None);
    }
}
