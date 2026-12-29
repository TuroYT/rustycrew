//! Terminals: those of the thread in the drawer, and those of one tab of the right panel.
//! Both arrange them in groups, see [`groups`]. Styles: `styles/terminal.css`.

mod charset;
mod emulator;
mod glyphs;
pub mod groups;
mod keys;
mod paint;
mod palette;
mod selection;
mod view;

use self::groups::{Group, Layout, MOST, Split};
use self::view::Terminal;
use super::Surface;
use crate::app::{App, use_app};
use crate::ui::{Button, Choice, Glyph, Icon, Question, Size, focused};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{TerminalClose, TerminalOpen};
use rustycrew_proto::{ProjectAction, TerminalId, TerminalInfo};
use std::cell::RefCell;

/// The action a terminal was opened for. The server names it after its command.
fn action_of<'a>(actions: &'a [ProjectAction], title: &str) -> Option<&'a ProjectAction> {
    actions.iter().find(|action| {
        let line = action.command.trim().lines().next().unwrap_or_default();
        !line.is_empty() && line.chars().take(60).eq(title.chars())
    })
}

fn view_of_tab(tab: &TerminalId) -> String {
    format!("tab:{tab}")
}

/// The layout of a tab of the panel, which starts with the terminal it was opened for.
/// Tracked.
fn tab_layout(app: App, tab: &TerminalId) -> Layout {
    let known = app.terminals.layout(&view_of_tab(tab));
    known.unwrap_or_else(|| Layout {
        groups: vec![Group::single(tab.clone())],
        active: Some(tab.clone()),
    })
}

/// The terminals of a tab of the panel that still exist, the one in use first. Tracked.
pub fn in_tab(app: App, tab: &TerminalId) -> Vec<TerminalInfo> {
    let layout = tab_layout(app, tab);
    let mut all = app.shell.terminals.with(|list| {
        let ids = layout.order();
        let known = |id: &TerminalId| list.iter().find(|info| info.id == *id).cloned();
        ids.iter().filter_map(known).collect::<Vec<_>>()
    });
    all.sort_by_key(|info| Some(&info.id) != layout.active.as_ref());
    all
}

/// What to ask before closing terminals, unless nothing runs in them.
fn warning(terminals: &[TerminalInfo]) -> Option<Question> {
    let running = |info: &&TerminalInfo| info.busy && info.exit_code.is_none();
    terminals.iter().find(running)?;
    if let [only] = terminals {
        return Some(Question::new(
            t!(
                format!("Close terminal \"{}\"?", only.title),
                format!("Fermer le terminal « {} » ?", only.title)
            ),
            t!(
                "This stops the running process and clears its history.",
                "Le processus en cours s’arrête et son historique est effacé."
            ),
        ));
    }
    let names: Vec<String> = terminals
        .iter()
        .map(|t| format!("\"{}\"", t.title))
        .collect();
    Some(Question::new(
        t!(
            format!("Close {} terminals?", terminals.len()),
            format!("Fermer {} terminaux ?", terminals.len())
        ),
        t!(
            format!(
                "This stops their running processes and clears their histories: {}.",
                names.join(", ")
            ),
            format!(
                "Leurs processus en cours s’arrêtent et leurs historiques sont effacés : {}.",
                names.join(", ")
            )
        ),
    ))
}

/// Closes terminals and then runs `after`. Asks first when a program runs in one of them.
pub fn close(app: App, terminals: Vec<TerminalInfo>, after: impl Fn() + Send + Sync + 'static) {
    let asks = app
        .prefs
        .with_untracked(|prefs| prefs.confirm_terminal_close);
    let question = warning(&terminals).filter(|_| asks);
    let label = match terminals.len() {
        1 => t!("Close terminal", "Fermer le terminal").to_owned(),
        many => t!(
            format!("Close {many} terminals"),
            format!("Fermer {many} terminaux")
        ),
    };
    let act = move || {
        for terminal in &terminals {
            app.run(TerminalClose {
                id: terminal.id.clone(),
            });
        }
        after();
    };
    match question {
        Some(question) => app.ui.ask(question, vec![Choice::danger(label, act)]),
        None => act(),
    }
}

