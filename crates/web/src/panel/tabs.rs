//! The tabs of the right panel, what opens in them, and the launcher of an empty panel.
//! The frame around them is `layout::panel`. Styles: `styles/panel.css`.

use super::FileIcon;
use super::drag::{Move, Slot};
use super::state::{Surface, Tab, ThreadPanel};
use crate::app::{App, use_app};
use crate::composer::input::Ask;
use crate::ui::float::on_resize;
use crate::ui::{
    Glyph, Icon, IconButton, Kbd, Kind, MenuButton, MenuEntry, PrMark, Size, button_classes, copy,
};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::TerminalOpen;
use rustycrew_proto::{BrowserTabId, PrState, TerminalId, ThreadId};
use wasm_bindgen::JsCast;

/// What the `+` menu and the launcher offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Offer {
    Terminal,
    Browser,
    Files,
    Diff,
    Crew,
    Side,
    PullRequest,
}

impl Offer {
    const ALL: [Self; 7] = [
        Self::Terminal,
        Self::Browser,
        Self::Files,
        Self::Diff,
        Self::Crew,
        Self::Side,
        Self::PullRequest,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal", // not translated
            Self::Browser => common::BROWSER.get(),
            Self::Files => common::FILES.get(),
            Self::Diff => "Diff", // not translated
            Self::Crew => "Crew", // not translated
            Self::Side => t!("Side conversation", "Conversation à côté"),
            Self::PullRequest => "Pull request", // not translated
        }
    }
    fn letter(self) -> char {
        match self {
            Self::Terminal => 'T',
            Self::Browser => 'B',
            Self::Files => 'F',
            Self::Diff => 'D',
            Self::Crew => 'C',
            Self::Side => 'S',
            Self::PullRequest => 'P',
        }
    }
    fn icon(self) -> Icon {
        match self {
            Self::Terminal => Icon::SquareTerminal,
            Self::Browser => Icon::Globe,
            Self::Files => Icon::Files,
            Self::Diff => Icon::FileDiff,
            Self::Crew => Icon::Bot,
            Self::Side => Icon::MessageCircle,
            Self::PullRequest => Icon::GitPullRequestArrow,
        }
    }

    /// Why it cannot open now. Tracked.
    fn missing(self, app: App) -> Option<&'static str> {
        let Some(thread) = app.current_thread() else {
            return Some(t!(
                "Available when a project is open.",
                "Disponible quand un projet est ouvert."
            ));
        };
        let is_git = app
            .shell
            .project(&thread.project_id)
            .is_some_and(|p| p.is_git);
        match self {
            // They show more of the machine than a read-only device may see.
            // A question makes the agent work.
            Self::Terminal | Self::Browser | Self::Files | Self::Side
                if !app.shell.full_access() =>
            {
                Some(t!(
                    "This device is read-only.",
                    "Cet appareil est en lecture seule."
                ))
            }
            Self::Side if thread.archived_at.is_some() => {
                Some(t!("This thread is archived.", "Ce fil est archivé."))
            }
            Self::Diff if !is_git => Some(t!(
                "Available for Git repositories.",
                "Disponible pour les dépôts Git."
            )),
            Self::PullRequest if thread.pull_request.is_none() => Some(t!(
                "No pull request on this branch yet.",
                "Pas encore de pull request sur cette branche."
            )),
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
            Self::Crew => super::open(app, Surface::Crew),
            Self::Side => super::side::start(app, &thread.id, Ask::default()),
            Self::PullRequest => {
                if let Some(request) = thread.pull_request {
                    super::open(app, Surface::PullRequest(request.number));
                }
            }
            Self::Browser => super::browser::open(app, None),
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
                    app.terminals.focus(terminal.id.clone());
                    super::open(app, Surface::Terminal(terminal.id));
                });
            }
        }
    }
}

