//! Modal dialogs, on the browser's own `<dialog>`: it keeps the focus inside, makes
//! the rest of the page inert and closes on Escape.

use super::button::IconButton;
use super::icon::Icon;
use super::{focused, refocus, unique};
use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// A modal dialog, open for as long as it is mounted. Put `autofocus` on the element
/// that should get the focus first.
#[component]
pub fn Dialog(
    #[prop(into)] title: Signal<String>,
    /// Escape, a press outside, or the close button.
    #[prop(into)]
    on_close: Callback<()>,
    /// `small`, `medium` (default) or `large`.
    #[prop(default = "medium")]
    size: &'static str,
    /// Buttons at the bottom, the main one last.
    #[prop(optional)]
    footer: Option<Children>,
    children: Children,
) -> impl IntoView {
    let id = format!("dialog-{}", unique());
    view! {
        <Modal labelled_by=id.clone() on_close class=match size {
            "small" => "dialog dialog-small",
            "large" => "dialog dialog-large",
            _ => "dialog",
        }>
            <header class="dialog-head">
                <h2 id=id>{title}</h2>
                <IconButton icon=Icon::Close label="Close" on:click=move |_| on_close.run(())/>
            </header>
            <div class="dialog-body">{children()}</div>
            {footer.map(|footer| view! { <footer class="dialog-foot">{footer()}</footer> })}
        </Modal>
    }
}

/// The bare modal behind [`Dialog`] and the palette.
#[component]
pub fn Modal(
    #[prop(into)] on_close: Callback<()>,
    /// Id of the element that names it.
    #[prop(optional, into)]
    labelled_by: Option<String>,
    /// Its name, when no element does.
    #[prop(optional)]
    label: Option<&'static str>,
    class: &'static str,
    children: Children,
) -> impl IntoView {
    let node = NodeRef::<html::Dialog>::new();
    let before = StoredValue::new_local(focused());
    Effect::new(move || {
        if let Some(dialog) = node.get().filter(|dialog| !dialog.open()) {
            let _ = dialog.show_modal();
        }
    });
    on_cleanup(move || {
        if let Some(Some(before)) = before.try_get_value() {
            // Once the dialog is gone, otherwise the page is still inert.
            request_animation_frame(move || {
                // Unless something else took the focus meanwhile.
                let free = document()
                    .active_element()
                    .is_none_or(|e| e.tag_name() == "BODY");
                if free {
                    refocus(Some(&before));
                }
            });
        }
    });
    // A press that starts inside and ends outside, as when selecting text, is not a
    // request to close.
    let outside = move |event: &web_sys::MouseEvent| {
        let target = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        target.is_some_and(|target| target.tag_name() == "DIALOG")
    };
    view! {
        <dialog
            class=class
            data-layer="dialog"
            node_ref=node
            aria-labelledby=labelled_by
            aria-label=label
            on:cancel=move |event: web_sys::Event| {
                event.prevent_default();
                on_close.run(());
            }
            on:mousedown=move |event| {
                if outside(&event) {
                    event.prevent_default();
                    on_close.run(());
                }
            }
        >
            // The padding lives here, so that a press on it counts as inside.
            <div class="dialog-sheet">{children()}</div>
        </dialog>
    }
}