/// Where a deck is.
#[derive(Clone, PartialEq, Eq)]
enum Home {
    /// Under the conversation: every terminal of the thread that is in no tab.
    Drawer,
    /// In the tab of the panel opened for this terminal.
    Tab(TerminalId),
}

/// What to do with the terminal that opens.
#[derive(Clone)]
enum Place {
    New,
    /// Next to this one.
    Split(Split, Option<TerminalId>),
    /// It takes the place of this one, which closes.
    Of(TerminalInfo),
}

/// State shared by the parts of a deck.
#[derive(Clone, Copy)]
struct Deck {
    app: App,
    home: StoredValue<Home>,
    /// Its terminals, oldest first.
    terminals: Memo<Vec<TerminalInfo>>,
    layout: Memo<Layout>,
    opening: RwSignal<bool>,
    node: NodeRef<html::Div>,
}

thread_local! {
    /// The decks on screen, the last one mounted at the end.
    static DECKS: RefCell<Vec<Deck>> = const { RefCell::new(Vec::new()) };
}

/// The deck a command is for: the one with the focus, else the last one that opened.
fn current_deck() -> Option<Deck> {
    let has_focus = |deck: &&Deck| {
        let node = deck.node.try_get_untracked().flatten();
        node.zip(focused())
            .is_some_and(|(node, focused)| node.contains(Some(&focused)))
    };
    DECKS.with_borrow(|decks| decks.iter().find(has_focus).or(decks.last()).copied())
}

/// The terminals of the thread on screen, or those of the project for a new thread.
/// Tracked.
fn in_drawer(app: App) -> Vec<TerminalInfo> {
    let project = app.current_project();
    let thread = app.current_thread().map(|thread| thread.id);
    let mut list = app.shell.terminals.get();
    list.retain(|info| Some(&info.project_id) == project.as_ref() && info.thread_id == thread);
    let mut in_tabs = Vec::new();
    app.panels.current.with(|panel| {
        for tab in panel.iter().flat_map(|panel| &panel.tabs) {
            if let Surface::Terminal(id) = &tab.surface {
                in_tabs.extend(tab_layout(app, id).order());
            }
        }
    });
    list.retain(|info| !in_tabs.contains(&info.id));
    list
}

fn ids(terminals: &[TerminalInfo]) -> Vec<TerminalId> {
    terminals.iter().map(|info| info.id.clone()).collect()
}

impl Deck {
    fn new(app: App, home: Home) -> Self {
        let home = StoredValue::new(home);
        let terminals = Memo::new(move |_| match home.get_value() {
            Home::Drawer => in_drawer(app),
            Home::Tab(tab) => {
                let mut list = in_tab(app, &tab);
                list.sort_by_key(|info| info.created_at);
                list
            }
        });
        let layout = Memo::new(move |_| {
            let known = match home.get_value() {
                Home::Drawer => app.terminals.layout(&drawer_view(app)).unwrap_or_default(),
                Home::Tab(tab) => tab_layout(app, &tab),
            };
            terminals.with(|list| known.arranged(&ids(list)))
        });
        let deck = Self {
            app,
            home,
            terminals,
            layout,
            opening: RwSignal::new(false),
            node: NodeRef::new(),
        };
        DECKS.with_borrow_mut(|decks| decks.push(deck));
        on_cleanup(move || {
            let others = |other: &Deck| other.home != deck.home;
            DECKS.with_borrow_mut(|decks| decks.retain(others));
        });
        deck.register();
        deck
    }

