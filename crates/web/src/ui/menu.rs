//! Menus: a button that opens one, and the context menu.

use super::float::{Anchor, float};
use super::icon::{Glyph, Icon};
use super::{focused, refocus};
use crate::app::use_app;
use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

#[derive(Clone, Debug)]
pub enum MenuEntry {
    Item(MenuItem),
    Separator,
}

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub label: String,
    pub icon: Option<Icon>,
    /// A second, quieter line.
    pub hint: Option<String>,
    /// Shown on the right, e.g. from `Commands::shortcut`.
    pub shortcut: Option<String>,
    pub danger: bool,
    pub disabled: bool,
    /// `Some` for an entry that is on or off, or one choice among several.
    pub checked: Option<bool>,
    pub run: Callback<()>,
}

impl MenuEntry {
    /// `MenuEntry::item("Rename", move || …).icon(Icon::Pencil)`
    pub fn item(label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> MenuItem {
        MenuItem {
            label: label.into(),
            icon: None,
            hint: None,
            shortcut: None,
            danger: false,
            disabled: false,
            checked: None,
            run: Callback::new(move |()| run()),
        }
    }

    fn enabled(&self) -> bool {
        matches!(self, Self::Item(item) if !item.disabled)
    }
}

impl MenuItem {
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    pub fn shortcut(mut self, shortcut: Option<String>) -> Self {
        self.shortcut = shortcut;
        self
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }
}

impl From<MenuItem> for MenuEntry {
    fn from(item: MenuItem) -> Self {
        Self::Item(item)
    }
}

/// A context menu to open through `Ui::context_menu`.
#[derive(Clone, Debug)]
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

/// The next enabled entry after `from` that starts with `typed`, going round.
fn starting_with(labels: &[Option<&str>], from: Option<usize>, typed: char) -> Option<usize> {
    let len = labels.len();
    let start = from.map_or(0, |at| at + 1);
    (0..len).map(|n| (start + n) % len).find(|&at| {
        labels[at]
            .and_then(|label| label.chars().next())
            .is_some_and(|c| c.to_lowercase().eq(typed.to_lowercase()))
    })
}

/// A button that opens a menu. `entries` is read each time the menu opens.
#[component]
pub fn MenuButton(
    /// Names the button, and the menu.
    #[prop(into)]
    label: Signal<String>,
    entries: impl Fn() -> Vec<MenuEntry> + Send + Sync + 'static,
    #[prop(default = "icon-button")] class: &'static str,
    #[prop(optional, into)] disabled: Signal<bool>,
    /// What the button shows. An icon alone gets `label` as its tooltip.
    children: Children,
) -> impl IntoView {
    let button = NodeRef::<html::Button>::new();
    let open = RwSignal::new(None::<(Anchor, Vec<MenuEntry>)>);
    let toggle = move |event: web_sys::MouseEvent| {
        event.prevent_default();
        event.stop_propagation();
        if open.with_untracked(Option::is_some) {
            open.set(None);
        } else if let Some(button) = button.get_untracked() {
            open.set(Some((Anchor::of(&button), entries())));
        }
    };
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
            on:click=toggle
        >
            {children()}
        </button>
        {move || open.get().map(|(anchor, entries)| {
            let opener = button.get_untracked().map(|b| b.unchecked_into());
            view! { <Menu anchor entries opener label on_close=move || open.set(None)/> }
        })}
    }
}

/// The context menu. Mounted once.
#[component]
pub fn MenuHost() -> impl IntoView {
    let menu = use_app().ui.menu;
    move || {
        menu.get().map(|MenuRequest { anchor, entries }| {
            view! { <Menu anchor entries opener=None label="Actions" on_close=move || menu.set(None)/> }
        })
    }
}

