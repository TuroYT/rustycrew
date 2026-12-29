//! The screen of one thread. Styles: `styles/thread.css`.

use super::chat::Chat;
use super::header::Header;
use super::markdown::files;
use super::timeline::Timeline;
use crate::app::use_app;
use crate::panel::workspace_changes;
use crate::router::Route;
use crate::state::thread::Phase;
use crate::ui::float::on_resize;
use crate::ui::{Button, Glyph, Icon};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::ThreadId;

/// The header, then the conversation, which scrolls under the message field.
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
    let foot = NodeRef::<html::Div>::new();
    let height = RwSignal::new(0);
    on_resize(foot, move || {
        if let Some(foot) = foot.try_get_untracked().flatten() {
            height.try_set(foot.offset_height());
        }
    });
    let revision = workspace_changes(app, &thread_id);
    Effect::new(move |before: Option<u64>| {
        let now = revision.get();
        if now != 0 && before.is_some() {
            files::look_again(app, &thread_id);
        }
        now
    });
    let start = move || app.router.href(Route::New { project: None });
    let content = move || {
        match phase.get() {
        Phase::Loading => view! { <Loading/> }.into_any(),
        Phase::Failed(error) => view! {
            <div class="empty-page lane" role="alert">
                <h2>{t!("Could not load this thread", "Impossible de charger ce fil")}</h2>
                <p>{error.message}</p>
                <Button on:click=move |_| app.open.retry(&chat.state())>{t!("Try again", "Réessayer")}</Button>
            </div>
        }
        .into_any(),
        Phase::Ready if gone.get() => view! {
            <div class="empty-page lane">
                <h2>{t!("This thread was deleted", "Ce fil a été supprimé")}</h2>
                <p>{t!("Pick another one, or start a new one.", "Choisissez-en un autre, ou commencez-en un nouveau.")}</p>
                <a class="button button-outline" href=start>{t!("New thread", "Nouveau fil")}</a>
            </div>
        }
        .into_any(),
        Phase::Ready => view! { <Timeline/> }.into_any(),
    }
    };
    let tone = Memo::new(move |_| {
        let project = chat
            .thread
            .with(|thread| thread.as_ref().map(|t| t.project_id.clone()))?;
        (!app.shell.is_scratch(&project)).then(|| crate::tone::of_project(&project))
    });
    let dropping = RwSignal::from(crate::composer::dropping());
    view! {
        <Header/>
        <div class="conversation" data-tone=tone style=move || format!("--foot-height: {}px", height.get())>
            {content}
            <div class="conversation-foot" node_ref=foot>
                <crate::composer::Composer state/>
            </div>
            <Show when=move || dropping.get()>
                <div class="conversation-drop" aria-hidden="true">
                    <span><Glyph icon=Icon::Paperclip/>{t!("Drop files to attach", "Déposez des fichiers pour les joindre")}</span>
                </div>
            </Show>
        </div>
    }
}

/// Appears after a moment only, so that a quick answer does not flash.
#[component]
fn Loading() -> impl IntoView {
    view! {
        <p class="timeline-loading lane" role="status">
            <Glyph icon=Icon::RefreshCw/>{t!("Loading messages...", "Chargement des messages...")}
        </p>
    }
}
