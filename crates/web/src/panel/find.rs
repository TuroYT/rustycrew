//! The bar that finds text in a terminal or in changes.

use crate::ui::{Icon, IconButton, Size, focused, refocus};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;

/// `3/12`, or `0/0`.
fn place(at: Option<usize>, count: usize) -> String {
    let at = at
        .filter(|_| count > 0)
        .map_or(0, |at| at.min(count - 1) + 1);
    format!("{at}/{count}")
}

/// The place to go to from `at` among `count`, going round.
pub fn step(at: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (at, forward) {
        (None, true) => 0,
        (None, false) | (Some(0), false) => last,
        (Some(at), true) if at >= last => 0,
        (Some(at), true) => at + 1,
        (Some(at), false) => (at - 1).min(last),
    })
}

/// A search field with the number of matches and arrows between them.
#[component]
pub fn FindBar(
    /// Such as `Find in terminal`.
    label: &'static str,
    query: RwSignal<String>,
    #[prop(into)] count: Signal<usize>,
    /// The match on screen.
    #[prop(into)]
    at: Signal<Option<usize>>,
    /// Changes when the shortcut is pressed again: the field takes the focus.
    #[prop(into)]
    asked: Signal<u32>,
    /// True goes to the next match, false to the previous one.
    #[prop(into)]
    on_step: Callback<bool>,
    #[prop(into)] on_close: Callback<()>,
) -> impl IntoView {
    let field = NodeRef::<html::Input>::new();
    let before = StoredValue::new_local(focused());
    // The focus goes back first: a terminal takes it for itself as it closes the bar.
    let close = move || {
        before.with_value(|before| refocus(before.as_ref()));
        on_close.run(());
    };
    Effect::new(move || {
        asked.track();
        if let Some(field) = field.get() {
            let _ = field.focus();
            field.select();
        }
    });
    let searching = move || query.with(|query| !query.is_empty());
    let nothing = Signal::derive(move || count.get() == 0);
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        let in_field = field.get_untracked().is_some_and(|field| {
            let field: &web_sys::EventTarget = field.as_ref();
            event.target().as_ref() == Some(field)
        });
        match event.key().as_str() {
            "Enter" if in_field => on_step.run(!event.shift_key()),
            "Escape" => close(),
            _ => return,
        }
        event.prevent_default();
        event.stop_propagation();
    };
    view! {
        <div class="find-bar" role="search" aria-label=label on:keydown=on_key>
            <input
                node_ref=field type="search" aria-label=label placeholder=label
                maxlength="200" spellcheck="false" autocomplete="off" bind:value=query
            />
            <span
                class="find-count tabular" aria-live="polite"
                class:none=move || searching() && nothing.get()
            >
                {move || searching().then(|| place(at.get(), count.get()))}
            </span>
            <IconButton
                icon=Icon::ChevronUp label={t!("Previous match", "Résultat précédent")} size=Size::Xs disabled=nothing
                on:click=move |_| on_step.run(false)
            />
            <IconButton
                icon=Icon::ChevronDown label={t!("Next match", "Résultat suivant")} size=Size::Xs disabled=nothing
                on:click=move |_| on_step.run(true)
            />
            <IconButton
                icon=Icon::X label={t!("Close find", "Fermer la recherche")} size=Size::Xs
                on:click=move |_| close()
            />
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_are_counted_from_one() {
        assert_eq!(place(None, 0), "0/0");
        assert_eq!(place(Some(3), 0), "0/0");
        assert_eq!(place(None, 4), "0/4");
        assert_eq!(place(Some(0), 4), "1/4");
        assert_eq!(place(Some(9), 4), "4/4");
    }

    #[test]
    fn steps_go_round() {
        assert_eq!(step(None, 0, true), None);
        assert_eq!(step(Some(2), 0, false), None);
        assert_eq!(step(None, 3, true), Some(0));
        assert_eq!(step(None, 3, false), Some(2));
        assert_eq!(step(Some(2), 3, true), Some(0));
        assert_eq!(step(Some(0), 3, false), Some(2));
        assert_eq!(step(Some(7), 3, false), Some(2));
        assert_eq!(step(Some(0), 1, true), Some(0));
    }
}