#[component]
fn Menu(
    anchor: Anchor,
    entries: Vec<MenuEntry>,
    opener: Option<web_sys::Element>,
    #[prop(into)] label: Signal<String>,
    on_close: impl Fn() + Send + Sync + 'static,
) -> impl IntoView {
    let layer = NodeRef::<html::Div>::new();
    let before = StoredValue::new_local(focused());
    let on_close = Callback::new(move |()| on_close());
    let give_back = move || before.with_value(|before| refocus(before.as_ref()));
    float(layer, anchor, opener, on_close);

    let enabled = StoredValue::new(entries.iter().map(MenuEntry::enabled).collect::<Vec<_>>());
    let current = RwSignal::new(None::<usize>);
    let focus = move |at: Option<usize>| {
        let Some(at) = at else { return };
        current.set(Some(at));
        let selector = format!("[data-at='{at}']");
        let found = layer
            .get_untracked()
            .and_then(|layer| layer.query_selector(&selector).ok().flatten());
        if let Some(item) = found.and_then(|item| item.dyn_into::<web_sys::HtmlElement>().ok()) {
            let _ = item.focus();
        }
    };
    Effect::new(move || {
        if layer.get().is_some() {
            focus(enabled.with_value(|enabled| step_from(enabled, None, 1)));
        }
    });

    let labels: Vec<Option<String>> = entries
        .iter()
        .map(|entry| match entry {
            MenuEntry::Item(item) if !item.disabled => Some(item.label.clone()),
            _ => None,
        })
        .collect();
    let on_key = move |event: web_sys::KeyboardEvent| {
        event.stop_propagation();
        let step = |from, by| enabled.with_value(|enabled| step_from(enabled, from, by));
        let at = current.get_untracked();
        let next = match event.key().as_str() {
            "ArrowDown" => step(at, 1),
            "ArrowUp" => step(at, -1),
            "Home" => step(None, 1),
            "End" => step(None, -1),
            "Escape" | "Tab" => {
                event.prevent_default();
                on_close.run(());
                return give_back();
            }
            // Enter and Space click the focused button by themselves.
            "Enter" | " " => return,
            key => {
                let mut typed = key.chars();
                match (typed.next(), typed.next()) {
                    (Some(c), None) => {
                        let labels: Vec<_> = labels.iter().map(Option::as_deref).collect();
                        starting_with(&labels, at, c)
                    }
                    _ => None,
                }
            }
        };
        event.prevent_default();
        focus(next);
    };

    let rows = entries
        .into_iter()
        .enumerate()
        .map(|(at, entry)| match entry {
            MenuEntry::Separator => {
                view! { <div class="menu-line" role="separator"></div> }.into_any()
            }
            MenuEntry::Item(item) => {
                let role = if item.checked.is_some() {
                    "menuitemcheckbox"
                } else {
                    "menuitem"
                };
                let run = item.run;
                view! {
                    <button
                        type="button"
                        class="menu-item"
                        class:danger=item.danger
                        role=role
                        tabindex="-1"
                        data-at=at
                        aria-checked=item.checked.map(|on| if on { "true" } else { "false" })
                        disabled=item.disabled
                        on:pointermove=move |_| {
                            if current.get_untracked() != Some(at) {
                                focus(Some(at));
                            }
                        }
                        on:click=move |event| {
                            event.stop_propagation();
                            on_close.run(());
                            // First, so that what the entry opens can take the focus.
                            give_back();
                            run.run(());
                        }
                    >
                        <span class="menu-icon">
                            {match (item.checked, item.icon) {
                                (Some(true), None) => Some(view! { <Glyph icon=Icon::Check/> }),
                                (_, icon) => icon.map(|icon| view! { <Glyph icon/> }),
                            }}
                        </span>
                        <span class="menu-label">
                            {item.label}
                            {item.hint.map(|hint| view! { <small>{hint}</small> })}
                        </span>
                        {item.shortcut.map(|keys| view! { <kbd>{keys}</kbd> })}
                    </button>
                }
                .into_any()
            }
        })
        .collect_view();

    view! {
        <div
            class="layer menu"
            popover="manual"
            role="menu"
            aria-label=label
            data-layer="menu"
            node_ref=layer
            on:keydown=on_key
            on:click=|event| event.stop_propagation()
            on:contextmenu=|event| event.prevent_default()
        >
            {rows}
        </div>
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
        assert_eq!(starting_with(&labels, None, 'r'), Some(0));
        assert_eq!(starting_with(&labels, Some(0), 'R'), Some(3));
        assert_eq!(starting_with(&labels, Some(3), 'r'), Some(0));
        assert_eq!(starting_with(&labels, None, 'é'), Some(2));
        assert_eq!(starting_with(&labels, None, 'x'), None);
        assert_eq!(starting_with(&[], None, 'x'), None);
    }
}
