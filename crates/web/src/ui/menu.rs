//! Menus: a button that opens one, the context menu, and menus inside menus.

use super::button::{Kind, Size, button_classes};
use super::float::{Align, Anchor, Side, float};
use super::icon::{Glyph, Icon};
use super::{focused, refocus, unique};
use crate::app::use_app;
use crate::fuzzy;
use leptos::children::ViewFn;
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::{common, t};
use std::sync::Arc;
use std::time::Duration;
use wasm_bindgen::JsCast;

#[derive(Clone)]
pub enum MenuEntry {
    Item(Box<MenuItem>),
    /// Names the entries that follow.
    Heading(String),
    /// A warning under the entries.
    Note(String),
    Separator,
}

/// How an entry shows that it is on.
#[derive(Clone, Copy)]
enum State {
    /// A tick before the label.
    Check(Signal<bool>),
    /// A switch after the label.
    Switch(Signal<bool>),
    /// One choice among several: a filled row, without a tick.
    Radio(Signal<bool>),
}

impl State {
    fn on(self) -> Signal<bool> {
        match self {
            Self::Check(on) | Self::Switch(on) | Self::Radio(on) => on,
        }
    }
}

type Entries = Arc<dyn Fn() -> Vec<MenuEntry> + Send + Sync>;

#[derive(Clone)]
pub struct MenuItem {
    label: String,
    icon: Option<Icon>,
    /// Instead of an icon: a logo, a project's picture.
    mark: Option<ViewFn>,
    hint: Option<String>,
    detail: Option<String>,
    shortcut: Option<String>,
    /// Pressing it in the open menu chooses the entry at once.
    letter: Option<char>,
    tip: Option<String>,
    destructive: bool,
    disabled: bool,
    inset: bool,
    stays: bool,
    state: Option<State>,
    submenu: Option<Entries>,
    /// Not a `Callback`: that one goes with what opened the menu, such as a row that is drawn
    /// again meanwhile.
    run: Arc<dyn Fn() + Send + Sync>,
}

