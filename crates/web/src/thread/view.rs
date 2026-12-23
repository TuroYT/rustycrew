//! The screen of one thread. Styles: `styles/thread.css`.

use crate::app::use_app;
use crate::layout::{PanelToggles, TopBar};
use crate::state::thread::Phase;
use crate::thread_actions;
use crate::ui::{Button, Glyph, Icon, MenuButton};
use leptos::prelude::*;
use rustycrew_proto::ThreadId;

/// Header, timeline, pending requests, queue and composer.
#[component]
pub fn ThreadView(
    /// A new instance is mounted for each thread.
    thread_id: ThreadId,
) -> impl IntoView {
    let app = use_app();
    let state = StoredValue::new(app.open.open(&thread_id));
    let thread = Memo::new(move |_| app.shell.thread(&thread_id));
    let phase = RwSignal::from(state.with_value(|state| state.phase.clone()));
    let title = move || thread.with(|t| t.as_ref().map(|t| t.title.clone()).unwrap_or_default());
    let subtitle = Signal::derive(move || {
        let thread = thread.get()?;
        let project = app.shell.project(&thread.project_id)?.name;
        Some(match thread.workspace.branch {
            Some(branch) => format!("{project}, {branch}"),
            None => project,
        })
    });
    let entries = move || {
        thread
            .get_untracked()
            .map(|thread| thread_actions::menu(app, &thread))
            .unwrap_or_default()
    };
    view! {
        <TopBar title=Signal::derive(title) subtitle>
            <MenuButton label="Thread actions" entries><Glyph icon=Icon::More/></MenuButton>
            <PanelToggles/>
        </TopBar>
        <div class="conversation">
            {move || match phase.get() {
                Phase::Loading => ().into_any(),
                Phase::Failed(error) => view! {
                    <div class="empty">
                        <p>{error.message}</p>
                        <Button on:click=move |_| state.with_value(|s| app.open.retry(s))>"Try again"</Button>
                    </div>
                }.into_any(),
                Phase::Ready => view! {
                    <super::timeline::Timeline state=state.get_value()/>
                    <super::request::Requests state=state.get_value()/>
                    <super::queue::Queue state=state.get_value()/>
                }.into_any(),
            }}
        </div>
        <crate::composer::Composer state=state.get_value()/>
    }
}
