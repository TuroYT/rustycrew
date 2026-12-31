//! Pickers: a button that opens a list to choose from, searchable when it is long.

use super::button::{Kind, Size, button_classes};
use super::float::{Align, Anchor, Side, float};
use super::icon::{Glyph, Icon};
use super::menu::SearchRow;
use super::{refocus, unique};
use crate::fuzzy;
use leptos::children::ViewFn;
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use wasm_bindgen::JsCast;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
    /// A second, quieter line. Searched too.
    pub hint: String,
    /// Quieter text on the right.
    pub detail: String,
    /// Options of one group follow each other under its name.
    pub group: String,
    pub icon: Option<Icon>,
    pub disabled: bool,
}

impl SelectOption {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            ..Self::default()
        }
    }
}

/// From this many options on, a search field appears.
const SEARCH_FROM: usize = 8;

/// Best matches first when searching, otherwise in the given order.
fn matching(options: &[SelectOption], query: &str) -> Vec<SelectOption> {
    let text = |option: &SelectOption| format!("{} {} {}", option.label, option.hint, option.group);
    fuzzy::rank(query, options.iter().cloned(), text)
        .into_iter()
        .map(|(option, _)| option)
        .collect()
}

/// Moves among enabled options, stopping at both ends.
fn move_to(options: &[SelectOption], from: usize, step: isize) -> usize {
    let mut at = from;
    while let Some(next) = at.checked_add_signed(step).filter(|&n| n < options.len()) {
        at = next;
        if !options[at].disabled {
            return at;
        }
    }
    from
}

/// Lets the user pick one option.
#[component]
pub fn Select(
    #[prop(into)] options: Signal<Vec<SelectOption>>,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_change: Callback<String>,
    /// Names the control.
    #[prop(into)]
    label: Signal<String>,
    /// Shown when `value` is not among the options.
    #[prop(default = t!("Choose", "Choisir"))]
    placeholder: &'static str,
    #[prop(optional, into)] icon: Option<Icon>,
    /// Drops the line around the button, for toolbars.
    #[prop(optional)]
    quiet: bool,
    #[prop(optional)] size: Size,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let shown = Memo::new(move |_| {
        let value = value.get();
        options.with(|options| {
            options
                .iter()
                .find(|option| option.value == value)
                .map_or_else(|| placeholder.to_owned(), |option| option.label.clone())
        })
    });
    let kind = if quiet { Kind::Ghost } else { Kind::Outline };
    view! {
        <Combobox
            options value on_change disabled
            label=Signal::derive(move || format!("{}: {}", label.get(), shown.get()))
            class=format!("{} select", button_classes(kind, size))
            always_search=false
        >
            {icon.map(|icon| view! { <Glyph icon/> })}
            <span class="select-value truncate">{shown}</span>
            <Glyph icon=Icon::ChevronDown/>
        </Combobox>
    }
}