    fn register(self) {
        let on = |id, act: fn(Self)| {
            self.app.commands.on(id, move || {
                if let Some(deck) = current_deck() {
                    act(deck);
                }
            });
        };
        on("terminal.new", |deck| deck.open(None, Place::New));
        on("terminal.split", |deck| deck.split(Split::SideBySide));
        on("terminal.split_vertical", |deck| deck.split(Split::Stacked));
        on("terminal.close", |deck| {
            if let Some(id) = deck.active() {
                deck.close(&id);
            }
        });
        on("terminal.next", |deck| deck.step(1));
        on("terminal.previous", |deck| deck.step(-1));
    }

    fn active(self) -> Option<TerminalId> {
        self.layout.with_untracked(|layout| layout.active.clone())
    }

    fn info(self, id: &TerminalId) -> Option<TerminalInfo> {
        self.terminals
            .with(|list| list.iter().find(|info| info.id == *id).cloned())
    }

    /// Tracked.
    fn title(self, id: &TerminalId) -> String {
        let info = self.info(id);
        // not translated
        info.map_or_else(|| "Terminal".into(), |info| info.title)
    }

    fn arrange(self, change: impl FnOnce(&mut Layout)) {
        let mut layout = self.layout.get_untracked();
        change(&mut layout);
        let view = match self.home.get_value() {
            Home::Drawer => untrack(|| drawer_view(self.app)),
            Home::Tab(tab) => view_of_tab(&tab),
        };
        let live = self.app.shell.terminals.with_untracked(|list| ids(list));
        self.app.terminals.arrange(&view, layout, &live);
    }

    fn show(self, id: &TerminalId) {
        if self.active().as_ref() != Some(id) {
            self.arrange(|layout| layout.active = Some(id.clone()));
        }
    }

    fn split(self, split: Split) {
        if !self.layout.with_untracked(Layout::is_full) {
            self.open(None, Place::Split(split, self.active()));
        }
    }

    fn step(self, step: isize) {
        self.arrange(|layout| layout.step(step));
        self.focus();
    }

    /// Gives the keyboard to the active terminal.
    fn focus(self) {
        if let Some(id) = self.active() {
            self.app.terminals.focus(id);
        }
    }

    fn open(self, command: Option<String>, place: Place) {
        let app = self.app;
        let Some(project_id) = untrack(|| app.current_project()) else {
            return;
        };
        if self.opening.get_untracked() {
            return;
        }
        // About the size it will have: the view sends the real one.
        let like = match &place {
            Place::Of(replaced) => Some((replaced.cols, replaced.rows)),
            _ => None,
        };
        let (cols, rows) = like.unwrap_or((120, 30));
        let call = TerminalOpen {
            project_id,
            thread_id: untrack(|| app.current_thread()).map(|thread| thread.id),
            cols,
            rows,
            command,
        };
        self.opening.set(true);
        app.net.call_then(call, move |reply| {
            if self.opening.try_set(false).is_some() {
                // The deck left the screen meanwhile. The terminal waits in the drawer.
                return;
            }
            match reply {
                Ok(terminal) => self.place(terminal.id, place),
                Err(error) => app.ui.toasts.error(error.message),
            }
        });
    }

    fn place(self, id: TerminalId, place: Place) {
        self.app.terminals.focus(id.clone());
        match place {
            Place::New if self.home.get_value() != Home::Drawer => {
                super::open(self.app, Surface::Terminal(id));
            }
            Place::New => self.arrange(|layout| layout.add(id)),
            // The layout already holds the new one, alone: the server told of it first.
            Place::Split(split, beside) => self.arrange(|layout| {
                layout.remove(&id);
                layout.active = beside;
                layout.split(id, split);
            }),
            Place::Of(replaced) => {
                self.arrange(|layout| {
                    layout.remove(&id);
                    layout.replace(&replaced.id, &id);
                });
                self.app.run(TerminalClose { id: replaced.id });
            }
        }
    }