/// The title of a tab. Tracked: that of a terminal follows the program in it, and that of a
/// page where it goes.
pub fn title(app: App, surface: &Surface) -> String {
    let id = match surface {
        Surface::Terminal(id) => id,
        Surface::Browser(id) => return super::browser::title(app, id),
        Surface::Side(id) => return super::side::name(app.shell.thread(id).as_ref()),
        _ => return surface.title(),
    };
    let terminals = super::terminal::in_tab(app, id);
    let first = terminals.into_iter().next();
    first.map_or_else(|| surface.title(), |terminal| terminal.title)
}

fn change(app: App, change: impl FnOnce(&mut ThreadPanel)) {
    app.panels.update_current(change);
}

fn tabs(app: App) -> Vec<Tab> {
    let tabs = app
        .panels
        .current
        .with_untracked(|panel| panel.as_ref().map(|panel| panel.tabs.clone()));
    tabs.unwrap_or_default()
}

/// Closes tabs, and the terminals and pages in them. Asks first when something runs there.
fn close(app: App, ids: Vec<String>) {
    let Some(thread) = app.router.thread_untracked() else {
        return;
    };
    let mut terminals = Vec::new();
    for tab in tabs(app).iter().filter(|tab| ids.contains(&tab.id())) {
        if let Surface::Terminal(id) = &tab.surface {
            terminals.extend(untrack(|| super::terminal::in_tab(app, id)));
        }
    }
    let pages: Vec<BrowserTabId> = tabs(app)
        .into_iter()
        .filter(|tab| ids.contains(&tab.id()))
        .filter_map(|tab| match tab.surface {
            Surface::Browser(id) => Some(id),
            _ => None,
        })
        .collect();
    let sides: Vec<ThreadId> = tabs(app)
        .into_iter()
        .filter(|tab| ids.contains(&tab.id()))
        .filter_map(|tab| match tab.surface {
            Surface::Side(id) => Some(id),
            _ => None,
        })
        .collect();
    super::terminal::close(app, terminals, move || {
        super::browser::close(app, &pages);
        app.panels.update(&thread, |panel| panel.close(&ids));
        super::side::drop_unused(app, &thread, sides.clone());
    });
}

/// Shows a tab. The terminal in it takes the keyboard.
fn activate(app: App, id: &str) {
    change(app, |panel| panel.activate(id));
    let tab = tabs(app).into_iter().find(|tab| tab.id() == id);
    if let Some(Surface::Terminal(id)) = tab.map(|tab| tab.surface)
        && let Some(terminal) = untrack(|| super::terminal::in_tab(app, &id)).first()
    {
        app.terminals.focus(terminal.id.clone());
    }
}

fn tab_menu(app: App, tab: &Tab, selected: Vec<String>) -> Vec<MenuEntry> {
    let id = tab.id();
    let all: Vec<String> = tabs(app).iter().map(Tab::id).collect();
    let at = all.iter().position(|other| *other == id).unwrap_or(0);
    let mut entries = Vec::new();
    if tab.preview {
        let id = id.clone();
        let keep = move || change(app, |panel| panel.keep(&id));
        entries.push(MenuEntry::item(t!("Keep open", "Garder ouvert"), keep).into());
    }
    if let Surface::File { path, .. } = &tab.surface {
        let path = path.clone();
        entries.push(
            MenuEntry::item(common::COPY_PATH.get(), move || {
                copy(app, path.clone(), common::PATH.get())
            })
            .into(),
        );
    }
    if let Surface::Browser(id) = &tab.surface
        && let Some(url) = untrack(|| super::browser::address(app, id))
    {
        entries.push(
            MenuEntry::item(t!("Copy address", "Copier l’adresse"), move || {
                copy(app, url.clone(), common::ADDRESS.get())
            })
            .into(),
        );
    }
    if !entries.is_empty() {
        entries.push(MenuEntry::Separator);
    }
    let closing = |label: &str, ids: Vec<String>| {
        let nothing = ids.is_empty();
        MenuEntry::item(label, move || close(app, ids.clone()))
            .disabled(nothing)
            .into()
    };
    let others = all.iter().filter(|other| **other != id).cloned().collect();
    let right = all[at.saturating_add(1).min(all.len())..].to_vec();
    entries.extend([
        if selected.contains(&id) {
            closing(
                t!("Close selected tabs", "Fermer les onglets sélectionnés"),
                selected,
            )
        } else {
            closing(common::CLOSE.get(), vec![id])
        },
        closing(t!("Close others", "Fermer les autres"), others),
        closing(t!("Close to the right", "Fermer ceux de droite"), right),
        closing(t!("Close all", "Tout fermer"), all),
    ]);
    entries
}

