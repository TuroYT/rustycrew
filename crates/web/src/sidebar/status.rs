//! What a thread is doing, and its pull request, as small labels.

use crate::app::{App, use_app};
use crate::clock::{Elapsed, ago};
use crate::net::Connection;
use crate::panel::{self, Surface};
use crate::router::Route;
use crate::state::sidebar::{Label, settled_time};
use crate::ui::{Align, Glyph, HoverCard, Icon, Mark, MarkState, PrMark, Side};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::PrDetailGet;
use rustycrew_proto::{CheckState, CheckStatus, Millis, PrState, PullRequest, Thread, ThreadId};

fn mark(label: Label) -> MarkState {
    match label {
        Label::Approval | Label::Input => MarkState::Waiting,
        Label::SettingUp | Label::Working | Label::Waiting => MarkState::Working,
        Label::Limited => MarkState::Limited,
        Label::Failed => MarkState::Failed,
        Label::Woke => MarkState::Woke,
        Label::Done => MarkState::Done,
    }
}

fn tone(label: Label) -> &'static str {
    match label {
        Label::Approval | Label::Input => "status-label turn",
        Label::Limited => "status-label warning",
        Label::Woke => "status-label",
        Label::SettingUp | Label::Working | Label::Waiting => "status-label muted",
        Label::Failed => "status-label error",
        Label::Done => "status-label success",
    }
}

/// When what the label says began.
fn since(thread: &Thread) -> Millis {
    let started = thread.turn_started_at.or(thread.last_user_message_at);
    started.unwrap_or(thread.last_activity_at)
}

/// In words, what keeps the page from knowing what the threads do now.
fn lost(app: App) -> Memo<Option<&'static str>> {
    Memo::new(move |_| {
        app.net.status.with(|status| match status {
            Connection::Live
            | Connection::Unpaired
            | Connection::Incompatible(_)
            | Connection::Barred => None,
            Connection::Connecting => Some(t!("Connecting", "Connexion")),
            Connection::Offline => Some(t!("Offline", "Hors ligne")),
            Connection::Retrying | Connection::Waiting { .. } => {
                Some(t!("Reconnecting", "Reconnexion"))
            }
        })
    })
}

/// The gear of a thread. It rests while nobody can tell whether the thread still works.
#[component]
pub fn ThreadMark(#[prop(into)] thread: Signal<Thread>) -> impl IntoView {
    let lost = lost(use_app());
    let state = Memo::new(move |_| match thread.with(Label::of) {
        Some(label) if label.is_timed() && lost.with(Option::is_some) => MarkState::Rest,
        label => label.map(mark).unwrap_or_default(),
    });
    view! { <Mark state/> }
}

/// The label of a thread, or how long ago it was active.
#[component]
pub fn StatusLabel(#[prop(into)] thread: Signal<Thread>) -> impl IntoView {
    let app = use_app();
    let label = Memo::new(move |_| thread.with(Label::of));
    let lost = lost(app);
    let start = Memo::new(move |_| thread.with(since));
    let at = Memo::new(move |_| {
        thread.with(|t| {
            if t.settled_at.is_some() {
                settled_time(t)
            } else {
                t.last_activity_at
            }
        })
    });
    let time = Memo::new(move |_| ago(app.clock.now.get(), at.get()));
    move || match (label.get(), lost.get()) {
        (Some(label), Some(lost)) if label.is_timed() => view! {
            <span class="status-label muted">{lost}</span>
        }
        .into_any(),
        (Some(label), _) => view! {
            <span class=tone(label)>
                {label.text()}
                {label.is_timed().then(|| view! { <Elapsed start short=true/> })}
            </span>
        }
        .into_any(),
        (None, _) => view! { <span class="status-time tabular">{time}</span> }.into_any(),
    }
}

fn state_text(state: PrState) -> &'static str {
    match state {
        PrState::Draft => t!("Draft", "Brouillon"),
        PrState::Open => t!("Open", "Ouverte"),
        PrState::Merged => t!("Merged", "Fusionnée"),
        PrState::Closed => t!("Closed", "Fermée"),
        PrState::Unknown => t!("Unknown state", "État inconnu"),
    }
}

