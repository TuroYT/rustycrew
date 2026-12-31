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
    /// More classes for the panel, to give it another shape.
    #[prop(optional)]
    panel: &'static str,
    /// Says more about the button on hover.
    #[prop(optional, into)]
    tip: MaybeProp<String>,
    /// Set to true to open or close it from elsewhere, such as a shortcut.
    #[prop(optional)]
    opener: Option<RwSignal<bool>>,
    /// Called when the panel opens and closes.
    #[prop(optional, into)]
    on_toggle: Option<Callback<bool>>,
    /// What the button shows.
    children: Children,
) -> impl IntoView {
    let button = NodeRef::<html::Button>::new();
    let open = RwSignal::new(None::<Anchor>);
    let toggle = move || {
        if disabled.get_untracked() {
            return;
        }
        let anchor = button.get_untracked().map(|button| Anchor::of(&button));
        open.update(|open| *open = if open.is_some() { None } else { anchor });
    };
    if let Some(opener) = opener {
        Effect::new(move || {
            if opener.get() {
                opener.set(false);
                toggle();
            }
        });
    }
    if let Some(on_toggle) = on_toggle {
        let is_open = Memo::new(move |_| open.get().is_some());
        Effect::new(move |before: Option<bool>| {
            let now = is_open.get();
            if before.unwrap_or_default() != now {
                on_toggle.run(now);
            }
            now
        });
        on_cleanup(move || on_toggle.run(false));
    }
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
            data-tip=move || tip.get()
            on:click=move |_| toggle()
        >
            {children()}
        </button>
        {move || open.get().map(|anchor| {
            let opener = button.get_untracked().map(|button| button.unchecked_into());
            view! {
                <Panel anchor place=(side, align) class=panel opener label on_dismiss=dismiss on_escape=close>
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
    class: &'static str,
    opener: Option<web_sys::Element>,
    label: Signal<String>,
    on_dismiss: Callback<()>,
    on_escape: Callback<()>,
    children: Children,
) -> impl IntoView {
    crate::phone::layer();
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
            class=format!("layer popover floating {class}") // not translated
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
                // A control with its own tooltip speaks for itself.
                let on_control = event
                    .target()
                    .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
                    .is_some_and(|target| target.closest("[data-tip]").is_ok_and(|tip| tip.is_some()));
                if on_control {
                    after(CLOSE_AFTER, Box::new(hide));
                } else if event.pointer_type() == "mouse" {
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
        <div class="layer popover floating" popover="manual" node_ref=layer>{children()}</div>
    }
}