/// Pixels the pointer goes before a press becomes a drag.
const DRAG: f64 = 6.0;

/// A press on a tab, which may turn into a drag.
#[derive(Clone)]
struct Press {
    id: String,
    from: f64,
    /// Every tab in order, and the drag once it began.
    drag: Option<(Vec<String>, Move)>,
}

/// State shared by the tabs of the strip.
#[derive(Clone, Copy)]
struct Strip {
    app: App,
    list: NodeRef<html::Div>,
    active: Memo<Option<String>>,
    /// The thread, and the ends of the tabs picked with Shift.
    range: RwSignal<Option<(ThreadId, String, String)>>,
    selected: Memo<Vec<String>>,
    press: RwSignal<Option<Press>>,
    /// Not every tab has room.
    overflows: RwSignal<bool>,
}

/// The tabs from one to the other, both included, whichever comes first.
fn between(all: &[String], from: &str, to: &str) -> Vec<String> {
    let at = |id: &str| all.iter().position(|other| other == id);
    match (at(from), at(to)) {
        (Some(from), Some(to)) => all[from.min(to)..=from.max(to)].to_vec(),
        _ => Vec::new(),
    }
}

impl Strip {
    fn click(self, id: &str, shift: bool) {
        let active = self.active.get_untracked();
        let thread = self.app.router.thread_untracked();
        match (thread, active) {
            (Some(thread), Some(active)) if shift => {
                let range = (active != id).then(|| (thread, active, id.to_owned()));
                self.range.set(range);
            }
            _ => {
                self.range.set(None);
                activate(self.app, id);
            }
        }
    }

    /// Tabs that a drag of `id` moves, and every tab.
    fn moved_with(self, id: &str) -> (Vec<String>, Vec<String>) {
        let all = tabs(self.app).iter().map(Tab::id).collect();
        let selected = self.selected.get_untracked();
        if selected.iter().any(|other| other == id) {
            (selected, all)
        } else {
            (vec![id.to_owned()], all)
        }
    }

    fn begin(self, id: &str) -> Option<(Vec<String>, Move)> {
        let (moved, all) = self.moved_with(id);
        let at = |id: &String| all.iter().position(|other| other == id);
        let ends = (at(moved.first()?)?, at(moved.last()?)?);
        let held = at(&id.to_owned())?;
        let nodes = self
            .list
            .get_untracked()?
            .query_selector_all(".panel-tab")
            .ok()?;
        let slots: Vec<Slot> = (0..nodes.length())
            .filter_map(|at| nodes.item(at)?.dyn_into::<web_sys::Element>().ok())
            .map(|tab| {
                let bounds = tab.get_bounding_client_rect();
                Slot {
                    left: bounds.left(),
                    width: bounds.width(),
                }
            })
            .collect();
        if slots.len() != all.len() {
            return None;
        }
        if moved.len() == 1 {
            self.range.set(None);
        }
        let drag = Move {
            slots,
            moved: ends,
            held,
            distance: 0.0,
        };
        Some((all, drag))
    }

    fn pointer_moved(self, event: &web_sys::PointerEvent) {
        let Some(mut press) = self.press.get_untracked() else {
            return;
        };
        if event.buttons() & 1 == 0 {
            // Released somewhere else.
            return self.press.set(None);
        }
        let distance = f64::from(event.client_x()) - press.from;
        if press.drag.is_none() {
            if distance.abs() < DRAG {
                return;
            }
            press.drag = self.begin(&press.id);
            if let Some(tab) = event.current_target() {
                let tab: web_sys::Element = tab.unchecked_into();
                let _ = tab.set_pointer_capture(event.pointer_id());
            }
        }
        if let Some((_, drag)) = &mut press.drag {
            drag.go(distance);
        }
        self.press.set(Some(press));
    }

