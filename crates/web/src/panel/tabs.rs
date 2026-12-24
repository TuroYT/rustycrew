//! The tabs of the right panel, what opens in them, and the launcher of an empty panel.
//! The frame around them is `layout::panel`. Styles: `styles/panel.css`.

use super::state::{Surface, Tab, ThreadPanel};
use crate::app::{App, use_app};
use crate::ui::{Glyph, Icon, Kbd, Kind, MenuButton, MenuEntry, Size, button_classes, copy};
use leptos::prelude::*;
use rustycrew_proto::rpc::{TerminalClose, TerminalOpen};
use rustycrew_proto::{TerminalId, ThreadId};
use wasm_bindgen::JsCast;

/// What the `+` menu and the launcher offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Offer {
    Terminal,
    Files,
    Diff,
    PullRequest,
}

impl Offer {
    const ALL: [Self; 4] = [Self::Terminal, Self::Files, Self::Diff, Self::PullRequest];

    fn label(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Files => "Files",
            Self::Diff => "Diff",
            Self::PullRequest => "Pull request",
        }
    }
    fn letter(self) -> &'static str {
        match self {
            Self::Terminal => "T",
            Self::Files => "F",
            Self::Diff => "D",
            Self::PullRequest => "P",
        }
    }
    fn icon(self) -> Icon {
        match self {
            Self::Terminal => Icon::SquareTerminal,
            Self::Files => Icon::Files,
            Self::Diff => Icon::FileDiff,
            Self::PullRequest => Icon::GitPullRequestArrow,
        }
    }

    /// Why it cannot open now. Tracked.
    fn missing(self, app: App) -> Option<&'static str> {
        let Some(thread) = app.current_thread() else {
            return Some("Available when a thread is open.");
        };
        let is_git = app
            .shell
            .project(&thread.project_id)
            .is_some_and(|p| p.is_git);
        match self {
            // They show more of the machine than a read-only device may see.
            Self::Terminal | Self::Files if !app.shell.full_access() => {
                Some("This device is read-only.")
            }
            Self::Diff if !is_git => Some("Available for Git repositories."),
            Self::PullRequest if thread.pull_request.is_none() => {
                Some("No pull request on this branch yet.")
            }
            _ => None,
        }
    }

    fn open(self, app: App) {
        if untrack(|| self.missing(app)).is_some() {
            return;
        }
        let Some(thread) = untrack(|| app.current_thread()) else {
            return;
        };
        match self {
            Self::Files => super::open(app, Surface::Files),
            Self::Diff => super::open(app, Surface::DIFF),
            Self::PullRequest => {
                if let Some(request) = thread.pull_request {
                    super::open(app, Surface::PullRequest(request.number));
                }
            }
            Self::Terminal => {
                let call = TerminalOpen {
                    project_id: thread.project_id,
                    thread_id: Some(thread.id),
                    // The view sends its real size as soon as it shows the terminal.
                    cols: 120,
                    rows: 30,
                    command: None,
                };
                app.run_then(call, move |terminal| {
                    super::open(app, Surface::Terminal(terminal.id));
                });
            }
        }
    }
}

/// The title of a tab. Tracked: that of a terminal follows the program in it.
pub fn title(app: App, surface: &Surface) -> String {
    let Surface::Terminal(id) = surface else {
        return surface.title();
    };
    app.shell.terminals.with(|terminals| {
        let terminal = terminals.iter().find(|terminal| terminal.id == *id);
        terminal.map_or_else(|| surface.title(), |terminal| terminal.title.clone())
    })
}

fn change(app: App, change: impl FnOnce(&mut ThreadPanel)) {
    app.panels.update_current(change);
}

/// Closes a tab, and the terminal in it.
pub fn close(app: App, tab: &Tab) {
    if let Surface::Terminal(id) = &tab.surface {
        app.run(TerminalClose { id: id.clone() });
    }
    change(app, |panel| panel.close(&[tab.id()]));
}

