//! Short messages in a corner, with what can be done about them.
//!
//! ```ignore
//! app.ui.toasts.show(Toast::error("Push failed").text(error.message).details(output));
//! let id = app.ui.toasts.show(Toast::loading("Creating the worktree"));
//! app.ui.toasts.replace(id, Toast::success("Worktree created"));
//! ```

use super::button::{Button, Kind, Size};
use super::float::{Align, Anchor, Side, place, viewport};
use super::icon::{Glyph, Icon};
use super::small::Spinner;
use crate::app::use_app;
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::ThreadId;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Success,
    Warning,
    Error,
    /// Something is under way. Stays until replaced or dismissed.
    Loading,
}

/// Not a `Callback`: the screen that shows a message is often gone before its button is pressed.
type Action = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct Toast {
    id: u64,
    /// Changes when another toast takes its place.
    version: u64,
    tone: Tone,
    title: String,
    text: Option<String>,
    details: Option<String>,
    actions: Vec<(String, Action)>,
    /// Only shown while this thread is open.
    thread: Option<ThreadId>,
    stays: bool,
}

impl Toast {
    fn new(tone: Tone, title: impl Into<String>) -> Self {
        let id = super::unique();
        Self {
            id,
            version: id,
            tone,
            title: title.into(),
            text: None,
            details: None,
            actions: Vec::new(),
            thread: None,
            stays: tone == Tone::Loading,
        }
    }
    pub fn info(title: impl Into<String>) -> Self {
        Self::new(Tone::Info, title)
    }
    pub fn success(title: impl Into<String>) -> Self {
        Self::new(Tone::Success, title)
    }
    pub fn warning(title: impl Into<String>) -> Self {
        Self::new(Tone::Warning, title)
    }
    /// Says what failed. Why, and what to do about it, goes in [`Toast::text`].
    pub fn error(title: impl Into<String>) -> Self {
        Self::new(Tone::Error, title)
    }
    pub fn loading(title: impl Into<String>) -> Self {
        Self::new(Tone::Loading, title)
    }
    /// A quieter text under the title.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }
    /// What only some will want to read, such as the output of a command. Folded.
    pub fn details(mut self, details: impl Into<String>) -> Self {
        self.details = Some(details.into());
        self
    }
    /// A button. The toast goes away when it is pressed.
    pub fn action(
        mut self,
        label: impl Into<String>,
        run: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        self.actions.push((label.into(), Arc::new(run)));
        self
    }
    /// Shown only while this thread is on screen.
    pub fn of_thread(mut self, thread: ThreadId) -> Self {
        self.thread = Some(thread);
        self
    }
    /// Stays until dismissed.
    pub fn stay(mut self) -> Self {
        self.stays = true;
        self
    }

    /// Everything that "Copy error" copies.
    fn as_text(&self) -> String {
        let parts = [Some(&self.title), self.text.as_ref(), self.details.as_ref()];
        let parts: Vec<&str> = parts.into_iter().flatten().map(String::as_str).collect();
        parts.join("\n\n")
    }
}

/// The oldest ones make room beyond this.
const MOST: usize = 6;
/// How many show under the newest one when the stack is closed.
const PEEK: usize = 2;
const LASTS: Duration = Duration::from_secs(5);
/// Errors longer than this are cut until asked for.
const LONG_ERROR: usize = 180;
/// Between two toasts once spread out, in pixels.
const GAP: f64 = 12.0;

/// The toast shown next to the button that was pressed.
#[derive(Clone, PartialEq)]
struct Anchored {
    text: String,
    anchor: Anchor,
}

/// Newest first.
#[derive(Clone, Copy)]
pub struct Toasts {
    list: RwSignal<Vec<Toast>>,
    anchored: RwSignal<Option<Anchored>>,
}

/// Adds a toast. The same message twice shows once, as the newest.
fn push(list: &mut Vec<Toast>, toast: Toast) {
    list.retain(|known| known.title != toast.title || known.text != toast.text);
    list.insert(0, toast);
    list.truncate(MOST);
}

impl Toasts {
    pub fn new() -> Self {
        Self {
            list: RwSignal::new(Vec::new()),
            anchored: RwSignal::new(None),
        }
    }

    /// Shows a toast, and returns what [`Toasts::replace`] and [`Toasts::dismiss`] take.
    pub fn show(&self, toast: Toast) -> u64 {
        let id = toast.id;
        self.list.update(|list| push(list, toast));
        id
    }