impl MenuEntry {
    /// `MenuEntry::item("Rename", move || …).icon(Icon::Pencil)`
    pub fn item(label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> MenuItem {
        MenuItem {
            label: label.into(),
            icon: None,
            mark: None,
            hint: None,
            detail: None,
            shortcut: None,
            letter: None,
            tip: None,
            destructive: false,
            disabled: false,
            inset: false,
            stays: false,
            state: None,
            submenu: None,
            run: Arc::new(run),
        }
    }

    /// An entry that opens another menu beside it. `entries` is read when it opens.
    pub fn submenu(
        label: impl Into<String>,
        entries: impl Fn() -> Vec<MenuEntry> + Send + Sync + 'static,
    ) -> MenuItem {
        MenuItem {
            submenu: Some(Arc::new(entries)),
            ..Self::item(label, || {})
        }
    }

    pub fn heading(label: impl Into<String>) -> Self {
        Self::Heading(label.into())
    }

    pub fn note(text: impl Into<String>) -> Self {
        Self::Note(text.into())
    }

    fn enabled(&self) -> bool {
        matches!(self, Self::Item(item) if !item.disabled)
    }

    fn label(&self) -> Option<&str> {
        match self {
            Self::Item(item) if !item.disabled => Some(&item.label),
            _ => None,
        }
    }
}

impl MenuItem {
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    /// A logo or a picture where the icon would be.
    pub fn mark(mut self, mark: impl Into<ViewFn>) -> Self {
        self.mark = Some(mark.into());
        self
    }
    /// A second, quieter line under the label.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    /// Quieter text on the right: a time, a count.
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
    /// Keys on the right, from `Commands::shortcut`.
    pub fn shortcut(mut self, shortcut: Option<String>) -> Self {
        self.shortcut = shortcut;
        self
    }
    /// A letter on the right that chooses the entry when pressed.
    pub fn letter(mut self, letter: char) -> Self {
        self.letter = Some(letter.to_ascii_lowercase());
        self.shortcut = Some(letter.to_ascii_uppercase().to_string());
        self
    }
    /// Shown on hover, for instance why the entry is disabled.
    pub fn tip(mut self, tip: impl Into<String>) -> Self {
        self.tip = Some(tip.into());
        self
    }
    pub fn danger(mut self) -> Self {
        self.destructive = true;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// Lines the label up with those that have an icon.
    pub fn inset(mut self) -> Self {
        self.inset = true;
        self
    }
    /// A tick when on. Pass a signal and [`MenuItem::stay`] to toggle several in a row.
    pub fn checked(mut self, on: impl Into<Signal<bool>>) -> Self {
        self.state = Some(State::Check(on.into()));
        self
    }
    /// A switch at the end. The menu stays open when it is pressed.
    pub fn switch(mut self, on: impl Into<Signal<bool>>) -> Self {
        self.state = Some(State::Switch(on.into()));
        self.stays = true;
        self
    }
    /// One of several choices, of which one is `on`.
    pub fn chosen(mut self, on: impl Into<Signal<bool>>) -> Self {
        self.state = Some(State::Radio(on.into()));
        self
    }
    /// The menu stays open when the entry is pressed.
    pub fn stay(mut self) -> Self {
        self.stays = true;
        self
    }
}

impl From<MenuItem> for MenuEntry {
    fn from(item: MenuItem) -> Self {
        Self::Item(Box::new(item))
    }
}

/// A context menu to open through `Ui::context_menu`.
#[derive(Clone)]
pub struct MenuRequest {
    pub anchor: Anchor,
    pub entries: Vec<MenuEntry>,
}

/// The next enabled entry after `from` in steps of `step`, going round.
fn step_from(enabled: &[bool], from: Option<usize>, step: isize) -> Option<usize> {
    let len = enabled.len() as isize;
    let start = match (from, step > 0) {
        (Some(at), _) => at as isize,
        (None, true) => -1,
        (None, false) => len,
    };
    (1..=len)
        .map(|n| (start + n * step).rem_euclid(len) as usize)
        .find(|&at| enabled[at])
}

/// The entry that typing `typed` leads to from `from`. The same letter again goes to the
/// next one that starts with it, other letters narrow the search down.
fn starting_with(labels: &[Option<&str>], from: Option<usize>, typed: &str) -> Option<usize> {
    let typed = typed.to_lowercase();
    let first = typed.chars().next()?;
    let repeated = typed.chars().all(|c| c == first);
    let (prefix, start) = if repeated {
        (first.to_string(), from.map_or(0, |at| at + 1))
    } else {
        (typed, from.unwrap_or(0))
    };
    let len = labels.len();
    (0..len)
        .map(|n| (start + n) % len)
        .find(|&at| labels[at].is_some_and(|label| label.to_lowercase().starts_with(&prefix)))
}

/// The enabled entry that a letter chooses at once.
fn with_letter(entries: &[MenuEntry], typed: char) -> Option<usize> {
    entries.iter().position(|entry| {
        matches!(entry, MenuEntry::Item(item)
            if !item.disabled && item.letter == Some(typed.to_ascii_lowercase()))
    })
}

/// The entries left by a search, without the headings and lines between them.
fn searched(entries: &[MenuEntry], query: &str) -> Vec<MenuEntry> {
    if query.trim().is_empty() {
        return entries.to_vec();
    }
    let items = entries
        .iter()
        .filter(|entry| matches!(entry, MenuEntry::Item(_)));
    let text = |entry: &MenuEntry| match entry {
        MenuEntry::Item(item) => {
            format!("{} {}", item.label, item.hint.as_deref().unwrap_or(""))
        }
        _ => String::new(),
    };
    fuzzy::rank(query, items.cloned(), text)
        .into_iter()
        .map(|(entry, _)| entry)
        .collect()
}

/// A button that opens a menu. `entries` is read each time the menu opens.
#[component]
pub fn MenuButton(
    /// Names the button, and the menu.
    #[prop(into)]
    label: Signal<String>,
    entries: impl Fn() -> Vec<MenuEntry> + Send + Sync + 'static,
    /// Replaces the look of a small icon button.
    #[prop(optional, into)]
    class: Option<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional)] side: Side,
    #[prop(optional)] align: Align,
    /// Adds a search field with this placeholder.
    #[prop(optional)]
    search: Option<&'static str>,
    /// Id in the command catalog whose shortcut the tooltip shows. The command itself has
    /// to be registered by who draws the button.
    #[prop(optional)]
    command: Option<&'static str>,
    /// Lets something else open the menu, such as a shortcut.
    #[prop(optional)]
    opener: Option<RwSignal<bool>>,
    /// What the button shows. An icon alone gets `label` as its tooltip.
    children: Children,
) -> impl IntoView {
    let commands = use_app().commands;
    let button = NodeRef::<html::Button>::new();
    let open = RwSignal::new(None::<(Anchor, Vec<MenuEntry>)>);
    let class =
        class.unwrap_or_else(|| format!("{} button-icon", button_classes(Kind::Ghost, Size::Sm)));
    let entries = StoredValue::new(entries);
    let show = move || {
        if let Some(button) = button.get_untracked() {
            let entries = entries.with_value(|entries| entries());
            open.set(Some((Anchor::of(&button), entries)));
        }
    };
    let toggle = move |event: web_sys::MouseEvent| {
        event.prevent_default();
        event.stop_propagation();
        if open.with_untracked(Option::is_some) {
            open.set(None);
        } else {
            show();
        }
    };
    if let Some(opener) = opener {
        // What the entries hold has to outlive the effect, which runs again at once.
        let owner = Owner::current();
        Effect::new(move || {
            if opener.get() {
                opener.set(false);
                refocus(button.get_untracked().as_deref());
                match &owner {
                    Some(owner) => owner.with(show),
                    None => show(),
                }
            }
        });
    }
    view! {
        <button
            type="button"
            class=class
            node_ref=button
            disabled=disabled
            aria-label=label
            aria-haspopup="menu"
            aria-expanded=move || open.with(|o| if o.is_some() { "true" } else { "false" })
            data-tip=label
            data-tip-keys=move || command.and_then(|id| commands.shortcut(id))
            on:click=toggle
            on:keydown=move |event| {
                if matches!(event.key().as_str(), "ArrowDown" | "ArrowUp")
                    && open.with_untracked(Option::is_none)
                {
                    event.prevent_default();
                    show();
                }
            }
        >
            {children()}
        </button>
        {move || open.get().map(|(anchor, entries)| {
            let opener = button.get_untracked().map(|b| b.unchecked_into());
            view! {
                <Menu
                    anchor place=(side, align) entries opener label search
                    on_close=move |()| open.set(None)
                    on_leave=move |()| open.set(None)
                />
            }
        })}
    }
}

