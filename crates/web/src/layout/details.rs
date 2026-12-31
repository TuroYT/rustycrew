//! Where the thread details card floats: over the conversation where there is room for both,
//! else as a sheet of its own under the top bar.

use super::Frame;
use crate::router::Route;
use crate::thread::details::ThreadDetails;
use crate::ui::float::on_resize;
use crate::ui::motion::{Edge, Slide};
use crate::ui::{Icon, IconButton, Kind};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;

/// The card, its margin, 32 px to the text, the margins of the text and a readable line.
const INLINE_WIDTH: f64 = 640.0 + 96.0 + 32.0 + 280.0 + 12.0;
const INLINE_HEIGHT: f64 = 160.0;

fn fits(width: f64, height: f64) -> bool {
    width >= INLINE_WIDTH && height >= INLINE_HEIGHT
}

/// Measures the room of the conversation, whatever the screen.
#[component]
pub fn DetailsCanvas() -> impl IntoView {
    let frame = expect_context::<Frame>();
    let canvas = NodeRef::<html::Div>::new();
    on_resize(canvas, move || {
        if let Some(canvas) = canvas.try_get_untracked().flatten() {
            let (width, height) = (canvas.offset_width(), canvas.offset_height());
            let now = fits(width.into(), height.into());
            if frame.details_fit.get_untracked() != now {
                frame.details_fit.set(now);
            }
        }
    });
    view! { <div class="details-canvas" node_ref=canvas aria-hidden="true"></div> }
}

/// The card of the thread on screen.
#[component]
pub fn DetailsSlot() -> impl IntoView {
    let app = expect_context::<Frame>().app;
    let thread = Memo::new(move |_| match app.router.workspace.get() {
        Route::Thread(id) => app.shell.thread(&id).map(|thread| thread.id),
        _ => None,
    });
    let kept = Signal::derive(move || app.panels.details(true));
    let keep = Callback::new(move |shown| {
        app.panels
            .update_current(|panel| panel.details = Some(shown));
    });
    move || {
        thread.get().map(|id| {
            view! { <Floating kept keep><ThreadDetails thread_id=id.clone()/></Floating> }
        })
    }
}

/// The card of a thread that has not started. Whether it shows is not kept.
#[component]
pub fn StartDetails(children: ChildrenFn) -> impl IntoView {
    let kept = expect_context::<Frame>().start_details;
    view! { <Floating kept keep=Callback::new(move |shown| kept.set(shown)) children/> }
}

#[component]
fn Floating(
    /// Whether the card shows where there is room for it.
    #[prop(into)]
    kept: Signal<bool>,
    keep: Callback<bool>,
    children: ChildrenFn,
) -> impl IntoView {
    let frame = expect_context::<Frame>();
    let inline = frame.details_fit;
    // In a narrow window it is opened for a moment, not kept.
    let popped = RwSignal::new(false);
    let shown = Memo::new(move |_| {
        if inline.get() {
            kept.get()
        } else {
            popped.get()
        }
    });
    Effect::new(move || {
        inline.track();
        popped.set(false);
    });
    frame.app.commands.on("details.toggle", move || {
        if inline.get_untracked() {
            keep.run(!shown.get_untracked());
        } else {
            popped.update(|popped| *popped = !*popped);
        }
    });
    let slide = Slide::new(shown.get_untracked(), ".details-slot", Edge::Right);
    Effect::new(move |before: Option<(bool, bool)>| {
        let now = (shown.get(), inline.get());
        // A window that gets narrow hides it at once.
        if let Some(before) = before
            && before.0 != now.0
        {
            slide.set(now.0, before.1 == now.1, super::BESIDE);
        }
        let state = match (shown.get(), inline.get()) {
            (false, _) => None,
            (true, true) => Some(Details::Beside),
            (true, false) => Some(Details::Over),
        };
        frame.details.set(state);
        now
    });
    on_cleanup(move || {
        let _ = frame.details.try_set(None);
    });
    super::on_escape(
        move || popped.get() && !inline.get(),
        move || popped.set(false),
    );
    view! {
        <Show when=move || slide.drawn.get()>
            <Show when=move || shown.get() && !inline.get()>
                <div class="details-away" on:pointerdown=move |_| popped.set(false)></div>
            </Show>
            <div
                class="details-slot" class:leaving=slide.leaving inert=slide.leaving
                class:lower=move || frame.app.ui.finding.get()
                class:over=move || !inline.get()
            >
                {children()}
            </div>
        </Show>
    }
}

/// The button of the card, for the bar of a conversation.
#[component]
pub fn DetailsToggle() -> impl IntoView {
    let frame = expect_context::<Frame>();
    view! {
        <IconButton
            icon=Icon::SquareMenu label={t!("Toggle thread details", "Afficher ou masquer les détails du fil")} command="details.toggle"
            kind=Kind::GhostMuted
            pressed=Signal::derive(move || frame.details.get().is_some())
            on:click=move |_| { frame.app.commands.run("details.toggle"); }
        />
    }
}

/// How the thread details card is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Details {
    /// The conversation makes room for it.
    Beside,
    /// It covers a part of the conversation for a moment.
    Over,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_stays_beside_the_text_only_with_room_for_a_line() {
        assert!(fits(1060.0, 160.0));
        assert!(!fits(1059.0, 800.0));
        assert!(!fits(1400.0, 159.0));
    }
}