    fn release(self) {
        let press = self.press.try_update(Option::take).flatten();
        let Some((all, drag)) = press.and_then(|press| press.drag) else {
            return;
        };
        if let Some(before) = drag.target() {
            let moved = &all[drag.moved.0..=drag.moved.1];
            let before = before.map(|at| all[at].as_str());
            change(self.app, |panel| panel.move_before(moved, before));
        }
    }

    /// How far a tab is from its place, while some are dragged. Tracked.
    fn offset(self, id: &str) -> Option<f64> {
        self.press.with(|press| {
            let (all, drag) = press.as_ref()?.drag.as_ref()?;
            Some(drag.offset(all.iter().position(|other| other == id)?))
        })
    }

    fn step(self, step: isize) {
        let all = tabs(self.app);
        let active = self.active.get_untracked();
        let Some(at) = all.iter().position(|tab| Some(tab.id()) == active) else {
            return;
        };
        let id = all[(at as isize + step).rem_euclid(all.len() as isize) as usize].id();
        change(self.app, |panel| panel.activate(&id));
        let tab = document().get_element_by_id(&format!("tab-{id}"));
        crate::ui::refocus(tab.map(JsCast::unchecked_into).as_ref());
    }

    fn key(self, event: &web_sys::KeyboardEvent) {
        let busy = self.press.with_untracked(Option::is_some)
            || self.range.with_untracked(Option::is_some);
        match event.key().as_str() {
            "ArrowRight" => self.step(1),
            "ArrowLeft" => self.step(-1),
            "Escape" if busy => {
                self.press.set(None);
                self.range.set(None);
                event.stop_propagation();
            }
            _ => return,
        }
        event.prevent_default();
    }
}

/// The tabs and the button that adds one.
#[component]
pub fn TabStrip() -> impl IntoView {
    let app = use_app();
    let all = Memo::new(move |_| app.panels.read(|panel| panel.tabs.clone()));
    let active = Memo::new(move |_| app.panels.read(|panel| panel.active.clone()));
    let range = RwSignal::new(None::<(ThreadId, String, String)>);
    let selected = Memo::new(move |_| {
        let Some((thread, from, to)) = range.get() else {
            return Vec::new();
        };
        if app.router.thread().as_ref() != Some(&thread) {
            return Vec::new();
        }
        let ids: Vec<String> = all.with(|all| all.iter().map(Tab::id).collect());
        between(&ids, &from, &to)
    });
    let strip = Strip {
        app,
        list: NodeRef::new(),
        active,
        range,
        selected,
        press: RwSignal::new(None),
        overflows: RwSignal::new(false),
    };
    let adding = RwSignal::new(false);
    app.commands.on("panel.new", move || adding.set(true));
    app.commands
        .on("panel.close", move || match active.get_untracked() {
            Some(id) => close(app, vec![id]),
            None => change(app, |panel| panel.open = false),
        });
    let dragging = move || {
        strip
            .press
            .with(|press| press.as_ref().is_some_and(|press| press.drag.is_some()))
    };
    view! {
        <Scroller overflows=strip.overflows>
            <div
                class="panel-tab-list" class:dragging=dragging node_ref=strip.list
                role="tablist" aria-label={t!("Panel tabs", "Onglets du panneau")}
                on:keydown=move |event| strip.key(&event)
            >
                <For each=move || all.get() key=|tab| (tab.id(), tab.preview) let:tab>
                    <TabButton tab strip/>
                </For>
                <MenuButton
                    label={t!("Add panel surface", "Ajouter un onglet au panneau")} command="panel.new" opener=adding
                    class=format!("{} button-icon panel-add", button_classes(Kind::GhostMuted, Size::Xs))
                    entries=move || Offer::ALL.map(|offer| {
                        let missing = untrack(|| offer.missing(app));
                        let item = MenuEntry::item(offer.label(), move || offer.open(app))
                            .letter(offer.letter())
                            .disabled(missing.is_some());
                        let item = match untrack(|| request_state(app)) {
                            Some(state) if offer == Offer::PullRequest => {
                                item.mark(move || view! { <PrMark state/> })
                            }
                            _ => item.icon(offer.icon()),
                        };
                        match missing {
                            Some(reason) => item.tip(reason).into(),
                            None => item.into(),
                        }
                    }).to_vec()
                >
                    <Glyph icon=Icon::Plus/>
                </MenuButton>
            </div>
        </Scroller>
    }
}