/// A button of any look that opens a searchable list.
#[component]
pub fn Combobox(
    #[prop(into)] options: Signal<Vec<SelectOption>>,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_change: Callback<String>,
    /// Names the button and the list.
    #[prop(into)]
    label: Signal<String>,
    /// Classes of the button, from `button_classes`.
    #[prop(into)]
    class: String,
    #[prop(default = t!("Search", "Rechercher"))] search: &'static str,
    /// Without it, short lists have no search field.
    #[prop(default = true)]
    always_search: bool,
    /// Said when nothing matches.
    #[prop(default = t!("Nothing matches", "Aucun résultat"))]
    empty: &'static str,
    /// A line under the list: what is still loading, or what went wrong.
    #[prop(optional, into)]
    status: Option<ViewFn>,
    /// Shown on hover.
    #[prop(optional, into)]
    tip: MaybeProp<String>,
    #[prop(optional)] side: Side,
    #[prop(optional)] align: Align,
    #[prop(optional, into)] disabled: Signal<bool>,
    children: Children,
) -> impl IntoView {
    let button = NodeRef::<html::Button>::new();
    let open = RwSignal::new(None::<Anchor>);
    let show = move || open.set(button.get_untracked().map(|button| Anchor::of(&button)));
    let close = move |give_back: bool| {
        open.set(None);
        if give_back {
            refocus(button.get_untracked().as_deref());
        }
    };
    view! {
        <button
            type="button"
            class=class
            node_ref=button
            disabled=disabled
            aria-haspopup="listbox"
            aria-expanded=move || if open.get().is_some() { "true" } else { "false" }
            aria-label=label
            data-tip=move || tip.get()
            on:click=move |event| {
                event.prevent_default();
                if open.get_untracked().is_some() {
                    open.set(None);
                } else {
                    show();
                }
            }
            on:keydown=move |event| {
                if open.get_untracked().is_none()
                    && matches!(event.key().as_str(), "ArrowDown" | "ArrowUp")
                {
                    event.prevent_default();
                    show();
                }
            }
        >
            {children()}
        </button>
        {move || open.get().map(|anchor| {
            let opener = button.get_untracked().map(|button| button.unchecked_into());
            view! {
                <Picker
                    anchor place=(side, align) opener options label search always_search empty
                    status=status.clone()
                    value=value.get_untracked()
                    on_pick=move |picked| {
                        close(true);
                        on_change.run(picked);
                    }
                    on_close=close
                />
            }
        })}
    }
}

