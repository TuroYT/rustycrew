//! Text fields, switches and segmented controls.

use super::unique;
use leptos::prelude::*;

/// A labelled line of text bound to a signal. Attributes such as `attr:autofocus`
/// and handlers such as `on:keydown` go on the wrapper; keys bubble up to it.
#[component]
pub fn TextField(
    #[prop(into)] label: Signal<String>,
    value: RwSignal<String>,
    #[prop(default = "")] placeholder: &'static str,
    /// Below the field, unless there is an error.
    #[prop(optional, into)]
    hint: MaybeProp<String>,
    /// Replaces the hint and marks the field as wrong.
    #[prop(optional, into)]
    error: MaybeProp<String>,
    /// For paths, commands and branches.
    #[prop(optional)]
    mono: bool,
    #[prop(optional)] autofocus: bool,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let id = format!("field-{}", unique());
    let note = format!("{id}-note");
    view! {
        <div class="field">
            <label for=id.clone()>{label}</label>
            <input
                id=id
                type="text"
                class="input"
                class:mono=mono
                placeholder=placeholder
                autofocus=autofocus
                autocomplete="off"
                autocapitalize=mono.then_some("none")
                spellcheck=if mono { "false" } else { "true" }
                disabled=disabled
                aria-invalid=move || error.get().map(|_| "true")
                aria-describedby=note.clone()
                bind:value=value
            />
            <p id=note class="note" class:note-error=move || error.get().is_some()>
                {move || error.get().or_else(|| hint.get())}
            </p>
        </div>
    }
}

/// Turns something on or off at once.
#[component]
pub fn Switch(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] checked: Signal<bool>,
    #[prop(into)] on_change: Callback<bool>,
    #[prop(optional, into)] hint: MaybeProp<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    view! {
        <label class="switch">
            <span class="switch-text">
                {label}
                {move || hint.get().map(|hint| view! { <small>{hint}</small> })}
            </span>
            <input
                type="checkbox"
                role="switch"
                prop:checked=checked
                disabled=disabled
                on:change=move |event| {
                    on_change.run(event_target_checked(&event));
                }
            />
        </label>
    }
}

/// One choice among a few, all visible. Arrow keys move between them.
#[component]
pub fn Segmented<T>(
    label: &'static str,
    /// Value and text of each choice.
    options: Vec<(T, &'static str)>,
    #[prop(into)] value: Signal<T>,
    #[prop(into)] on_change: Callback<T>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    // Radio buttons of one name behave as one control.
    let name = format!("segment-{}", unique());
    let options = options
        .into_iter()
        .map(|(option, text)| {
            view! {
                <label class="segment">
                    <input
                        type="radio"
                        name=name.clone()
                        prop:checked=move || value.get() == option
                        disabled=disabled
                        on:change=move |_| on_change.run(option)
                    />
                    <span>{text}</span>
                </label>
            }
        })
        .collect_view();
    view! { <div class="segmented" role="radiogroup" aria-label=label>{options}</div> }
}