fn tab_menu(app: App, tab: &Tab) -> Vec<MenuEntry> {
    let id = tab.id();
    let (at, count) = app.panels.current.with_untracked(|panel| {
        let tabs = panel.as_ref().map_or(&[][..], |panel| &panel.tabs);
        let at = tabs.iter().position(|other| other.id() == id);
        (at.unwrap_or(0), tabs.len())
    });
    let with_id = |label: &str, run: fn(&mut ThreadPanel, &str)| {
        let id = id.clone();
        MenuEntry::item(label, move || change(app, |panel| run(panel, &id)))
    };
    let mut entries = Vec::new();
    if tab.preview {
        entries.push(with_id("Keep open", |panel, id| panel.keep(id)).into());
    }
    if let Surface::File { path, .. } = &tab.surface {
        let path = path.clone();
        entries.push(MenuEntry::item("Copy path", move || copy(app, path.clone(), "Path")).into());
    }
    if !entries.is_empty() {
        entries.push(MenuEntry::Separator);
    }
    let own = tab.clone();
    entries.extend([
        MenuEntry::item("Close", move || close(app, &own)).into(),
        with_id("Close others", |panel, id| panel.close_others(id))
            .disabled(count < 2)
            .into(),
        with_id("Close to the right", |panel, id| panel.close_right(id))
            .disabled(at + 1 >= count)
            .into(),
        MenuEntry::item("Close all", move || change(app, ThreadPanel::close_all)).into(),
    ]);
    entries
}

/// The tabs and the button that adds one.
#[component]
pub fn TabStrip() -> impl IntoView {
    let app = use_app();
    let tabs = Memo::new(move |_| app.panels.read(|panel| panel.tabs.clone()));
    let active = Memo::new(move |_| app.panels.read(|panel| panel.active.clone()));
    let adding = RwSignal::new(false);
    app.commands.on("panel.new", move || adding.set(true));
    app.commands.on("panel.close", move || {
        let tab = app
            .panels
            .current
            .with_untracked(|panel| panel.as_ref()?.active().cloned());
        match tab {
            Some(tab) => close(app, &tab),
            None => change(app, |panel| panel.open = false),
        }
    });
    let on_key = move |event: web_sys::KeyboardEvent| {
        let step = match event.key().as_str() {
            "ArrowRight" => 1,
            "ArrowLeft" => -1,
            _ => return,
        };
        event.prevent_default();
        let next = tabs.with_untracked(|tabs| {
            let at = tabs
                .iter()
                .position(|tab| Some(tab.id()) == active.get_untracked())?;
            let at = (at as isize + step).rem_euclid(tabs.len() as isize);
            Some(tabs[at as usize].id())
        });
        if let Some(id) = next {
            change(app, |panel| panel.activate(&id));
            let tab = document().get_element_by_id(&format!("tab-{id}"));
            crate::ui::refocus(tab.map(JsCast::unchecked_into).as_ref());
        }
    };
    view! {
        <div class="panel-strip" role="tablist" aria-label="Panel tabs" on:keydown=on_key>
            <For each=move || tabs.get() key=|tab| (tab.id(), tab.preview) let:tab>
                <TabButton tab active/>
            </For>
            <MenuButton
                label="Add panel surface" command="panel.new" opener=adding
                class=format!("{} button-icon", button_classes(Kind::GhostMuted, Size::Xs))
                entries=move || Offer::ALL.map(|offer| {
                    let missing = untrack(|| offer.missing(app));
                    let item = MenuEntry::item(offer.label(), move || offer.open(app))
                        .icon(offer.icon())
                        .shortcut(Some(offer.letter().to_owned()))
                        .disabled(missing.is_some());
                    match missing {
                        Some(reason) => item.tip(reason).into(),
                        None => item.into(),
                    }
                }).to_vec()
            >
                <Glyph icon=Icon::Plus/>
            </MenuButton>
        </div>
    }
}

#[component]
fn TabButton(tab: Tab, active: Memo<Option<String>>) -> impl IntoView {
    let app = use_app();
    let id = StoredValue::new(tab.id());
    let icon = tab.surface.icon();
    let preview = tab.preview;
    let tab = StoredValue::new(tab);
    let title = Memo::new(move |_| tab.with_value(|tab| title(app, &tab.surface)));
    let chosen = move || active.with(|active| id.with_value(|id| active.as_ref() == Some(id)));
    let node = NodeRef::<leptos::html::Div>::new();
    Effect::new(move || {
        if let Some(node) = node.get().filter(|_| chosen()) {
            crate::ui::scroll_to(&node);
        }
    });
    let close = move || tab.with_value(|tab| close(app, tab));
    view! {
        <div
            class="panel-tab"
            class:chosen=chosen
            node_ref=node
            on:contextmenu=move |event| {
                app.ui.context_menu(&event, tab.with_value(|tab| tab_menu(app, tab)));
            }
            on:auxclick=move |event| {
                if event.button() == 1 {
                    event.prevent_default();
                    close();
                }
            }
            on:dblclick=move |_| id.with_value(|id| change(app, |panel| panel.keep(id)))
        >
            <button
                type="button" class="panel-tab-close" tabindex="-1"
                aria-label=move || format!("Close {}", title.get())
                on:click=move |_| close()
            >
                <Glyph icon/>
                <Glyph icon=Icon::X/>
            </button>
            <button
                type="button" role="tab" class="panel-tab-title truncate"
                class:preview=preview
                id=format!("tab-{}", id.get_value())
                aria-controls="panel-body"
                aria-selected=move || if chosen() { "true" } else { "false" }
                tabindex=move || if chosen() { "0" } else { "-1" }
                dir="auto"
                on:click=move |_| id.with_value(|id| change(app, |panel| panel.activate(id)))
            >
                {title}
            </button>
        </div>
    }
}