    fn close(self, id: &TerminalId) {
        let Some(info) = untrack(|| self.info(id)) else {
            return;
        };
        let id = id.clone();
        close(self.app, vec![info], move || {
            self.arrange(|layout| layout.remove(&id));
            // The one that takes its place gets the keyboard.
            self.focus();
            // The server has yet to say that it is gone.
            let is_other = |info: &TerminalInfo| info.id != id;
            if !self
                .terminals
                .with_untracked(|list| list.iter().any(is_other))
            {
                self.leave();
            }
        });
    }

    fn leave(self) {
        let app = self.app;
        match self.home.get_value() {
            Home::Drawer => app.panels.hide_drawer(),
            Home::Tab(tab) => {
                let tab = Surface::Terminal(tab).id();
                app.panels
                    .update_current(|panel| panel.close(std::slice::from_ref(&tab)));
            }
        }
    }

    fn restart(self, id: &TerminalId) {
        let Some(terminal) = untrack(|| self.info(id)) else {
            return;
        };
        let project = untrack(|| self.app.shell.project(&terminal.project_id));
        let actions = project.map(|project| project.actions).unwrap_or_default();
        let command = action_of(&actions, &terminal.title).map(|action| action.command.clone());
        self.open(command, Place::Of(terminal));
    }
}

/// The view under which the drawer remembers its layout. Tracked.
fn drawer_view(app: App) -> String {
    let thread = app.current_thread().map(|thread| thread.id.to_string());
    let project = || app.current_project().map(|project| project.to_string());
    format!("drawer:{}", thread.or_else(project).unwrap_or_default())
}

/// The terminals of the thread, in the drawer.
#[component]
pub fn TerminalDeck(
    /// The user just opened the drawer.
    takes_focus: bool,
) -> impl IntoView {
    let app = use_app();
    let deck = Deck::new(app, Home::Drawer);
    if takes_focus {
        let is_empty = deck.terminals.with_untracked(Vec::is_empty);
        // One that is about to show was started elsewhere.
        if is_empty && app.ui.terminal.with_untracked(Option::is_none) {
            deck.open(None, Place::New);
        } else {
            deck.focus();
        }
    }
    // Something asked to see one of them: a thread, the palette, a project.
    Effect::new(move || {
        let Some(asked) = app.ui.terminal.get() else {
            return;
        };
        if deck
            .terminals
            .with(|list| list.iter().any(|info| info.id == asked))
        {
            app.ui.terminal.set(None);
            deck.show(&asked);
            app.terminals.focus(asked);
        }
    });
    view! { <Panes deck/> }
}

/// The terminals of a tab of the right panel.
#[component]
pub fn TerminalTab(id: TerminalId) -> impl IntoView {
    let deck = Deck::new(use_app(), Home::Tab(id));
    view! { <Panes deck/> }
}

/// A group of terminals, and the list of all of them when there are several.
#[component]
fn Panes(deck: Deck) -> impl IntoView {
    let shown = Memo::new(move |_| deck.layout.with(|layout| layout.shown().cloned()));
    let several = Memo::new(move |_| deck.terminals.with(|list| list.len() > 1));
    let panes =
        move || shown.with(|group| group.as_ref().map(|g| g.ids.clone()).unwrap_or_default());
    let stacked =
        move || shown.with(|group| group.as_ref().is_some_and(|g| g.split == Split::Stacked));
    view! {
        <div class="terminal-deck" data-keys="terminal" node_ref=deck.node>
            <Show
                when=move || shown.with(Option::is_some)
                fallback=move || view! { <Nothing deck/> }
            >
                <div
                    class="terminal-panes" class:stacked=stacked
                    style:--panes=move || panes().len().to_string()
                >
                    <For each=panes key=Clone::clone let:id><Pane deck id/></For>
                </div>
                {move || if several.get() {
                    view! { <Sidebar deck/> }.into_any()
                } else {
                    view! { <div class="terminal-toolbar"><Tools deck/></div> }.into_any()
                }}
            </Show>
        </div>
    }
}