/// The context menu. Mounted once.
#[component]
pub fn MenuHost() -> impl IntoView {
    let menu = use_app().ui.menu;
    let close = move |()| menu.set(None);
    move || {
        menu.get().map(|MenuRequest { anchor, entries }| {
            view! {
                <Menu
                    anchor place=(Side::Below, Align::Start) entries opener=None label={common::ACTIONS.get()}
                    search=None on_close=close on_leave=close
                />
            }
        })
    }
}

/// How long the pointer may cross other entries on its way into a submenu.
const PASSING: Duration = Duration::from_millis(140);
/// Letters typed within this time of each other make one word.
const TYPING: f64 = 700.0;

/// The submenu that is open.
#[derive(Clone, Copy)]
struct Submenu {
    /// The entry it belongs to.
    at: usize,
    anchor: Anchor,
    by_pointer: bool,
}

#[component]
fn Menu(
    anchor: Anchor,
    place: (Side, Align),
    entries: Vec<MenuEntry>,
    opener: Option<web_sys::Element>,
    #[prop(into)] label: Signal<String>,
    search: Option<&'static str>,
    /// An entry was chosen or everything is to be dismissed.
    #[prop(into)]
    on_close: Callback<()>,
    /// Only this menu is left: Escape, or ArrowLeft in a submenu.
    #[prop(into)]
    on_leave: Callback<()>,
    /// Opened by hovering: the focus stays where it is until a key asks for more.
    #[prop(optional)]
    by_pointer: bool,
) -> impl IntoView {
    crate::phone::layer();
    let layer = NodeRef::<html::Div>::new();
    let id = unique();
    let is_submenu = place.0 == Side::Beside;
    let before = StoredValue::new_local(focused());
    let give_back = move || before.with_value(|before| refocus(before.as_ref()));
    // A press in the menu before this one only closes this one.
    let dismiss = if is_submenu { on_leave } else { on_close };
    float(layer, anchor, place, opener, dismiss);
    let close_all = Callback::new(move |()| {
        on_close.run(());
        // First, so that what the entry opens can take the focus.
        give_back();
    });

    let query = RwSignal::new(String::new());
    let entries = StoredValue::new(entries);
    // Read again when the search changes; entries themselves stay as they were on opening.
    let shown = Signal::derive(move || {
        query.with(|query| entries.with_value(|entries| searched(entries, query)))
    });
    let enabled = move || {
        shown.with_untracked(|shown| shown.iter().map(MenuEntry::enabled).collect::<Vec<_>>())
    };
    let current = RwSignal::new(None::<usize>);
    let sub = RwSignal::new(None::<Submenu>);
    let row = move |at: usize| {
        layer
            .get_untracked()
            .and_then(|layer| {
                layer
                    .query_selector(&format!("#menu-{id}-{at}"))
                    .ok()
                    .flatten()
            })
            .and_then(|item| item.dyn_into::<web_sys::HtmlElement>().ok())
    };
    let focus = move |at: Option<usize>| {
        let Some(at) = at else { return };
        current.set(Some(at));
        if let Some(row) = row(at) {
            if search.is_none() {
                let _ = row.focus();
            } else {
                super::scroll_to(&row);
            }
        }
    };
    let submenu_of = move |at: usize| {
        shown.with_untracked(|shown| match shown.get(at) {
            Some(MenuEntry::Item(item)) if !item.disabled => item.submenu.clone(),
            _ => None,
        })
    };
    let open_sub = move |at: usize, by_pointer: bool| {
        if submenu_of(at).is_some()
            && let Some(row) = row(at)
        {
            sub.set(Some(Submenu {
                at,
                anchor: Anchor::of(&row),
                by_pointer,
            }));
        }
    };
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let stay = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    };
    let settle_on = move |at: usize| {
        stay();
        if sub.with_untracked(|sub| sub.as_ref().is_some_and(|open| open.at == at)) {
            return;
        }
        let settle = move || {
            if current.try_get_untracked().flatten() == Some(at) {
                sub.set(None);
                open_sub(at, true);
            }
        };
        timer.set_value(set_timeout_with_handle(settle, PASSING).ok());
    };
    on_cleanup(stay);

    Effect::new(move || {
        let Some(layer) = layer.get() else { return };
        if search.is_some() {
            if let Ok(Some(field)) = layer.query_selector("input") {
                let _ = field.unchecked_into::<web_sys::HtmlElement>().focus();
            }
            // Again after each letter: the best match comes first.
            query.track();
        }
        if !by_pointer {
            focus(step_from(&enabled(), None, 1));
        }
    });

    let typed = StoredValue::new((String::new(), 0.0));
    let type_to = move |letter: char| {
        let now = js_sys::Date::now();
        let word = typed
            .try_update_value(|(word, last)| {
                if now - *last > TYPING {
                    word.clear();
                }
                *last = now;
                word.push(letter);
                word.clone()
            })
            .unwrap_or_default();
        shown.with_untracked(|shown| {
            let labels: Vec<_> = shown.iter().map(MenuEntry::label).collect();
            starting_with(&labels, current.get_untracked(), &word)
        })
    };
    let choose = move |at: usize| {
        let item = shown.with_untracked(|shown| match shown.get(at) {
            Some(MenuEntry::Item(item)) if !item.disabled => Some(item.clone()),
            _ => None,
        });
        let Some(item) = item else { return };
        if item.submenu.is_some() {
            open_sub(at, false);
        } else {
            if !item.stays {
                close_all.run(());
            }
            (item.run)();
        }
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        event.stop_propagation();
        if event.is_composing() {
            return;
        }
        let at = current.get_untracked();
        let key = event.key();
        let next = match key.as_str() {
            "ArrowDown" => step_from(&enabled(), at, 1),
            "ArrowUp" => step_from(&enabled(), at, -1),
            "Home" if search.is_none() => step_from(&enabled(), None, 1), // not translated
            "End" if search.is_none() => step_from(&enabled(), None, -1), // not translated
            "Escape" | "Tab" => {
                event.prevent_default();
                on_leave.run(());
                return give_back();
            }
            "ArrowLeft" if is_submenu && search.is_none() => {
                event.prevent_default();
                on_leave.run(());
                return give_back();
            }
            "ArrowRight" if search.is_none() => {
                event.prevent_default();
                return at.into_iter().for_each(|at| open_sub(at, false));
            }
            "Enter" => {
                event.prevent_default();
                return at.into_iter().for_each(choose);
            }
            // A space typed after a letter is part of the word.
            " " if search.is_none()
                && typed.with_value(|(_, last)| js_sys::Date::now() - last > TYPING) =>
            {
                event.prevent_default();
                return at.into_iter().for_each(choose);
            }
            _ if search.is_some() || event.ctrl_key() || event.meta_key() || event.alt_key() => {
                return;
            }
            key => {
                let mut letters = key.chars();
                match (letters.next(), letters.next()) {
                    (Some(letter), None) => {
                        let direct = shown.with_untracked(|shown| with_letter(shown, letter));
                        if let Some(at) = direct {
                            event.prevent_default();
                            return choose(at);
                        }
                        type_to(letter)
                    }
                    _ => None,
                }
            }
        };
        event.prevent_default();
        sub.set(None);
        focus(next);
    };

    let rows = move || {
        shown
            .get()
            .into_iter()
            .enumerate()
            .map(|(at, entry)| match entry {
                MenuEntry::Separator => {
                    view! { <div class="menu-line" role="separator"></div> }.into_any()
                }
                MenuEntry::Heading(label) => {
                    view! { <div class="menu-heading" role="presentation">{label}</div> }.into_any()
                }
                MenuEntry::Note(text) => {
                    view! { <p class="menu-note" role="presentation">{text}</p> }.into_any()
                }
                MenuEntry::Item(item) => view! {
                    <Row
                        id=format!("menu-{id}-{at}")
                        item=*item
                        current=Signal::derive(move || current.get() == Some(at))
                        open=Signal::derive(move || {
                            sub.with(|sub| sub.as_ref().is_some_and(|open| open.at == at))
                        })
                        on_point=move |()| {
                            if current.get_untracked() != Some(at) {
                                focus(Some(at));
                                settle_on(at);
                            }
                        }
                        on_choose=move |()| choose(at)
                    />
                }
                .into_any(),
            })
            .collect_view()
    };
    let submenu = move || {
        sub.get().and_then(
            |Submenu {
                 at,
                 anchor,
                 by_pointer,
             }| {
                let entries = submenu_of(at)?();
                let leave = move |()| sub.set(None);
                Some(
                    view! {
                        <div on:pointerenter=move |_| {
                            stay();
                            current.set(Some(at));
                        }>
                            <Menu
                                anchor place=(Side::Beside, Align::Start) entries opener=None label
                                search=None on_close=close_all on_leave=leave by_pointer
                            />
                        </div>
                    }
                    .into_any(),
                )
            },
        )
    };

    view! {
        <div
            class="layer menu floating"
            popover="manual"
            data-layer="menu"
            node_ref=layer
            on:keydown=on_key
            on:click=|event| event.stop_propagation()
            on:contextmenu=|event| event.prevent_default()
        >
            {search.map(|placeholder| view! {
                <SearchRow
                    query placeholder label controls=format!("menu-{id}")
                    active=Signal::derive(move || current.get().map(|at| format!("menu-{id}-{at}")))
                />
            })}
            <super::small::ScrollFade>
                <div class="menu-rows" role="menu" id=format!("menu-{id}") aria-label=label>
                    {rows}
                    <Show when=move || shown.with(Vec::is_empty)>
                        <p class="picker-empty">{t!("Nothing matches", "Aucun résultat")}</p>
                    </Show>
                </div>
            </super::small::ScrollFade>
            {submenu}
        </div>
    }
}