/// What the active tab shows, or the launcher.
#[component]
pub fn PanelBody(thread_id: ThreadId) -> impl IntoView {
    let app = use_app();
    // Another line of the same file is the same view: `App::review` tells it where to go.
    let shown = Memo::new_with_compare(
        move |_| {
            app.panels
                .read(|panel| panel.active().map(|tab| tab.surface.clone()))
        },
        |a, b| {
            let id = |surface: Option<&Option<Surface>>| surface.cloned().flatten().map(|s| s.id());
            a.is_none() || id(a) != id(b)
        },
    );
    move || {
        let thread_id = thread_id.clone();
        match shown.get() {
            None => view! { <Launcher/> }.into_any(),
            Some(Surface::Diff { .. }) => view! { <super::diff::DiffPanel thread_id/> }.into_any(),
            Some(surface @ (Surface::Files | Surface::File { .. })) => {
                super::aim(app, &thread_id, &surface);
                view! { <super::files::FilesPanel thread_id/> }.into_any()
            }
            Some(Surface::Terminal(id)) => view! { <OneTerminal id/> }.into_any(),
            Some(Surface::PullRequest(_)) => {
                view! { <super::git::PullRequestPanel thread_id/> }.into_any()
            }
        }
    }
}

#[component]
fn OneTerminal(id: TerminalId) -> impl IntoView {
    let app = use_app();
    let known = {
        let id = id.clone();
        Memo::new(move |_| {
            app.shell
                .terminals
                .with(|terminals| terminals.iter().any(|terminal| terminal.id == id))
        })
    };
    let tab = StoredValue::new(Surface::Terminal(id.clone()).id());
    let close = move || {
        tab.with_value(|tab| change(app, |panel| panel.close(std::slice::from_ref(tab))));
    };
    move || {
        let id = id.clone();
        if known.get() {
            view! { <super::terminal::SingleTerminal id on_close=move |()| close()/> }.into_any()
        } else {
            view! {
                <div class="empty">
                    <p>"This terminal is closed."</p>
                    <crate::ui::Button size=Size::Sm on:click=move |_| close()>"Close the tab"</crate::ui::Button>
                </div>
            }
            .into_any()
        }
    }
}

/// What to open, in a panel without tabs.
#[component]
fn Launcher() -> impl IntoView {
    let app = use_app();
    // Letters work wherever the focus is, unless something is being typed.
    let keys = window_event_listener(leptos::ev::keydown, move |event| {
        let plain = !(event.ctrl_key() || event.meta_key() || event.alt_key());
        if !plain || event.default_prevented() || crate::commands::focus().editable_focus {
            return;
        }
        let key = event.key().to_uppercase();
        if let Some(offer) = Offer::ALL.into_iter().find(|offer| offer.letter() == key) {
            event.prevent_default();
            offer.open(app);
        }
    });
    on_cleanup(move || keys.remove());
    let on_key = move |event: web_sys::KeyboardEvent| {
        let step = match event.key().as_str() {
            "ArrowDown" => 1,
            "ArrowUp" => -1,
            _ => return,
        };
        event.prevent_default();
        crate::ui::step_focus(".launcher button", step);
    };
    let rows = Offer::ALL.map(|offer| {
        let missing = Memo::new(move |_| offer.missing(app));
        view! {
            <button
                type="button" class="launcher-row"
                aria-disabled=move || missing.get().map(|_| "true")
                data-tip=move || missing.get()
                on:click=move |_| offer.open(app)
            >
                <Glyph icon=offer.icon()/>
                <span class="truncate">{offer.label()}</span>
                <Kbd keys=offer.letter()/>
            </button>
        }
    });
    view! {
        <div class="launcher" role="group" aria-label="Open a surface" on:keydown=on_key>
            <div>
                <h3>"Open a surface"</h3>
                {rows.into_iter().collect_view()}
            </div>
        </div>
    }
}
