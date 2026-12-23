//! Short messages in a corner, with an optional action such as "Undo".

use super::button::{Button, IconButton, Kind};
use super::icon::{Glyph, Icon};
use crate::app::use_app;
use leptos::html;
use leptos::prelude::*;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Error,
}

#[derive(Clone, Debug)]
pub struct Toast {
    id: u64,
    tone: Tone,
    message: String,
    action: Option<(String, Callback<()>)>,
    /// `None` stays until dismissed.
    lasts: Option<Duration>,
}

/// The oldest ones make room beyond this.
const MOST: usize = 4;
const SHORT: Duration = Duration::from_secs(4);
/// Time to read an error, or to reach for "Undo".
const LONG: Duration = Duration::from_secs(9);

#[derive(Clone, Copy)]
pub struct Toasts(RwSignal<Vec<Toast>>);

/// Adds a toast. The same message twice shows once, as the newest.
fn push(list: &mut Vec<Toast>, toast: Toast) {
    list.retain(|known| known.message != toast.message);
    list.push(toast);
    let excess = list.len().saturating_sub(MOST);
    list.drain(..excess);
}

impl Toasts {
    pub fn new() -> Self {
        Self(RwSignal::new(Vec::new()))
    }

    fn add(
        &self,
        tone: Tone,
        message: String,
        action: Option<(String, Callback<()>)>,
        lasts: Option<Duration>,
    ) {
        let toast = Toast {
            id: super::unique(),
            tone,
            message,
            action,
            lasts,
        };
        self.0.update(|list| push(list, toast));
    }

    pub fn info(&self, message: impl Into<String>) {
        self.add(Tone::Info, message.into(), None, Some(SHORT));
    }

    /// Says what failed and what to do. `RpcError::message` is meant for this.
    pub fn error(&self, message: impl Into<String>) {
        self.add(Tone::Error, message.into(), None, Some(LONG));
    }

    pub fn with_action(
        &self,
        message: impl Into<String>,
        label: impl Into<String>,
        run: impl Fn() + Send + Sync + 'static,
    ) {
        let action = (label.into(), Callback::new(move |()| run()));
        self.add(Tone::Info, message.into(), Some(action), Some(LONG));
    }

    /// The server came back as another version than this page.
    pub fn updated(&self, version: &str) {
        let reload = Callback::new(|()| {
            let _ = location().reload();
        });
        self.add(
            Tone::Info,
            format!("The server now runs version {version}."),
            Some(("Reload the page".into(), reload)),
            None,
        );
    }

    fn dismiss(&self, id: u64) {
        self.0.update(|list| list.retain(|toast| toast.id != id));
    }
}

impl Default for Toasts {
    fn default() -> Self {
        Self::new()
    }
}

#[component]
pub fn ToastHost() -> impl IntoView {
    let toasts = use_app().ui.toasts;
    let host = NodeRef::<html::Div>::new();
    // Shown again for each message, to come out on top of a dialog opened meanwhile.
    Effect::new(move || {
        let empty = toasts.0.with(Vec::is_empty);
        if let Some(host) = host.get() {
            let _ = host.hide_popover();
            if !empty {
                let _ = host.show_popover();
            }
        }
    });
    view! {
        <div class="toasts" popover="manual" role="status" aria-live="polite" node_ref=host>
            <For each=move || toasts.0.get() key=|toast| toast.id let:toast>
                <ToastRow toast/>
            </For>
        </div>
    }
}

#[component]
fn ToastRow(toast: Toast) -> impl IntoView {
    let toasts = use_app().ui.toasts;
    let id = toast.id;
    let held = RwSignal::new(false);
    // The countdown starts over once the pointer or the focus leaves.
    Effect::new(move || {
        if let Some(lasts) = toast.lasts.filter(|_| !held.get())
            && let Ok(timer) = set_timeout_with_handle(move || toasts.dismiss(id), lasts)
        {
            on_cleanup(move || timer.clear());
        }
    });
    let failed = toast.tone == Tone::Error;
    view! {
        <div
            class="toast"
            class:toast-error=failed
            role=failed.then_some("alert")
            on:pointerenter=move |_| held.set(true)
            on:pointerleave=move |_| held.set(false)
            on:focusin=move |_| held.set(true)
            on:focusout=move |_| held.set(false)
        >
            {failed.then(|| view! { <Glyph icon=Icon::Warning/> })}
            <p>{toast.message}</p>
            {toast.action.map(|(label, run)| view! {
                <Button kind=Kind::Secondary on:click=move |_| {
                    toasts.dismiss(id);
                    run.run(());
                }>{label}</Button>
            })}
            <IconButton icon=Icon::Close label="Dismiss" on:click=move |_| toasts.dismiss(id)/>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toast(id: u64, message: &str) -> Toast {
        Toast {
            id,
            tone: Tone::Info,
            message: message.into(),
            action: None,
            lasts: None,
        }
    }

    #[test]
    fn repeats_replace_and_the_oldest_leave() {
        let mut list = Vec::new();
        for (id, message) in (0..).zip(["a", "b", "a", "c", "d", "e"]) {
            push(&mut list, toast(id, message));
        }
        let ids: Vec<u64> = list.iter().map(|toast| toast.id).collect();
        assert_eq!(ids, [2, 3, 4, 5]);
    }
}