/// The search field at the top of a menu or a picker, which keeps the focus while the
/// arrows move through the rows.
#[component]
pub(super) fn SearchRow(
    query: RwSignal<String>,
    #[prop(into)] placeholder: String,
    label: Signal<String>,
    /// Id of the list it searches.
    controls: String,
    /// Id of the row that Enter would choose.
    active: Signal<Option<String>>,
) -> impl IntoView {
    view! {
        <div class="menu-search">
            <Glyph icon=Icon::Search/>
            <input
                type="search"
                placeholder=placeholder
                role="combobox"
                aria-expanded="true"
                aria-controls=controls
                aria-activedescendant=active
                aria-label=label
                autocomplete="off"
                spellcheck="false"
                bind:value=query
            />
        </div>
    }
}

#[component]
fn Row(
    id: String,
    item: MenuItem,
    current: Signal<bool>,
    /// Its submenu is open.
    open: Signal<bool>,
    #[prop(into)] on_point: Callback<()>,
    #[prop(into)] on_choose: Callback<()>,
) -> impl IntoView {
    let role = match item.state {
        Some(State::Radio(_)) => "menuitemradio",
        Some(_) => "menuitemcheckbox",
        None => "menuitem",
    };
    let on = item.state.map(State::on);
    let radio = matches!(item.state, Some(State::Radio(_)));
    let has_submenu = item.submenu.is_some();
    let leading = move || match (item.mark, item.icon, item.state) {
        (Some(mark), ..) => Some(view! { <span class="menu-mark">{mark.run()}</span> }.into_any()),
        (None, Some(icon), _) => Some(view! { <Glyph icon/> }.into_any()),
        (None, None, Some(State::Check(on))) => Some(
            view! {
                <span class="menu-mark">
                    {move || on.get().then(|| view! { <Glyph icon=Icon::Check/> })}
                </span>
            }
            .into_any(),
        ),
        _ => None,
    };
    let ticked_after = match (item.state, item.icon.is_some()) {
        (Some(State::Check(on)), true) => Some(on),
        _ => None,
    };
    let trailing = view! {
        {item.detail.map(|detail| view! { <span class="menu-detail">{detail}</span> })}
        {item.shortcut.map(|keys| view! { <kbd>{keys}</kbd> })}
        {ticked_after.map(|on| move || on.get().then(|| view! { <Glyph icon=Icon::Check/> }))}
        {matches!(item.state, Some(State::Switch(_))).then(|| view! {
            <input
                type="checkbox" class="toggle toggle-sm" tabindex="-1" aria-hidden="true"
                prop:checked=move || on.is_some_and(|on| on.get())
            />
        })}
        {has_submenu.then(|| view! {
            <span class="menu-mark menu-more"><Glyph icon=Icon::ChevronRight/></span>
        })}
    };
    view! {
        <button
            type="button"
            class="menu-item"
            id=id
            class:destructive=item.destructive
            class:inset=item.inset
            class:current=current
            class:chosen=move || radio && on.is_some_and(|on| on.get())
            role=role
            tabindex="-1"
            aria-checked=move || on.map(|on| if on.get() { "true" } else { "false" })
            aria-haspopup=has_submenu.then_some("menu")
            aria-expanded=move || has_submenu.then(|| if open.get() { "true" } else { "false" })
            // Not `disabled`: a disabled button shows no tooltip to say why.
            aria-disabled=item.disabled.then_some("true")
            data-tip=item.tip
            data-tip-side="beside"
            on:pointermove=move |_| {
                if !item.disabled {
                    on_point.run(());
                }
            }
            on:click=move |event| {
                event.stop_propagation();
                on_choose.run(());
            }
        >
            {leading()}
            <span class="menu-label">
                {item.label}
                {item.hint.map(|hint| view! { <small>{hint}</small> })}
            </span>
            {trailing}
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_skip_disabled_entries_and_go_round() {
        let enabled = [false, true, false, true];
        assert_eq!(step_from(&enabled, None, 1), Some(1));
        assert_eq!(step_from(&enabled, None, -1), Some(3));
        assert_eq!(step_from(&enabled, Some(1), 1), Some(3));
        assert_eq!(step_from(&enabled, Some(3), 1), Some(1));
        assert_eq!(step_from(&enabled, Some(1), -1), Some(3));
        assert_eq!(step_from(&[true], Some(0), 1), Some(0));
        assert_eq!(step_from(&[false, false], None, 1), None);
        assert_eq!(step_from(&[], None, 1), None);
    }

    #[test]
    fn typing_a_letter_cycles_through_its_entries() {
        let labels = [Some("Rename"), None, Some("Écrire"), Some("remove")];
        assert_eq!(starting_with(&labels, None, "r"), Some(0));
        assert_eq!(starting_with(&labels, Some(0), "R"), Some(3));
        assert_eq!(starting_with(&labels, Some(0), "rr"), Some(3));
        assert_eq!(starting_with(&labels, Some(3), "r"), Some(0));
        assert_eq!(starting_with(&labels, None, "é"), Some(2));
        assert_eq!(starting_with(&labels, None, "x"), None);
        assert_eq!(starting_with(&labels, None, ""), None);
        assert_eq!(starting_with(&[], None, "x"), None);
    }

    #[test]
    fn a_letter_chooses_its_entry_unless_it_is_disabled() {
        let entries: Vec<MenuEntry> = vec![
            MenuEntry::Separator,
            MenuEntry::item("Terminal", || {}).letter('t').into(),
            MenuEntry::item("Files", || {})
                .letter('F')
                .disabled(true)
                .into(),
        ];
        assert_eq!(with_letter(&entries, 'T'), Some(1));
        assert_eq!(with_letter(&entries, 't'), Some(1));
        assert_eq!(with_letter(&entries, 'f'), None);
        assert_eq!(with_letter(&[], 't'), None);
    }

    #[test]
    fn typing_a_word_narrows_down_from_where_it_is() {
        let labels = [Some("Rename"), Some("Remove"), Some("Reload")];
        assert_eq!(starting_with(&labels, Some(0), "re"), Some(0));
        assert_eq!(starting_with(&labels, Some(0), "rem"), Some(1));
        assert_eq!(starting_with(&labels, Some(1), "rel"), Some(2));
        assert_eq!(starting_with(&labels, Some(1), "rex"), None);
    }

    #[test]
    fn a_search_drops_headings_and_an_empty_one_changes_nothing() {
        let entries = [
            MenuEntry::heading("Branches"),
            MenuEntry::item("main", || {}).into(),
            MenuEntry::Separator,
            MenuEntry::item("feature", || {}).hint("remote").into(),
        ];
        assert_eq!(searched(&entries, " ").len(), 4);
        let labels = |query| -> Vec<String> {
            let found = searched(&entries, query);
            found
                .iter()
                .filter_map(|entry| entry.label().map(str::to_owned))
                .collect()
        };
        assert_eq!(labels("mai"), ["main"]);
        assert_eq!(labels("remote"), ["feature"]);
        assert!(labels("zzz").is_empty());
    }
}
