//! Editing a name in place.

use crate::app::use_app;
use leptos::html;
use leptos::prelude::*;

/// Replaces a name while it is edited. Enter or leaving the field keeps the new one, Escape
/// drops it.
#[component]
pub fn RenameField(
    name: String,
    label: &'static str,
    /// Said when the field is left empty: the name stays as it was.
    empty: &'static str,
    /// CSS selector of the element to focus afterwards.
    row: String,
    /// Called with a name that is neither empty nor the old one.
    on_rename: impl Fn(String) + 'static,
) -> impl IntoView {
    let app = use_app();
    let input = NodeRef::<html::Input>::new();
    let value = RwSignal::new(name.clone());
    Effect::new(move || {
        if let Some(input) = input.get() {
            let _ = input.focus();
            input.select();
        }
    });
    let finish = move |keep: bool, back_to_row: bool| {
        // Removing the field also takes its focus away, which calls this again.
        if app.ui.renaming.with_untracked(Option::is_none) {
            return;
        }
        let typed = value.get_untracked().trim().to_owned();
        app.ui.renaming.set(None);
        if keep && typed.is_empty() {
            app.ui.toasts.error(empty);
        } else if keep && typed != name {
            on_rename(typed);
        }
        if back_to_row {
            let row = row.clone();
            request_animation_frame(move || {
                let row = document().query_selector(&row).ok().flatten();
                crate::ui::refocus(row.map(wasm_bindgen::JsCast::unchecked_into).as_ref());
            });
        }
    };
    let finish = StoredValue::new_local(finish);
    view! {
        <input
            type="text" class="rename" aria-label=label dir="auto"
            autocomplete="off" maxlength="200"
            node_ref=input
            bind:value=value
            on:click=|event| event.stop_propagation()
            on:dblclick=|event| event.stop_propagation()
            on:keydown=move |event| {
                event.stop_propagation();
                match event.key().as_str() {
                    "Enter" if !event.is_composing() => finish.with_value(|f| f(true, true)),
                    "Escape" => finish.with_value(|f| f(false, true)),
                    _ => {}
                }
            }
            on:blur=move |_| {
                finish.try_with_value(|f| f(true, false));
            }
        />
    }
}