fn checks_text(checks: CheckState) -> Option<&'static str> {
    match checks {
        CheckState::None => None,
        CheckState::Pending => Some(t!("Checks are running", "Vérifications en cours")),
        CheckState::Passing => Some(t!("Checks passed", "Vérifications réussies")),
        CheckState::Failing => Some(t!("Some checks failed", "Des vérifications ont échoué")),
    }
}

/// State and number of a pull request. A press shows it beside the conversation.
#[component]
pub fn PrBadge(thread: ThreadId, #[prop(into)] pr: Signal<PullRequest>) -> impl IntoView {
    let app = use_app();
    let id = StoredValue::new(thread);
    let number = Memo::new(move |_| pr.with(|pr| pr.number));
    let state = Memo::new(move |_| pr.with(|pr| pr.state));
    let open = move |event: web_sys::MouseEvent| {
        event.prevent_default();
        event.stop_propagation();
        app.router.go(Route::Thread(id.get_value()));
        panel::open(app, Surface::PullRequest(number.get_untracked()));
    };
    let card = move || view! { <PrCard thread=id.get_value() pr/> };
    view! {
        <HoverCard content=card side=Side::Beside align=Align::Start>
            <button
                type="button" class="pr-badge tabular"
                aria-label=move || t!(
                    format!("Pull request {}, {}", number.get(), state_text(state.get())),
                    format!("Pull request {}, {}", number.get(), state_text(state.get()))
                )
                on:click=open
            >
                <PrMark state/>
                <span class="truncate">{number}</span>
            </button>
        </HoverCard>
    }
}

/// More about it, with its checks once the server has read them.
#[component]
fn PrCard(thread: ThreadId, pr: Signal<PullRequest>) -> impl IntoView {
    let app = use_app();
    let checks = RwSignal::new(Vec::new());
    let number = Some(pr.with_untracked(|pr| pr.number));
    let call = PrDetailGet {
        thread_id: thread,
        number,
    };
    app.net.call_then(call, move |reply| {
        // Without an answer the card still says what the thread knows.
        if let Ok(Some(detail)) = reply {
            checks.try_set(detail.checks);
        }
    });
    let summary = move || pr.with(|pr| checks_text(pr.checks));
    view! {
        <div class="pr-card">
            <p class="pr-card-head">
                {move || pr.with(|pr| format!("PR #{} - {}", pr.number, state_text(pr.state)))}
            </p>
            <p class="pr-card-title" dir="auto">{move || pr.with(|pr| pr.title.clone())}</p>
            {move || summary().map(|text| view! { <p class="muted">{text}</p> })}
            <ul class="pr-card-checks">
                {move || checks.get().into_iter().map(|check| {
                    let (icon, class) = match check.status {
                        CheckStatus::Passed => (Icon::Check, "success"),
                        CheckStatus::Failed => (Icon::X, "error"),
                        CheckStatus::Skipped | CheckStatus::Cancelled => (Icon::CircleSlash, "muted"),
                        CheckStatus::Queued | CheckStatus::Running => (Icon::CircleDashed, "warning"),
                        CheckStatus::Unknown => (Icon::CircleHelp, "muted"),
                    };
                    view! {
                        <li>
                            <span class=class><Glyph icon/></span>
                            <span class="truncate">{check.name}</span>
                        </li>
                    }
                }).collect_view()}
            </ul>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sidebar::tests::thread;

    #[test]
    fn only_what_waits_for_the_user_has_the_colour_of_their_turn() {
        for label in [Label::Approval, Label::Input] {
            assert_eq!(mark(label), MarkState::Waiting);
            assert!(tone(label).ends_with(" turn"));
        }
        for label in [
            Label::SettingUp,
            Label::Working,
            Label::Waiting,
            Label::Limited,
            Label::Failed,
            Label::Woke,
            Label::Done,
        ] {
            assert_ne!(mark(label), MarkState::Waiting, "{label:?}");
            assert!(!tone(label).ends_with(" turn"), "{label:?}");
        }
    }

    #[test]
    fn a_label_counts_from_the_start_of_the_turn() {
        let mut t = thread("a", "p");
        t.last_activity_at = 9;
        assert_eq!(since(&t), 9);
        t.last_user_message_at = Some(4);
        assert_eq!(since(&t), 4);
        t.turn_started_at = Some(5);
        assert_eq!(since(&t), 5);
    }
}