/// Pixels that do not count as something left to scroll to.
const SLACK: i32 = 1;

/// The pixels a wheel asks to scroll by. `None` leaves the event to the browser: it
/// zooms, or scrolls sideways already.
fn sideways(event: &web_sys::WheelEvent, width: f64) -> Option<f64> {
    if event.ctrl_key() || event.delta_x().abs() >= event.delta_y().abs() {
        return None;
    }
    Some(match event.delta_mode() {
        web_sys::WheelEvent::DOM_DELTA_LINE => event.delta_y() * 16.0,
        web_sys::WheelEvent::DOM_DELTA_PAGE => event.delta_y() * width,
        _ => event.delta_y(),
    })
}

/// A row that scrolls sideways without a bar. Its ends fade and arrows show while there
/// is more.
#[component]
fn Scroller(overflows: RwSignal<bool>, children: Children) -> impl IntoView {
    let outer = NodeRef::<html::Div>::new();
    let node = NodeRef::<html::Div>::new();
    let inner = NodeRef::<html::Div>::new();
    // Whether there is more to the left and to the right.
    let more = RwSignal::new((false, false));
    let look = move || {
        let Some(Some(node)) = node.try_get_untracked() else {
            return;
        };
        // Against the room without the arrows, which would else keep themselves there.
        if let (Some(Some(outer)), Some(Some(inner))) =
            (outer.try_get_untracked(), inner.try_get_untracked())
        {
            let now = inner.offset_width() > outer.client_width() + SLACK;
            if overflows
                .try_get_untracked()
                .is_some_and(|before| before != now)
            {
                overflows.set(now);
            }
        }
        let (left, width) = (node.scroll_left(), node.client_width());
        let now = (left > SLACK, left + width + SLACK < node.scroll_width());
        if more.try_get_untracked().is_some_and(|before| before != now) {
            more.set(now);
        }
    };
    on_resize(outer, look);
    on_resize(node, look);
    on_resize(inner, look);
    let on_wheel = move |event: web_sys::WheelEvent| {
        let Some(node) = node.get_untracked() else {
            return;
        };
        if let Some(distance) = sideways(&event, f64::from(node.client_width())) {
            let before = node.scroll_left();
            node.set_scroll_left(before + distance as i32);
            if node.scroll_left() != before {
                event.prevent_default();
            }
        }
    };
    let go = move |forward: bool| {
        let Some(node) = node.get_untracked() else {
            return;
        };
        let distance = (f64::from(node.client_width()) * 0.75).max(120.0);
        let options = web_sys::ScrollToOptions::new();
        options.set_left(if forward { distance } else { -distance });
        // The styles make it jump when motion is reduced.
        node.scroll_by_with_scroll_to_options(&options);
    };
    view! {
        <div class="panel-strip" node_ref=outer>
            <div
                class="panel-scroll" node_ref=node
                class:more-before=move || more.get().0
                class:more-after=move || more.get().1
                on:scroll=move |_| look()
                on:wheel=on_wheel
            >
                <div class="panel-scrolled" node_ref=inner>{children()}</div>
            </div>
            <Show when=move || overflows.get()>
                <div class="panel-arrows" role="group" aria-label={t!("Scroll panel tabs", "Faire défiler les onglets")}>
                    <IconButton
                        icon=Icon::ChevronLeft label={t!("Scroll tabs left", "Défiler vers la gauche")} size=Size::Xs
                        disabled=Signal::derive(move || !more.get().0)
                        on:click=move |_| go(false)
                    />
                    <IconButton
                        icon=Icon::ChevronRight label={t!("Scroll tabs right", "Défiler vers la droite")} size=Size::Xs
                        disabled=Signal::derive(move || !more.get().1)
                        on:click=move |_| go(true)
                    />
                </div>
            </Show>
        </div>
    }
}

