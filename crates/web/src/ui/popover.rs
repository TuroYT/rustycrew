//! Small panels next to what opened them: on a press, or on hover.

use super::float::{Align, Anchor, Side, float};
use super::refocus;
use leptos::children::ViewFn;
use leptos::html;
use leptos::prelude::*;
use std::time::Duration;
use wasm_bindgen::JsCast;

/// A button that opens a panel. A press outside or Escape closes it, and so does the
/// callback handed to `content`.
#[component]
pub fn Popover(
    /// Names the button and the panel.
    #[prop(into)]
    label: Signal<String>,
    /// Classes of the button, from `button_classes`.
    #[prop(into)]
    class: String,
    /// What the panel shows. Call the argument to close it.
    content: impl Fn(Callback<()>) -> AnyView + Send + Sync + 'static,
    #[prop(optional)] side: Side,
    #[prop(optional)] align: Align,
    #[prop(optional, into)] disabled: Signal<bool>,
    /// What the button shows.
    children: Children,
) -> impl IntoView {
    let button = NodeRef::<html::Button>::new();
    let open = RwSignal::new(None::<Anchor>);
    let content = StoredValue::new(content);
    let dismiss = Callback::new(move |()| open.set(None));
    let close = Callback::new(move |()| {
        open.set(None);
        refocus(button.get_untracked().as_deref());
    });
    view! {
        <button
            type="button"
            class=class
            node_ref=button
            disabled=disabled
            aria-label=label
            aria-haspopup="dialog"
            aria-expanded=move || if open.get().is_some() { "true" } else { "false" }
            on:click=move |_| {
                let anchor = button.get_untracked().map(|button| Anchor::of(&button));
                open.update(|open| *open = if open.is_some() { None } else { anchor });
            }
        >
            {children()}
        </button>
        {move || open.get().map(|anchor| {
            let opener = button.get_untracked().map(|button| button.unchecked_into());
            view! {
                <Panel anchor place=(side, align) opener label on_dismiss=dismiss on_escape=close>
                    {content.with_value(|content| content(close))}
                </Panel>
            }
        })}
    }
}

#[component]
fn Panel(
    anchor: Anchor,
    place: (Side, Align),
    opener: Option<web_sys::Element>,
    label: Signal<String>,
    on_dismiss: Callback<()>,
    on_escape: Callback<()>,
    children: Children,
) -> impl IntoView {
    let layer = NodeRef::<html::Div>::new();
    float(layer, anchor, place, opener, on_dismiss);
    Effect::new(move || {
        if let Some(layer) = layer.get() {
            let first = layer.query_selector("[autofocus]").ok().flatten();
            let target = first.and_then(|first| first.dyn_into().ok());
            refocus(target.as_ref().or(Some(&layer)));
        }
    });
    view! {
        <div
            class="layer popover dropdown-glass"
            popover="manual"
            role="dialog"
            tabindex="-1"
            aria-label=label
            data-layer="popover"
            node_ref=layer
            on:keydown=move |event| {
                event.stop_propagation();
                if event.key() == "Escape" {
                    event.prevent_default();
                    on_escape.run(());
                }
            }
        >
            {children()}
        </div>
    }
}

const OPEN_AFTER: Duration = Duration::from_millis(300);
const CLOSE_AFTER: Duration = Duration::from_millis(150);

/// Shows more about `children` while the pointer rests on them. Nothing in it can be
/// the only way to something: fingers and keyboards do not hover.
#[component]
pub fn HoverCard(
    #[prop(into)] content: ViewFn,
    #[prop(optional)] side: Side,
    #[prop(optional)] align: Align,
    children: Children,
) -> impl IntoView {
    let trigger = NodeRef::<html::Span>::new();
    let open = RwSignal::new(None::<Anchor>);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let cancel = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    };
    let after = move |delay: Duration, f: Box<dyn Fn()>| {
        cancel();
        timer.set_value(set_timeout_with_handle(f, delay).ok());
    };
    on_cleanup(cancel);
    let show = move || {
        if open.try_get_untracked() == Some(None) {
            // The trigger has no box of its own.
            let inner = trigger
                .try_get_untracked()
                .flatten()
                .and_then(|trigger| trigger.first_element_child());
            open.set(inner.map(|inner| Anchor::of(&inner)));
        }
    };
    let hide = move || {
        open.try_set(None);
    };
    view! {
        <span
            node_ref=trigger
            style="display: contents"
            on:pointerover=move |event| {
                if event.pointer_type() == "mouse" {
                    after(OPEN_AFTER, Box::new(show));
                }
            }
            on:pointerout=move |_| after(CLOSE_AFTER, Box::new(hide))
            on:pointerdown=move |_| {
                cancel();
                hide();
            }
        >
            {children()}
        </span>
        {move || open.get().map(|anchor| {
            let content = content.clone();
            view! {
                <Card
                    anchor place=(side, align) on_dismiss=move |()| hide()
                    on:pointerenter=move |_| cancel()
                    on:pointerleave=move |_| after(CLOSE_AFTER, Box::new(hide))
                >
                    {content.run()}
                </Card>
            }
        })}
    }
}

#[component]
fn Card(
    anchor: Anchor,
    place: (Side, Align),
    #[prop(into)] on_dismiss: Callback<()>,
    children: Children,
) -> impl IntoView {
    let layer = NodeRef::<html::Div>::new();
    float(layer, anchor, place, None, on_dismiss);
    view! {
        <div class="layer popover dropdown-glass" popover="manual" node_ref=layer>{children()}</div>
    }
}
