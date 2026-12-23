//! A picker: a button that opens a searchable list.

use super::float::{Anchor, float};
use super::icon::{Glyph, Icon};
use super::{refocus, unique};
use crate::fuzzy;
use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
    /// A second, quieter line. Searched too.
    pub hint: String,
    /// Options of one group follow each other under its name.
    pub group: String,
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
    #[prop(default = "Choose")]
    placeholder: &'static str,
    #[prop(optional, into)] icon: Option<Icon>,
    /// `quiet` drops the line around the button, for toolbars.
    #[prop(optional)]
    quiet: bool,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let button = NodeRef::<html::Button>::new();
    let open = RwSignal::new(None::<Anchor>);
    let shown = move || {
        let value = value.get();
        options.with(|options| {
            options
                .iter()
                .find(|option| option.value == value)
                .map_or_else(|| placeholder.to_owned(), |option| option.label.clone())
        })
    };
    let toggle = move |event: web_sys::MouseEvent| {
        event.prevent_default();
        let next = match (open.get_untracked(), button.get_untracked()) {
            (None, Some(button)) => Some(Anchor::of(&button)),
            _ => None,
        };
        open.set(next);
    };
    let close = move |give_back: bool| {
        open.set(None);
        if give_back {
            refocus(button.get_untracked().as_deref());
        }
    };
    view! {
        <button
            type="button"
            class="button select"
            class:button-quiet=quiet
            node_ref=button
            disabled=disabled
            aria-haspopup="listbox"
            aria-expanded=move || if open.get().is_some() { "true" } else { "false" }
            aria-label=move || format!("{}: {}", label.get(), shown())
            on:click=toggle
            on:keydown=move |event| {
                if open.get_untracked().is_none()
                    && matches!(event.key().as_str(), "ArrowDown" | "ArrowUp")
                {
                    event.prevent_default();
                    open.set(button.get_untracked().map(|button| Anchor::of(&button)));
                }
            }
        >
            {icon.map(|icon| view! { <Glyph icon/> })}
            <span class="select-value">{shown}</span>
            <Glyph icon=Icon::ChevronDown/>
        </button>
        {move || open.get().map(|anchor| {
            let opener = button.get_untracked().map(|button| button.unchecked_into());
            view! {
                <Picker
                    anchor opener options label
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
    opener: Option<web_sys::Element>,
    options: Signal<Vec<SelectOption>>,
    value: String,
    label: Signal<String>,
    on_pick: impl Fn(String) + Copy + Send + Sync + 'static,
    /// Told whether the button should get the focus back.
    on_close: impl Fn(bool) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let layer = NodeRef::<html::Div>::new();
    let id = unique();
    let query = RwSignal::new(String::new());
    let searchable = options.with_untracked(|options| options.len() >= SEARCH_FROM);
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
            let options = web_sys::ScrollIntoViewOptions::new();
            options.set_block(web_sys::ScrollLogicalPosition::Nearest);
            option.scroll_into_view_with_scroll_into_view_options(&options);
        }
    });
    float(
        layer,
        anchor,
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
                        class:disabled=option.disabled
                        aria-selected=if is_selected { "true" } else { "false" }
                        aria-disabled=option.disabled.then_some("true")
                        on:pointermove=move |_| {
                            if !option.disabled && current.get_untracked() != at {
                                current.set(at);
                            }
                        }
                        on:click=move |_| pick(at)
                    >
                        <span class="menu-icon">{is_selected.then(|| view! { <Glyph icon=Icon::Check/> })}</span>
                        <span class="menu-label">
                            {option.label}
                            {(!option.hint.is_empty()).then(|| view! { <small>{option.hint}</small> })}
                        </span>
                    </div>
                }
            })
            .collect_view()
    };
    let active = move || format!("option-{id}-{}", current.get());
    view! {
        <div
            class="layer picker"
            popover="manual"
            data-layer="picker"
            node_ref=layer
            on:keydown=on_key
            on:click=|event| event.stop_propagation()
        >
            {searchable.then(|| view! {
                <input
                    type="search"
                    class="picker-search"
                    placeholder="Search"
                    role="combobox"
                    aria-expanded="true"
                    aria-controls=format!("list-{id}")
                    aria-activedescendant=active
                    aria-label=label
                    autocomplete="off"
                    spellcheck="false"
                    bind:value=query
                />
            })}
            <div
                class="picker-list"
                role="listbox"
                tabindex="-1"
                id=format!("list-{id}")
                aria-label=label
                aria-activedescendant=active
            >
                {rows}
                <Show when=move || found.with(Vec::is_empty)>
                    <p class="picker-empty">"Nothing matches"</p>
                </Show>
            </div>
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