    /// Puts another toast in the place of one, for instance once what it announced is
    /// done. Shows it as a new one if the first was dismissed.
    pub fn replace(&self, id: u64, toast: Toast) {
        self.list
            .update(|list| match list.iter_mut().find(|known| known.id == id) {
                Some(known) => *known = Toast { id, ..toast },
                None => push(list, toast),
            });
    }

    pub fn dismiss(&self, id: u64) {
        self.list.update(|list| list.retain(|toast| toast.id != id));
    }

    pub fn info(&self, message: impl Into<String>) {
        self.show(Toast::info(message));
    }

    pub fn success(&self, message: impl Into<String>) {
        self.show(Toast::success(message));
    }

    /// Says what failed and what to do. `RpcError::message` is meant for this.
    pub fn error(&self, message: impl Into<String>) {
        self.show(Toast::error(message));
    }

    pub fn with_action(
        &self,
        message: impl Into<String>,
        label: impl Into<String>,
        run: impl Fn() + Send + Sync + 'static,
    ) {
        self.show(Toast::info(message).action(label, run));
    }

    /// A word next to the element that has the focus, such as "Copied".
    pub fn at_focus(&self, text: impl Into<String>) {
        let text = text.into();
        let focused = super::focused().filter(|element| element.tag_name() != "BODY");
        match focused {
            Some(element) => self.anchored.set(Some(Anchored {
                text,
                anchor: Anchor::of(&element),
            })),
            None => self.success(text),
        }
    }

    /// The server came back as another version than this page.
    pub fn updated(&self, version: &str) {
        let toast = Toast::info(t!(
            format!("The server now runs version {version}."),
            format!("Le serveur est passé à la version {version}.")
        ))
        .action(t!("Reload the page", "Recharger la page"), || {
            let _ = location().reload();
        })
        .stay();
        self.show(toast);
    }
}

