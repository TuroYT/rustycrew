//! What the agent waits for: approvals, questions and plans. Styles: `styles/thread.css`.

use crate::app::use_app;
use crate::state::thread::ThreadState;
use crate::ui::{Button, Kind};
use leptos::prelude::*;
use rustycrew_proto::rpc::RequestRespond;
use rustycrew_proto::{RequestAnswer, RequestBody};

/// Every open request of the thread, oldest first. The only place, with the thread
/// marks, that uses `--attention`.
#[component]
pub fn Requests(state: ThreadState) -> impl IntoView {
    let app = use_app();
    let requests = RwSignal::from(state.requests.clone());
    view! {
        <For each=move || requests.get() key=|request| request.id.clone() let:request>
            <section class="request">
                <p>{match &request.body {
                    RequestBody::Approval { title, .. } => title.clone(),
                    RequestBody::Questions { questions } => {
                        questions.iter().map(|q| q.text.as_str()).collect::<Vec<_>>().join(" ")
                    }
                    RequestBody::Plan { markdown } => markdown.clone(),
                }}</p>
                {matches!(request.body, RequestBody::Approval { .. }).then(|| {
                    let answer = move |answer: RequestAnswer| RequestRespond {
                        thread_id: request.thread_id.clone(),
                        request_id: request.id.clone(),
                        answer,
                    };
                    let allow = answer(RequestAnswer::Allow { session: false });
                    let deny = answer(RequestAnswer::Deny { feedback: None });
                    view! {
                        <Button kind=Kind::Primary on:click=move |_| app.run(allow.clone())>"Allow once"</Button>
                        <Button on:click=move |_| app.run(deny.clone())>"Deny"</Button>
                    }
                })}
            </section>
        </For>
    }
}