/// The state of the thread's pull request. Tracked.
fn request_state(app: App) -> Option<PrState> {
    Some(app.current_thread()?.pull_request?.state)
}

/// The icon of a tab: the mark of the file, the state of the pull request.
#[component]
fn TabIcon(surface: Surface) -> impl IntoView {
    let app = use_app();
    match surface {
        Surface::File { path, .. } => view! { <FileIcon path=&path/> }.into_any(),
        Surface::PullRequest(number) => {
            let state = Memo::new(move |_| {
                let request = app.current_thread()?.pull_request?;
                (request.number == number).then_some(request.state)
            });
            let icon = Offer::PullRequest.icon();
            (move || match state.get() {
                Some(state) => view! { <PrMark state/> }.into_any(),
                None => view! { <Glyph icon/> }.into_any(),
            })
            .into_any()
        }
        Surface::Browser(id) => view! { <super::browser::PageIcon id/> }.into_any(),
        other => view! { <Glyph icon=other.icon()/> }.into_any(),
    }
}

#[component]
fn TabButton(tab: Tab, strip: Strip) -> impl IntoView {
    let app = strip.app;
    let id = StoredValue::new(tab.id());
    let surface = tab.surface.clone();
    let preview = tab.preview;
    let is_crew = tab.surface == Surface::Crew;
    // The strip stays from one thread to the next.
    let crew_of = Memo::new(move |_| app.router.thread().filter(|_| is_crew));
    let tab = StoredValue::new(tab);
    let title = Memo::new(move |_| tab.with_value(|tab| title(app, &tab.surface)));
    let chosen = move || {
        let active = strip.active;
        active.with(|active| id.with_value(|id| active.as_ref() == Some(id)))
    };
    let selected = move || {
        let selected = strip.selected;
        selected.with(|all| id.with_value(|id| all.contains(id)))
    };
    let node = NodeRef::<html::Div>::new();
    Effect::new(move || {
        // The arrows take their room when the strip begins to overflow.
        strip.overflows.track();
        if let Some(node) = node.get().filter(|_| chosen()) {
            request_animation_frame(move || crate::ui::scroll_to(&node));
        }
    });
    let shut = move || close(app, vec![id.get_value()]);
    let offset = Memo::new(move |_| id.with_value(|id| strip.offset(id)));
    view! {
        <div
            class="panel-tab"
            class:chosen=chosen
            class:selected=selected
            // not translated
            style:transform=move || offset.get().map(|x| format!("translateX({x}px)"))
            node_ref=node
            on:contextmenu=move |event| {
                let selected = strip.selected.get_untracked();
                app.ui.context_menu(&event, tab.with_value(|tab| tab_menu(app, tab, selected)));
            }
            on:auxclick=move |event| {
                if event.button() == 1 {
                    event.prevent_default();
                    shut();
                }
            }
            // Else the middle button also pastes on Linux.
            on:mouseup=|event| if event.button() == 1 { event.prevent_default() }
            on:dblclick=move |_| id.with_value(|id| change(app, |panel| panel.keep(id)))
            on:pointerdown=move |event| {
                // A finger scrolls the strip.
                if event.button() == 0 && event.pointer_type() != "touch" {
                    strip.press.set(Some(Press {
                        id: id.get_value(),
                        from: event.client_x().into(),
                        drag: None,
                    }));
                }
            }
            on:pointermove=move |event| strip.pointer_moved(&event)
            on:pointerup=move |_| strip.release()
            on:pointercancel=move |_| strip.press.set(None)
        >
            <button
                type="button" class="panel-tab-close" tabindex="-1"
                aria-label=move || tf!("Close {}", "Fermer {}", title.get())
                on:click=move |_| shut()
            >
                <TabIcon surface/>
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
                on:click=move |event| id.with_value(|id| strip.click(id, event.shift_key()))
            >
                {title}
                {move || crew_of.get().map(|thread| view! { <crate::crew::AtWork thread/> })}
            </button>
        </div>
    }
}