impl Default for Toasts {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether someone can be reading: the timers of toasts wait otherwise.
fn awake() -> RwSignal<bool> {
    let now = || !document().hidden() && document().has_focus().unwrap_or(true);
    let awake = RwSignal::new(now());
    let look = move |_| {
        if awake.get_untracked() != now() {
            awake.set(now());
        }
    };
    window_event_listener(leptos::ev::focus, move |event| look(event.into()));
    window_event_listener(leptos::ev::blur, move |event| look(event.into()));
    window_event_listener(leptos::ev::visibilitychange, look);
    awake
}

#[component]
pub fn ToastHost() -> impl IntoView {
    let app = use_app();
    let toasts = app.ui.toasts;
    let host = NodeRef::<html::Div>::new();
    let awake = awake();
    let shown = Memo::new(move |_| {
        let open = app.router.thread();
        toasts.list.with(|list| {
            let visible = list
                .iter()
                .filter(|toast| toast.thread.is_none() || toast.thread == open);
            visible.map(|toast| toast.id).collect::<Vec<_>>()
        })
    });
    // Height of each toast, to spread them out.
    let heights = RwSignal::new(Vec::<(u64, f64)>::new());
    let height_of = move |id: u64| {
        heights.with(|heights| {
            let known = heights.iter().find(|(known, _)| *known == id);
            known.map_or(0.0, |(_, height)| *height)
        })
    };
    // Shown again for each message, to come out on top of a dialog opened meanwhile.
    Effect::new(move || {
        let ids = shown.get();
        heights.update(|heights| heights.retain(|(id, _)| ids.contains(id)));
        if let Some(host) = host.get() {
            let _ = host.hide_popover();
            if !ids.is_empty() {
                let _ = host.show_popover();
            }
        }
    });
    let position = move |id: u64| {
        shown.with(|shown| {
            let index = shown.iter().position(|other| *other == id).unwrap_or(0);
            let newer = shown[..index.min(shown.len())].iter();
            (index, newer.map(|id| height_of(*id) + GAP).sum::<f64>())
        })
    };
    view! {
        <div
            class="toasts" popover="manual" role="region" aria-label={t!("Notifications", "Notifications")} node_ref=host
            style:--stack-height=move || format!("{}px", shown.with(|s| s.first().map_or(0.0, |id| height_of(*id))))
        >
            <For each=move || shown.get() key=|id| *id let:id>
                {
                    let version = Memo::new(move |_| {
                        toasts.list.with(|list| list.iter().find(|t| t.id == id).map(|t| t.version))
                    });
                    let toast = move || {
                        version.get()?;
                        toasts.list.with_untracked(|list| list.iter().find(|t| t.id == id).cloned())
                    };
                    move || toast().map(|toast| view! {
                        <Card
                            toast awake
                            position=Signal::derive(move || position(id))
                            on_height=move |height| heights.update(|heights| {
                                heights.retain(|(known, _)| *known != id);
                                heights.push((id, height));
                            })
                        />
                    })
                }
            </For>
        </div>
        <AnchoredToast shown=toasts.anchored/>
    }
}

/// Whether a drag was far enough to throw a toast away: to the right or up.
fn thrown((x, y): (f64, f64)) -> bool {
    x > 60.0 || y < -40.0
}

#[component]
fn Card(
    toast: Toast,
    awake: RwSignal<bool>,
    /// How many are newer, and the room they take spread out.
    #[prop(into)]
    position: Signal<(usize, f64)>,
    #[prop(into)] on_height: Callback<f64>,
) -> impl IntoView {
    let app = use_app();
    let toasts = app.ui.toasts;
    let id = toast.id;
    let node = NodeRef::<html::Div>::new();
    let held = RwSignal::new(false);
    let whole = RwSignal::new(false);
    let unfolded = RwSignal::new(false);
    let copied = RwSignal::new(false);
    // The countdown starts over once the pointer or the focus leaves.
    if !toast.stays {
        Effect::new(move || {
            if !held.get()
                && awake.get()
                && let Ok(timer) = set_timeout_with_handle(move || toasts.dismiss(id), LASTS)
            {
                on_cleanup(move || timer.clear());
            }
        });
    }
    super::float::on_resize(node, move || {
        if let Some(Some(node)) = node.try_get_untracked() {
            on_height.try_run(node.offset_height().into());
        }
    });
    // Where a finger pressed, and how far it went.
    let drag = StoredValue::new(None::<(f64, f64)>);
    let moved = RwSignal::new((0.0, 0.0));
    let tone = toast.tone;
    let class = match tone {
        Tone::Info => "toast floating toast-info", // not translated
        Tone::Success => "toast floating toast-success", // not translated
        Tone::Warning => "toast floating toast-warning", // not translated
        Tone::Error => "toast floating toast-error", // not translated
        Tone::Loading => "toast floating toast-loading", // not translated
    };
    let icon = match tone {
        Tone::Info => Some(Icon::Info),
        Tone::Success => Some(Icon::CircleCheck),
        Tone::Warning => Some(Icon::TriangleAlert),
        Tone::Error => Some(Icon::CircleAlert),
        Tone::Loading => None,
    };
    let failed = tone == Tone::Error;
    // An error with one text only is that text, however long.
    let long = failed
        && toast.title.chars().count() + toast.text.as_ref().map_or(0, |t| t.chars().count())
            >= LONG_ERROR;
    let everything = toast.as_text();
    let copy = move |_| {
        let text = everything.clone();
        leptos::task::spawn_local(async move {
            if super::write_clipboard(&text).await {
                copied.try_set(true);
            }
        });
    };
    let has_details = toast.details.is_some();
    let buried = move || position.get().0 > PEEK;
    let actions = toast.actions;
    view! {
        <div
            class=class
            class:buried=buried
            role=if failed { "alert" } else { "status" }
            tabindex="-1" data-takes-escape=""
            node_ref=node
            style:--index=move || position.get().0.to_string()
            style:--offset=move || format!("{}px", position.get().1)
            style:--drag=move || format!("{}px", moved.get().0)
            on:pointerenter=move |_| held.set(true)
            on:pointerleave=move |_| held.set(false)
            on:focusin=move |_| held.set(true)
            on:focusout=move |_| {
                held.try_set(false);
            }
            on:keydown=move |event| {
                if event.key() == "Escape" {
                    event.stop_propagation();
                    toasts.dismiss(id);
                }
            }
            on:pointerdown=move |event| {
                if event.pointer_type() != "mouse" {
                    drag.set_value(Some((event.client_x().into(), event.client_y().into())));
                }
            }
            on:pointermove=move |event| {
                if let Some((x, y)) = drag.get_value() {
                    let (dx, dy) = (f64::from(event.client_x()) - x, f64::from(event.client_y()) - y);
                    moved.set((dx.max(0.0), dy.min(0.0)));
                }
            }
            on:pointerup=move |_| {
                drag.set_value(None);
                if thrown(moved.get_untracked()) {
                    toasts.dismiss(id);
                } else {
                    moved.set((0.0, 0.0));
                }
            }
            on:pointercancel=move |_| {
                drag.set_value(None);
                moved.set((0.0, 0.0));
            }
        >
            {match icon {
                Some(icon) => view! { <Glyph icon/> }.into_any(),
                None => view! { <Spinner/> }.into_any(),
            }}
            <div class="toast-text">
                <b class:clamped=move || long && !whole.get()>{toast.title}</b>
                {toast.text.map(|text| view! {
                    <p class:clamped=move || long && !whole.get()>{text}</p>
                })}
                {toast.details.map(|details| view! {
                    <Show when=move || unfolded.get()><pre>{details.clone()}</pre></Show>
                })}
            </div>
            {(long || failed || has_details || !actions.is_empty()).then(|| view! {
                <div class="toast-actions">
                    {actions.into_iter().map(|(label, run)| view! {
                        <Button kind=Kind::Outline size=Size::Xs on:click=move |_| {
                            toasts.dismiss(id);
                            run();
                        }>{label}</Button>
                    }).collect_view()}
                    {long.then(|| view! {
                        <Button kind=Kind::Ghost size=Size::Xs on:click=move |_| whole.update(|w| *w = !*w)>
                            {move || if whole.get() { t!("Show less", "Voir moins") } else { t!("Show more", "Voir plus") }}
                        </Button>
                    })}
                    {has_details.then(|| view! {
                        <Button kind=Kind::Ghost size=Size::Xs on:click=move |_| unfolded.update(|u| *u = !*u)>
                            {move || if unfolded.get() { t!("Hide details", "Masquer les détails") } else { t!("Show details", "Voir les détails") }}
                        </Button>
                    })}
                    {failed.then(|| view! {
                        <Button kind=Kind::Ghost size=Size::Xs on:click=copy>
                            {move || if copied.get() { t!("Copied error", "Erreur copiée") } else { t!("Copy error", "Copier l’erreur") }}
                        </Button>
                    })}
                </div>
            })}
            <button
                type="button" class="toast-close" aria-label={t!("Dismiss notification", "Fermer le message")}
                on:click=move |_| toasts.dismiss(id)
            >
                <Glyph icon=Icon::X/>
            </button>
        </div>
    }
}

/// How long "Copied" stays.
const ANCHORED_LASTS: Duration = Duration::from_millis(1600);

#[component]
fn AnchoredToast(shown: RwSignal<Option<Anchored>>) -> impl IntoView {
    let node = NodeRef::<html::Div>::new();
    Effect::new(move || {
        let Some(toast) = shown.get() else { return };
        let Some(node) = node.get() else { return };
        let _ = node.hide_popover();
        let _ = node.show_popover();
        let size = (node.offset_width().into(), node.offset_height().into());
        place(toast.anchor, size, viewport(), Side::Above, Align::Center).apply(&node);
        if let Ok(timer) = set_timeout_with_handle(move || shown.set(None), ANCHORED_LASTS) {
            on_cleanup(move || timer.clear());
        }
    });
    view! {
        <Show when=move || shown.with(Option::is_some)>
            <div class="anchored-toast floating" popover="manual" role="status" node_ref=node>
                {move || shown.get().map(|toast| toast.text)}
            </div>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_replace_and_the_oldest_leave() {
        let mut list = Vec::new();
        for title in ["a", "b", "a", "c", "d", "e", "f", "g"] {
            push(&mut list, Toast::info(title));
        }
        let titles: Vec<&str> = list.iter().map(|toast| toast.title.as_str()).collect();
        assert_eq!(titles, ["g", "f", "e", "d", "c", "a"]);
        push(&mut list, Toast::info("g").text("another text"));
        assert_eq!(list.len(), MOST);
        assert_eq!(list[1].title, "g");
    }

    #[test]
    fn the_copied_error_has_every_part_once() {
        assert_eq!(Toast::error("Failed").as_text(), "Failed");
        let whole = Toast::error("Failed").text("é").details("exit 1");
        assert_eq!(whole.as_text(), "Failed\n\né\n\nexit 1");
    }

    #[test]
    fn a_toast_is_thrown_right_or_up() {
        assert!(!thrown((0.0, 0.0)));
        assert!(!thrown((60.0, -40.0)));
        assert!(thrown((61.0, 0.0)));
        assert!(thrown((0.0, -41.0)));
    }
}