#[component]
fn Pane(deck: Deck, id: TerminalId) -> impl IntoView {
    let own = StoredValue::new(id.clone());
    let active = Memo::new(move |_| {
        deck.layout
            .with(|layout| own.with_value(|own| layout.active.as_ref() == Some(own)))
    });
    let show = move || own.with_value(|own| deck.show(own));
    view! {
        <div
            class="terminal-pane" class:active=active
            on:pointerdown=move |_| show() on:focusin=move |_| show()
        >
            <Terminal
                id
                on_restart=move |()| own.with_value(|own| deck.restart(own))
                on_close=move |()| own.with_value(|own| deck.close(own))
            />
        </div>
    }
}

/// The buttons over a terminal, or over the list of them.
#[component]
fn Tools(deck: Deck) -> impl IntoView {
    let app = deck.app;
    let full = Memo::new(move |_| deck.layout.with(Layout::is_full));
    let split = move |name: &'static str| {
        Signal::derive(move || {
            if full.get() {
                t!(
                    format!("Split Terminal {name} (max {MOST} per group)"),
                    format!("Diviser le terminal {name} (max. {MOST} par groupe)")
                )
            } else {
                t!(
                    format!("Split Terminal {name}"),
                    format!("Diviser le terminal {name}")
                )
            }
        })
    };
    let off = Signal::derive(move || full.get() || deck.opening.get());
    let close = move || {
        if let Some(id) = deck.active() {
            deck.close(&id);
        }
    };
    view! {
        <Tool icon=Icon::SquareSplitHorizontal label=split(t!("Horizontally", "horizontalement")) command="terminal.split" off
            act=move |()| deck.split(Split::SideBySide)/>
        <Tool icon=Icon::SquareSplitVertical label=split(t!("Vertically", "verticalement")) command="terminal.split_vertical" off
            act=move |()| deck.split(Split::Stacked)/>
        <Tool icon=Icon::Plus label={t!("New Terminal", "Nouveau terminal")} command="terminal.new" off=deck.opening
            act=move |()| deck.open(None, Place::New)/>
        <Tool icon=Icon::Trash2 label={t!("Close Terminal", "Fermer le terminal")} command="terminal.close" act=move |()| close()/>
        {(deck.home.get_value() == Home::Drawer).then(|| view! {
            <Tool icon=Icon::X label={t!("Hide Terminal", "Masquer le terminal")} command="drawer.toggle"
                act=move |()| app.panels.hide_drawer()/>
        })}
    }
}

#[component]
fn Tool(
    icon: Icon,
    #[prop(into)] label: Signal<String>,
    command: &'static str,
    #[prop(optional, into)] off: Signal<bool>,
    #[prop(into)] act: Callback<()>,
) -> impl IntoView {
    let commands = use_app().commands;
    view! {
        // Still focusable when it does nothing, so that its tooltip can tell why.
        <button
            type="button" class="terminal-tool" aria-label=label
            aria-disabled=move || off.get().then_some("true")
            data-tip=label data-tip-keys=move || commands.shortcut(command)
            on:click=move |_| if !off.get_untracked() { act.run(()) }
        >
            <Glyph icon/>
        </button>
    }
}

#[component]
fn Sidebar(deck: Deck) -> impl IntoView {
    let groups = move || deck.layout.with(|layout| layout.groups.clone());
    let headed = Memo::new(move |_| {
        deck.layout.with(|layout| {
            let split = layout.groups.iter().any(|group| group.ids.len() > 1);
            layout.groups.len() > 1 || split
        })
    });
    view! {
        <aside class="terminal-list" aria-label={t!("Terminals", "Terminaux")}>
            <div class="terminal-list-tools"><Tools deck/></div>
            <div class="terminal-groups">
                <For each=groups key=Clone::clone let:group><Members deck group headed/></For>
            </div>
        </aside>
    }
}