#[component]
fn Picker(
    anchor: Anchor,
    place: (Side, Align),
    opener: Option<web_sys::Element>,
    options: Signal<Vec<SelectOption>>,
    value: String,
    label: Signal<String>,
    search: &'static str,
    always_search: bool,
    empty: &'static str,
    status: Option<ViewFn>,
    on_pick: impl Fn(String) + Copy + Send + Sync + 'static,
    /// Told whether the button should get the focus back.
    on_close: impl Fn(bool) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    crate::phone::layer();
    let layer = NodeRef::<html::Div>::new();
    let id = unique();
    let query = RwSignal::new(String::new());
    let searchable =
        always_search || options.with_untracked(|options| options.len() >= SEARCH_FROM);
    let found =
        Memo::new(move |_| options.with(|options| query.with(|query| matching(options, query))));
    let selected = StoredValue::new(value);
    let first = move || {
        found.with(|found| {
            let current = selected.with_value(|value| found.iter().position(|o| o.value == *value));
            current
                .filter(|_| query.with_untracked(String::is_empty))
                .or_else(|| found.iter().position(|option| !option.disabled))
                .unwrap_or(0)
        })
    };
    let current = RwSignal::new(untrack(first));
    // A new search starts again from the best match.
    Effect::new(move |ran: Option<()>| {
        let at = first();
        if ran.is_some() {
            current.set(at);
        }
    });
    Effect::new(move || {
        let selector = format!("#option-{id}-{}", current.get());
        if let Ok(Some(option)) = document().query_selector(&selector) {
            super::scroll_to(&option);
        }
    });
    float(
        layer,
        anchor,
        place,
        opener,
        Callback::new(move |()| on_close(false)),
    );
    Effect::new(move || {
        let target = layer.get().and_then(|layer| {
            let search = layer.query_selector("input").ok().flatten();
            search.or_else(|| layer.query_selector("[role=listbox]").ok().flatten())
        });
        if let Some(target) = target.and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok()) {
            let _ = target.focus();
        }
    });

    let pick = move |at: usize| {
        let picked = found.with_untracked(|found| found.get(at).filter(|o| !o.disabled).cloned());
        if let Some(option) = picked {
            on_pick(option.value);
        }
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        event.stop_propagation();
        let go = |from: usize, step| {
            current.set(found.with_untracked(|found| move_to(found, from, step)));
        };
        let at = current.get_untracked();
        match event.key().as_str() {
            "ArrowDown" => go(at, 1),
            "ArrowUp" => go(at, -1),
            "PageDown" => (0..8).for_each(|_| go(current.get_untracked(), 1)),
            "PageUp" => (0..8).for_each(|_| go(current.get_untracked(), -1)),
            "Enter" if !event.is_composing() => pick(at),
            " " if !searchable => pick(at),
            "Escape" | "Tab" => on_close(true),
            _ => return,
        }
        event.prevent_default();
    };
    let rows = move || {
        let mut group = String::new();
        found
            .get()
            .into_iter()
            .enumerate()
            .map(|(at, option)| {
                // Search mixes groups, so names would repeat.
                let heading = (option.group != group && query.with_untracked(String::is_empty))
                    .then(|| option.group.clone())
                    .filter(|name| !name.is_empty());
                group.clone_from(&option.group);
                let is_selected = selected.with_value(|value| *value == option.value);
                view! {
                    {heading.map(|name| view! { <div class="menu-heading" role="presentation">{name}</div> })}
                    <div
                        class="menu-item"
                        role="option"
                        id=format!("option-{id}-{at}")
                        class:current=move || current.get() == at
                        class:chosen=is_selected
                        aria-selected=if is_selected { "true" } else { "false" }
                        aria-disabled=option.disabled.then_some("true")
                        on:pointermove=move |_| {
                            if !option.disabled && current.get_untracked() != at {
                                current.set(at);
                            }
                        }
                        on:click=move |_| pick(at)
                    >
                        {option.icon.map(|icon| view! { <Glyph icon/> })}
                        <span class="menu-label">
                            {option.label}
                            {(!option.hint.is_empty()).then(|| view! { <small>{option.hint}</small> })}
                        </span>
                        {(!option.detail.is_empty()).then(|| view! { <span class="menu-detail">{option.detail}</span> })}
                    </div>
                }
            })
            .collect_view()
    };
    let active = move || format!("option-{id}-{}", current.get());
    view! {
        <div
            class="layer picker floating"
            class:combobox=searchable
            popover="manual"
            data-layer="picker"
            node_ref=layer
            on:keydown=on_key
            on:click=|event| event.stop_propagation()
        >
            {searchable.then(|| view! {
                <SearchRow
                    query placeholder=search label controls=format!("list-{id}")
                    active=Signal::derive(move || Some(active()))
                />
            })}
            <super::small::ScrollFade class="picker-list">
                <div
                    role="listbox"
                    class="picker-options"
                    tabindex="-1"
                    id=format!("list-{id}")
                    aria-label=label
                    aria-activedescendant=active
                >
                    {rows}
                    <Show when=move || found.with(Vec::is_empty)>
                        <p class="picker-empty">{empty}</p>
                    </Show>
                </div>
            </super::small::ScrollFade>
            {status.map(|status| view! { <div class="picker-status">{status.run()}</div> })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(label: &str, disabled: bool) -> SelectOption {
        SelectOption {
            hint: format!("hint of {label}"),
            disabled,
            ..SelectOption::new(label, label)
        }
    }

    #[test]
    fn moving_skips_disabled_options_and_stops_at_the_ends() {
        let options = [
            option("a", true),
            option("b", false),
            option("c", true),
            option("d", false),
        ];
        assert_eq!(move_to(&options, 1, 1), 3);
        assert_eq!(move_to(&options, 3, 1), 3);
        assert_eq!(move_to(&options, 3, -1), 1);
        assert_eq!(move_to(&options, 1, -1), 1);
        assert_eq!(move_to(&[], 0, 1), 0);
    }

    #[test]
    fn search_ranks_and_an_empty_query_keeps_the_order() {
        let options = [option("sonnet", false), option("opus", false)];
        let labels = |query| -> Vec<String> {
            matching(&options, query)
                .into_iter()
                .map(|o| o.label)
                .collect()
        };
        assert_eq!(labels(""), ["sonnet", "opus"]);
        assert_eq!(labels("op"), ["opus"]);
        assert_eq!(labels("hint opus"), ["opus"]);
        assert!(labels("haiku").is_empty());
    }
}
