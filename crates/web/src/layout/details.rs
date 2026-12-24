//! Where the thread details card floats: over the conversation where there is room for both,
//! else as a sheet of its own under the top bar.

use super::Frame;
use crate::router::Route;
use crate::thread::details::ThreadDetails;
use crate::ui::float::on_resize;
use crate::ui::{Icon, IconButton, Kind, Size};
use leptos::html;
use leptos::prelude::*;

/// The card, its margin, 32 px to the text, the margins of the text and a readable line.
const INLINE_WIDTH: f64 = 640.0 + 96.0 + 32.0 + 280.0 + 12.0;
const INLINE_HEIGHT: f64 = 160.0;

fn fits(width: f64, height: f64) -> bool {
    width >= INLINE_WIDTH && height >= INLINE_HEIGHT
}

#[component]
pub fn DetailsSlot() -> impl IntoView {
    let frame = expect_context::<Frame>();
    let app = frame.app;
    let canvas = NodeRef::<html::Div>::new();
    let inline = RwSignal::new(false);
    on_resize(canvas, move || {
        if let Some(canvas) = canvas.try_get_untracked().flatten() {
            let (width, height) = (canvas.offset_width(), canvas.offset_height());
            let now = fits(width.into(), height.into());
            if inline.get_untracked() != now {
                inline.set(now);
            }
        }
    });
    // In a narrow window it is opened for a moment, not kept.
    let popped = RwSignal::new(false);
    let thread = Memo::new(move |_| match app.router.workspace.get() {
        Route::Thread(id) => app.shell.thread(&id).map(|thread| thread.id),
        _ => None,
    });
    let shown = Memo::new(move |_| {
        if inline.get() {
            app.panels.details(true)
        } else {
            popped.get()
        }
    });
    Effect::new(move || {
        thread.track();
        inline.track();
        popped.set(false);
    });
    app.commands.on("details.toggle", move || {
        if inline.get_untracked() {
            let shown = shown.get_untracked();
            app.panels
                .update_current(|panel| panel.details = Some(!shown));
        } else {
            popped.update(|popped| *popped = !*popped);
        }
    });
    Effect::new(move || {
        let state = match (thread.with(Option::is_some) && shown.get(), inline.get()) {
            (false, _) => None,
            (true, true) => Some(Details::Beside),
            (true, false) => Some(Details::Over),
        };
        frame.details.set(state);
    });
    on_cleanup(move || {
        let _ = frame.details.try_set(None);
    });
    super::on_escape(
        move || popped.get() && !inline.get(),
        move || popped.set(false),
    );
    view! {
        <div class="details-canvas" node_ref=canvas aria-hidden="true"></div>
        {move || thread.get().filter(|_| shown.get()).map(|thread_id| view! {
            {(!inline.get()).then(|| view! {
                <div class="details-away" on:pointerdown=move |_| popped.set(false)></div>
            })}
            <div class="details-slot"><ThreadDetails thread_id/></div>
        })}
    }
}

/// The button of the card, for the bar of a conversation.
#[component]
pub fn DetailsToggle() -> impl IntoView {
    let frame = expect_context::<Frame>();
    view! {
        <IconButton
            icon=Icon::SquareMenu label="Toggle thread details" command="details.toggle"
            kind=Kind::GhostMuted size=Size::Xs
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
