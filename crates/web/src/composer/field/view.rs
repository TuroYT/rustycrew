//! The field as it stands in the page.

use super::Field;
use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{Element, InputEvent};

/// Calls `f` after each change in what the node holds, and gives the observer to `keep`.
fn on_mutation(
    node: NodeRef<html::Div>,
    keep: impl Fn(web_sys::MutationObserver) + 'static,
    f: impl Fn() + 'static,
) {
    let changed = Closure::<dyn Fn()>::new(f);
    let observer = web_sys::MutationObserver::new(changed.as_ref().unchecked_ref()).ok();
    let options = web_sys::MutationObserverInit::new();
    options.set_child_list(true);
    options.set_character_data(true);
    options.set_subtree(true);
    // Both live as long as the observation.
    let kept = StoredValue::new_local((observer, changed));
    Effect::new(move || {
        if let Some(node) = node.get() {
            kept.with_value(|(observer, _)| {
                if let Some(observer) = observer {
                    let _ = observer.observe_with_options(&node, &options);
                    keep(observer.clone());
                }
            });
        }
    });
    on_cleanup(move || {
        kept.try_with_value(|(observer, _)| {
            if let Some(observer) = observer {
                observer.disconnect();
            }
        });
    });
}

/// The list that completes the word being typed, for screen readers: its id and the id of
/// the line the keys are on.
pub type Completion = Option<(String, String)>;

/// Shows a [`Field`]. Handlers put on it also hear what bubbles from the text.
#[component]
pub fn FieldView(
    field: Field,
    /// Nothing can be written for a moment. The focus stays.
    #[prop(into)]
    locked: Signal<bool>,
    /// Nothing can be written at all.
    #[prop(into)]
    disabled: Signal<bool>,
    #[prop(into)] placeholder: Signal<String>,
    #[prop(into)] label: Signal<String>,
    #[prop(into)] completion: Signal<Completion>,
    /// What a keyboard on the screen writes on its Enter key.
    #[prop(into)]
    enter: Signal<&'static str>,
) -> impl IntoView {
    Effect::new(move |_| {
        // The draft can be filled or emptied from outside.
        let text = field.text.get();
        if field.node.get().is_none() {
            return;
        }
        let shown = field.inner.with_value(|inner| inner.shown == text);
        if !shown {
            field.inner.update_value(|inner| inner.history.forget());
            field.set_typing(None);
            let end = text.len();
            field.show(text, end..end);
        } else {
            field.redraw();
        }
    });
    crate::ui::on_selection_change(move || {
        if field.focused.try_get_untracked() == Some(true) {
            field.follow_selection();
        }
    });
    on_mutation(
        field.node,
        move |observer| {
            field
                .inner
                .update_value(|inner| inner.observer = Some(observer));
        },
        move || field.notice(),
    );
    // Lines that wrap elsewhere move the caret, without a glide.
    crate::ui::float::on_resize(field.node, move || field.snap_caret());
    let on_copy = move |event: &web_sys::ClipboardEvent| {
        let (Some(text), Some(data)) = (field.selected(), event.clipboard_data()) else {
            return false;
        };
        let _ = data.set_data("text/plain", &text);
        event.prevent_default();
        true
    };
    view! {
        <div class="message-field">
            <div
                class="field-text" role="textbox" aria-multiline="true"
                aria-label=label
                aria-autocomplete="list" aria-haspopup="listbox"
                aria-expanded=move || if completion.with(Option::is_some) { "true" } else { "false" }
                aria-controls=move || completion.get().map(|(list, _)| list)
                aria-activedescendant=move || completion.get().map(|(_, line)| line)
                enterkeyhint=move || enter.get()
                contenteditable=move || if disabled.get() { "false" } else { "true" }
                aria-disabled=move || disabled.get().then_some("true")
                aria-placeholder=move || placeholder.get()
                autocapitalize="sentences" spellcheck="true"
                node_ref=field.node
                on:beforeinput=move |event| {
                    let event: InputEvent = event.unchecked_into();
                    field.before_input(&event, locked.get_untracked());
                }
                on:input=move |event| {
                    if event.target() == event.current_target() {
                        field.typed();
                    }
                }
                on:change=move |event| {
                    let list = event.target().and_then(|target| target.dyn_into::<Element>().ok());
                    if let Some(list) = list.filter(|_| !locked.get_untracked()) {
                        event.stop_propagation();
                        field.set_language(&list);
                    }
                }
                on:compositionstart=move |_| field.start_composition()
                on:compositionend=move |_| field.end_composition()
                on:copy=move |event| { on_copy(&event); }
                on:cut=move |event| {
                    if on_copy(&event) && !locked.get_untracked() {
                        field.pasted("");
                    }
                }
                on:scroll=move |_| field.snap_caret()
                on:focus=move |_| {
                    field.focused.set(true);
                    field.snap_caret();
                }
                on:blur=move |_| {
                    let _ = field.focused.try_set(false);
                    if !field.inner.is_disposed() {
                        // A composition ends with the focus, whether it was said or not.
                        field.inner.update_value(|inner| inner.composing = false);
                        field.leave_word();
                        field.move_caret();
                    }
                }
            ></div>
            <Show when=move || field.text.with(String::is_empty)>
                <div class="field-placeholder" aria-hidden="true">{move || placeholder.get()}</div>
            </Show>
            {field.caret_layer()}
        </div>
    }
}