/// What the active tab shows, or the launcher.
#[component]
pub fn PanelBody(thread_id: ThreadId) -> impl IntoView {
    let app = use_app();
    // Files share one view, and `App::review` tells it and the diff where to go.
    let shown = Memo::new_with_compare(
        move |_| {
            app.panels
                .read(|panel| panel.active().map(|tab| tab.surface.clone()))
        },
        |a, b| {
            let view = |surface: Option<&Option<Surface>>| {
                surface.cloned().flatten().map(|surface| match surface {
                    Surface::File { .. } => Surface::Files.id(),
                    surface => surface.id(),
                })
            };
            a.is_none() || view(a) != view(b)
        },
    );
    move || {
        let thread_id = thread_id.clone();
        match shown.get() {
            None => view! { <Launcher/> }.into_any(),
            Some(Surface::Diff { .. }) => view! { <super::diff::DiffPanel thread_id/> }.into_any(),
            Some(Surface::Files | Surface::File { .. }) => {
                view! { <super::files::FilesPanel thread_id/> }.into_any()
            }
            Some(Surface::Terminal(id)) => view! { <TerminalSurface id/> }.into_any(),
            Some(Surface::Browser(id)) => view! { <super::browser::BrowserPanel id/> }.into_any(),
            Some(Surface::Crew) => view! { <crate::crew::CrewPanel thread_id/> }.into_any(),
            Some(Surface::Side(id)) => {
                view! { <super::side::SidePanel main=thread_id id/> }.into_any()
            }
            Some(Surface::PullRequest(number)) => {
                view! { <super::git::PullRequestPanel thread_id number/> }.into_any()
            }
        }
    }
}

#[component]
fn TerminalSurface(id: TerminalId) -> impl IntoView {
    let app = use_app();
    let tab = StoredValue::new(id.clone());
    let any =
        Memo::new(move |_| tab.with_value(|tab| !super::terminal::in_tab(app, tab).is_empty()));
    let close = move |_| close(app, vec![Surface::Terminal(tab.get_value()).id()]);
    move || {
        let id = id.clone();
        if any.get() {
            view! { <super::terminal::TerminalTab id/> }.into_any()
        } else {
            view! {
                <div class="empty">
                    <p>{t!("This terminal is closed.", "Ce terminal est fermé.")}</p>
                    <crate::ui::Button size=Size::Sm on:click=close>{t!("Close the tab", "Fermer l’onglet")}</crate::ui::Button>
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
        let named = |offer: &Offer| key.chars().eq([offer.letter()]);
        if let Some(offer) = Offer::ALL.into_iter().find(named) {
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
        // not translated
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
                <Kbd keys=offer.letter().to_string()/>
            </button>
        }
    });
    view! {
        <div class="launcher" role="group" aria-label={t!("Open a surface", "Ouvrir un onglet")} on:keydown=on_key>
            <div>
                <h3 class="cut">{t!("Open a surface", "Ouvrir un onglet")}</h3>
                {rows.into_iter().collect_view()}
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_picks_the_tabs_in_between() {
        let all = ["a", "b", "c", "d"].map(String::from);
        assert_eq!(between(&all, "b", "d"), ["b", "c", "d"]);
        assert_eq!(between(&all, "c", "a"), ["a", "b", "c"]);
        assert_eq!(between(&all, "b", "b"), ["b"]);
        assert!(between(&all, "gone", "b").is_empty());
        assert!(between(&[], "a", "b").is_empty());
    }
}
