//! Modal dialogs, on the browser's own `<dialog>`: it keeps the focus inside, makes
//! the rest of the page inert and closes on Escape.

use super::button::IconButton;
use super::icon::Icon;
use super::motion::{grow_from_press, leave_on_cleanup};
use super::{focused, refocus, unique};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::common;
use wasm_bindgen::JsCast;

/// A modal dialog, open for as long as it is mounted: centred, or at the bottom of a
/// narrow screen. Put `autofocus` on the element that should get the focus first.
#[component]
pub fn Dialog(
    #[prop(into)] title: Signal<String>,
    /// Quieter text under the title.
    #[prop(optional, into)]
    description: MaybeProp<String>,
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
    let class = match size {
        "small" => "dialog floating dialog-small", // not translated
        "large" => "dialog floating dialog-large", // not translated
        _ => "dialog floating",                    // not translated
    };
    view! {
        <Modal labelled_by=id.clone() on_close class>
            <Head id title description/>
            <CloseButton on_close/>
            <div class="dialog-body">{children()}</div>
            {footer.map(|footer| view! { <footer class="dialog-foot">{footer()}</footer> })}
        </Modal>
    }
}

/// A question: no close button, and a text that is read out with the title. Put
/// `autofocus` on the choice that changes nothing.
#[component]
pub fn AlertDialog(
    #[prop(into)] title: Signal<String>,
    /// Escape or a press outside.
    #[prop(into)]
    on_close: Callback<()>,
    footer: Children,
    children: Children,
) -> impl IntoView {
    let id = format!("dialog-{}", unique());
    let body = format!("{id}-body");
    view! {
        <Modal
            labelled_by=id.clone() described_by=body.clone() alert=true on_close
            class="dialog floating dialog-small dialog-alert"
        >
            <Head id title/>
            <div class="dialog-body" id=body>{children()}</div>
            <footer class="dialog-foot">{footer()}</footer>
        </Modal>
    }
}

/// A dialog along the right edge, for longer forms and lists.
#[component]
pub fn Sheet(
    #[prop(into)] title: Signal<String>,
    #[prop(optional, into)] description: MaybeProp<String>,
    #[prop(into)] on_close: Callback<()>,
    #[prop(optional)] footer: Option<Children>,
    children: Children,
) -> impl IntoView {
    let id = format!("dialog-{}", unique());
    view! {
        <Modal labelled_by=id.clone() on_close class="sheet floating">
            <Head id title description/>
            <CloseButton on_close/>
            <div class="dialog-body">{children()}</div>
            {footer.map(|footer| view! { <footer class="dialog-foot">{footer()}</footer> })}
        </Modal>
    }
}

#[component]
fn Head(
    id: String,
    title: Signal<String>,
    #[prop(optional, into)] description: MaybeProp<String>,
) -> impl IntoView {
    view! {
        <header class="dialog-head">
            <h2 id=id>{title}</h2>
            {move || description.get().map(|text| view! { <p>{text}</p> })}
        </header>
    }
}

#[component]
fn CloseButton(on_close: Callback<()>) -> impl IntoView {
    view! {
        <span class="dialog-close">
            <IconButton icon=Icon::X label={common::CLOSE.get()} on:click=move |_| on_close.run(())/>
        </span>
    }
}

/// The bare modal behind [`Dialog`] and the palette.
#[component]
pub fn Modal(
    #[prop(into)] on_close: Callback<()>,
    /// Id of the element that names it.
    #[prop(optional, into)]
    labelled_by: Option<String>,
    /// Id of the element read out after its name.
    #[prop(optional, into)]
    described_by: Option<String>,
    /// Its name, when no element does.
    #[prop(optional)]
    label: Option<&'static str>,
    #[prop(optional)] alert: bool,
    class: &'static str,
    children: Children,
) -> impl IntoView {
    crate::phone::layer();
    let node = NodeRef::<html::Dialog>::new();
    let before = StoredValue::new_local(focused());
    Effect::new(move || {
        if let Some(dialog) = node.get().filter(|dialog| !dialog.open()) {
            let _ = dialog.show_modal();
            grow_from_press(&dialog);
        }
    });
    leave_on_cleanup(node);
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
            role=alert.then_some("alertdialog")
            aria-labelledby=labelled_by
            aria-describedby=described_by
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