/// A group in the list.
#[component]
fn Members(deck: Deck, group: Group, headed: Memo<bool>) -> impl IntoView {
    let (label, icon, count) = (group.label(), group.icon(), group.ids.len());
    let members = StoredValue::new(group.ids.clone());
    let active = Memo::new(move |_| {
        deck.layout.with(|layout| {
            let active = layout.active.as_ref();
            active.is_some_and(|id| members.with_value(|ids| ids.contains(id)))
        })
    });
    let show_first = move |_| {
        if !active.get_untracked()
            && let Some(first) = members.with_value(|ids| ids.first().cloned())
        {
            deck.show(&first);
            deck.focus();
        }
    };
    view! {
        <div class="terminal-group">
            <Show when=move || headed.get()>
                <button
                    type="button" class="terminal-group-name" class:active=active
                    on:click=show_first
                >
                    <Glyph icon/>
                    <span class="truncate">{label}</span>
                    <span class="tabular">{count}</span>
                </button>
            </Show>
            {group.ids.into_iter().map(|id| view! { <Row deck id/> }).collect_view()}
        </div>
    }
}

#[component]
fn Row(deck: Deck, id: TerminalId) -> impl IntoView {
    let commands = deck.app.commands;
    let id = StoredValue::new(id);
    let active = Memo::new(move |_| {
        deck.layout
            .with(|layout| id.with_value(|id| layout.active.as_ref() == Some(id)))
    });
    let title = Memo::new(move |_| id.with_value(|id| deck.title(id)));
    let close_label = move || {
        t!(
            format!("Close {}", title.get()),
            format!("Fermer {}", title.get())
        )
    };
    view! {
        <div class="panel-tab" class:chosen=active>
            <button
                type="button" class="panel-tab-close" aria-label=close_label data-tip=close_label
                data-tip-keys=move || active.get().then(|| commands.shortcut("terminal.close")).flatten()
                on:click=move |_| id.with_value(|id| deck.close(id))
            >
                <Glyph icon=Icon::SquareTerminal/>
                <Glyph icon=Icon::X/>
            </button>
            <button
                type="button" class="panel-tab-title truncate"
                aria-pressed=move || active.get().to_string()
                on:click=move |_| {
                    id.with_value(|id| deck.show(id));
                    deck.focus();
                }
            >
                {title}
            </button>
        </div>
    }
}

#[component]
fn Nothing(deck: Deck) -> impl IntoView {
    let app = deck.app;
    view! {
        {(deck.home.get_value() == Home::Drawer).then(|| view! {
            <div class="terminal-toolbar">
                <Tool icon=Icon::X label={t!("Hide Terminal", "Masquer le terminal")} command="drawer.toggle"
                    act=move |()| app.panels.hide_drawer()/>
            </div>
        })}
        <div class="terminal-none">
            <p>{t!("No terminal sessions for this thread yet.", "Aucun terminal ouvert pour ce fil.")}</p>
            <Button size=Size::Xs busy=deck.opening on:click=move |_| deck.open(None, Place::New)>
                {t!("New Terminal", "Nouveau terminal")}
            </Button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal(title: &str, busy: bool, exit_code: Option<i32>) -> TerminalInfo {
        TerminalInfo {
            id: title.into(),
            project_id: "p".into(),
            thread_id: None,
            title: title.into(),
            cwd: "/".into(),
            cols: 80,
            rows: 24,
            exit_code,
            busy,
            created_at: 0,
        }
    }

    #[test]
    fn only_running_programs_are_worth_a_question() {
        let (idle, busy) = (terminal("a", false, None), terminal("b", true, None));
        assert!(warning(&[]).is_none());
        assert!(warning(std::slice::from_ref(&idle)).is_none());
        assert!(warning(&[terminal("c", true, Some(0))]).is_none());
        let one = warning(std::slice::from_ref(&busy)).unwrap();
        assert_eq!(one.title, "Close terminal \"b\"?");
        let two = warning(&[idle, busy]).unwrap();
        assert_eq!(two.title, "Close 2 terminals?");
        assert!(two.body.ends_with("\"a\", \"b\"."));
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
