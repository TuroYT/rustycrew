//! The screen of one thread. Styles: `styles/thread.css`.

use super::chat::Chat;
use super::header::Header;
use super::queue::Queue;
use super::request::Requests;
use super::timeline::Timeline;
use crate::app::use_app;
use crate::state::thread::Phase;
use crate::ui::Button;
use leptos::prelude::*;
use rustycrew_proto::ThreadId;

/// Header, timeline, pending requests, queue and composer.
#[component]
pub fn ThreadView(
    /// A new instance is mounted for each thread.
    thread_id: ThreadId,
) -> impl IntoView {
    let app = use_app();
    let state = app.open.open(&thread_id);
    let phase = RwSignal::from(state.phase.clone());
    let chat = Chat::provide(state.clone());
    // Deleted from another place while it is open here.
    let gone = Memo::new(move |_| chat.thread.with(Option::is_none));
    view! {
        <Header/>
        {move || match phase.get() {
            Phase::Loading => view! {
                <div class="conversation"><Loading/></div>
            }.into_any(),
            Phase::Failed(error) => view! {
                <div class="conversation">
                    <div class="empty">
                        <p>{error.message}</p>
                        <Button on:click=move |_| app.open.retry(&chat.state())>"Try again"</Button>
                    </div>
                </div>
            }.into_any(),
            Phase::Ready if gone.get() => view! {
                <div class="conversation">
                    <div class="empty">
                        <p>"This thread was deleted."</p>
                        <a class="button" href="/">"Start a new thread"</a>
                    </div>
                </div>
            }.into_any(),
            Phase::Ready => view! {
                <div class="conversation">
                    <Timeline/>
                    <div class="dock lane"><Requests/><Queue/></div>
                </div>
            }.into_any(),
        }}
        <crate::composer::Composer state/>
    }
}

/// Appears after a moment only, so that a quick answer does not flash.
#[component]
fn Loading() -> impl IntoView {
    view! { <p class="timeline-empty loading lane" role="status">"Loading the conversation"</p> }
}
