//! A pull request in the right panel: its state, text, checks and comments.

use super::act::{Act, Actions, Answer, Obstacle, Watch};
use super::checks::{self, Checks};
use super::comments::Comments;
use crate::app::use_app;
use crate::net::Connection;
use crate::panel::diff::Counts;
use crate::panel::{Latest, Load, workspace_changes};
use crate::thread::markdown::Markdown;
use crate::ui::{
    Button, Glyph, Icon, IconButton, Kind, PrMark, ScrollFade, Size, Skeleton, button_classes,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::{PrDetailGet, PrRefresh};
use rustycrew_proto::{Mergeable, PrDetail, PrState, ReviewDecision, ThreadId};
use std::time::Duration;

/// How often running checks are looked at: they end on their own time, and nothing tells
/// the server.
const CHECK_AGAIN: Duration = Duration::from_secs(30);

fn state_name(state: PrState) -> &'static str {
    match state {
        PrState::Draft => t!("Draft", "Brouillon"),
        PrState::Open => t!("Open", "Ouverte"),
        PrState::Merged => t!("Merged", "Fusionnée"),
        PrState::Closed => t!("Closed", "Fermée"),
        PrState::Unknown => common::UNKNOWN_STATE.get(),
    }
}

fn is_open(state: PrState) -> bool {
    matches!(state, PrState::Open | PrState::Draft)
}

/// Icon, class and words of the review. `None` when none is asked for.
fn review_of(detail: &PrDetail) -> Option<(Icon, &'static str, &'static str)> {
    match detail.review {
        ReviewDecision::Approved => Some((
            Icon::UserCheck,
            "review-approved",
            t!("Approved", "Approuvée"),
        )),
        ReviewDecision::ChangesRequested => Some((
            Icon::UserRoundX,
            "review-changes",
            t!("Changes requested", "Modifications demandées"),
        )),
        ReviewDecision::ReviewRequired => Some((
            Icon::UserRound,
            "review-awaited",
            t!("Awaiting review", "Relecture attendue"),
        )),
        ReviewDecision::None => (is_open(detail.pr.state) && !detail.reviewers.is_empty())
            .then_some((
                Icon::UserRound,
                "review-awaited",
                t!("Awaiting review", "Relecture attendue"),
            )),
    }
}

/// Asks for a pull request again and again: when the workspace changed, while checks run,
/// and when the user wants.
#[derive(Clone, Copy)]
struct Request {
    found: RwSignal<Load<Option<PrDetail>>>,
    asking: RwSignal<bool>,
    again: RwSignal<u32>,
}

fn follow(thread_id: ThreadId, number: u64) -> Request {
    let app = use_app();
    let request = Request {
        found: RwSignal::new(Load::Waiting),
        asking: RwSignal::new(false),
        again: RwSignal::new(0),
    };
    let revision = workspace_changes(app, &thread_id);
    let latest = Latest::new();
    Effect::new(move || {
        request.again.track();
        if revision.get() == 0 {
            return;
        }
        let ticket = latest.next();
        request.asking.set(true);
        // Its mark in the sidebar and in the tabs follows.
        let refresh = PrRefresh {
            thread_id: thread_id.clone(),
        };
        app.net.call_then(refresh, |_| {});
        let reply = app.net.call(PrDetailGet {
            thread_id: thread_id.clone(),
            number: Some(number),
        });
        spawn_local(async move {
            let reply = reply.await;
            if !latest.is(ticket) {
                return;
            }
            request.asking.set(false);
            // What is known stays on screen when it cannot be read again.
            let is_known = request
                .found
                .with_untracked(|found| matches!(found, Load::Ready(Some(_))));
            match reply {
                Err(error) if is_known => app.ui.toasts.error(error.message),
                reply => {
                    let reply = Load::from(reply);
                    request.found.maybe_update(|found| {
                        let is_new = *found != reply;
                        *found = reply;
                        is_new
                    });
                }
            }
        });
    });
    let is_checked = Memo::new(move |_| {
        request.found.with(|found| match found {
            Load::Ready(Some(detail)) => checks::is_running(&detail.checks),
            _ => false,
        })
    });
    let live = Memo::new(move |_| app.net.status.get() == Connection::Live);
    Effect::new(move || {
        if !(is_checked.get() && live.get()) {
            return;
        }
        let look = move || {
            if !document().hidden() {
                request.again.update(|times| *times += 1);
            }
        };
        if let Ok(timer) = set_interval_with_handle(look, CHECK_AGAIN) {
            on_cleanup(move || timer.clear());
        }
    });
    request
}

/// One pull request of the repository of a thread.
#[component]
pub fn PullRequestPanel(thread_id: ThreadId, number: u64) -> impl IntoView {
    let request = follow(thread_id.clone(), number);
    let act = Act::new(thread_id, number, request.again);
    let retry = move |_| request.again.update(|times| *times += 1);
    let detail = move || {
        request.found.with(|found| match found {
            Load::Ready(Some(detail)) => Some(detail.clone()),
            _ => None,
        })
    };
    // The scrolled box outlives what is in it, and keeps its place.
    let is_known = Memo::new(move |_| detail().is_some());
    let detail = Signal::derive(detail);
    move || {
        if is_known.get() {
            return view! {
                <ScrollFade class="request-scroll">
                    {move || detail.get().map(|detail| view! {
                        <Detail act detail asking=request.asking on_refresh=retry/>
                    })}
                    <Answer act detail/>
                </ScrollFade>
            }
            .into_any();
        }
        match request.found.get() {
            Load::Waiting | Load::Ready(Some(_)) => view! {
                <div class="request" aria-busy="true">
                    <span class="unseen" role="status">{t!("Loading the pull request", "Chargement de la pull request")}</span>
                    <Skeleton width="70%" height="1.25rem"/>
                    <Skeleton width="45%"/>
                    <Skeleton height="8rem"/>
                </div>
            }
            .into_any(),
            Load::Failed(error) => view! {
                <div class="empty">
                    <h2>{t!("The pull request could not be read", "Impossible de lire la pull request")}</h2>
                    <pre class="panel-failure">{error.message}</pre>
                    <Button on:click=retry>{common::TRY_AGAIN.get()}</Button>
                </div>
            }
            .into_any(),
            Load::Ready(None) => view! {
                <div class="empty">
                    <h2>{tf!("Pull request #{number} was not found", "Pull request #{number} introuvable")}</h2>
                    <p>{t!("It may have been deleted, or the gh tool of the server cannot see it.", "Elle a peut-être été supprimée, ou l’outil gh du serveur ne la voit pas.")}</p>
                    <Button on:click=retry>{common::TRY_AGAIN.get()}</Button>
                </div>
            }
            .into_any(),
        }
    }
}

#[component]
fn Detail(
    act: Act,
    detail: PrDetail,
    asking: RwSignal<bool>,
    #[prop(into)] on_refresh: Callback<web_sys::MouseEvent>,
) -> impl IntoView {
    let review = review_of(&detail);
    let conflicts = is_open(detail.pr.state) && detail.mergeable == Mergeable::Conflicting;
    let known = detail.clone();
    let PrDetail {
        pr,
        author,
        body,
        reviewers,
        labels,
        checks,
        comments,
        reviews_error,
        truncated,
        ..
    } = detail;
    view! {
            <article class="request">
                <header class="request-head">
                    <h2 dir="auto">{pr.title}" "<span>{format!("#{}", pr.number)}</span></h2>
                    <p class="request-line">
                        <span class="request-state">
                            <PrMark state=pr.state/>{state_name(pr.state)}
                        </span>
                        <span dir="auto">{author}</span>
                        <span class="request-refs">
                            <bdi class="truncate">{pr.base.clone()}</bdi>
                            <Glyph icon=Icon::ArrowLeft/>
                            <bdi class="truncate">{pr.head}</bdi>
                        </span>
                        <Counts additions=detail.additions deletions=detail.deletions/>
                    </p>
                    {conflicts.then(|| view! {
                        <p class="request-conflict">
                            <Glyph icon=Icon::TriangleAlert/>{tf!("Conflicts with {}", "En conflit avec {}", pr.base)}
                        </p>
                    })}
                    <div class="request-links">
                        <a
                            class=button_classes(Kind::Outline, Size::Xs)
                            href=pr.url.clone() target="_blank" rel="noopener noreferrer"
                        ><Glyph icon=Icon::ExternalLink/>{t!("Open in browser", "Ouvrir dans le navigateur")}</a>
                        <Actions act detail=known.clone()/>
                        <IconButton
                            icon=Icon::RefreshCw label={t!("Refresh", "Actualiser")} size=Size::Xs disabled=asking
                            on:click=move |event| on_refresh.run(event)
                        />
                    </div>
                    <Obstacle act detail=known/>
                </header>
                <Facts review reviewers labels/>
                <Watch act state=pr.state outside=detail.outside/>
                <section>
                    <h3>{t!("Description", "Description")}</h3>
                    {if body.trim().is_empty() {
                        view! { <p class="note"><em>{t!("No description provided.", "Aucune description.")}</em></p> }.into_any()
                    } else {
                        view! { <Markdown text=body streaming=false/> }.into_any()
                    }}
                    {truncated.then(|| view! {
                        <p class="note">{t!("Some of the text or of the comments was left out here. Open it in the browser to read the rest.", "Une partie du texte ou des commentaires n’est pas affichée ici. Ouvrez-la dans le navigateur pour lire la suite.")}</p>
                    })}
                </section>
                <section><h3>{t!("Checks", "Vérifications")}</h3><Checks checks/></section>
                <Comments comments reviews_error asking on_retry=on_refresh/>
            </article>
    }
}

#[component]
fn Facts(
    review: Option<(Icon, &'static str, &'static str)>,
    reviewers: Vec<String>,
    labels: Vec<String>,
) -> impl IntoView {
    let has_review = review.is_some() || !reviewers.is_empty();
    view! {
        <dl class="request-facts">
            {has_review.then(|| view! {
                <dt><Glyph icon=Icon::Users/>{t!("Reviewers", "Relecteurs")}</dt>
                <dd>
                    {review.map(|(icon, class, words)| view! {
                        <span class=class><Glyph icon/>{words}</span>
                    })}
                    {reviewers.into_iter().map(|name| view! { <span dir="auto">{name}</span> }).collect_view()}
                </dd>
            })}
            {(!labels.is_empty()).then(|| view! {
                <dt><Glyph icon=Icon::Tag/>{t!("Labels", "Étiquettes")}</dt>
                <dd>{labels.into_iter().map(|name| view! {
                    <span class="badge badge-outline" dir="auto">{name}</span>
                }).collect_view()}</dd>
            })}
        </dl>
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use rustycrew_proto::{CheckState, PullRequest};

    pub fn detail(state: PrState, review: ReviewDecision, reviewers: &[&str]) -> PrDetail {
        PrDetail {
            pr: PullRequest {
                number: 1,
                url: String::new(),
                title: String::new(),
                state,
                checks: CheckState::None,
                base: "main".into(),
                head: "x".into(),
            },
            author: String::new(),
            body: String::new(),
            mergeable: Mergeable::Unknown,
            review,
            reviewers: reviewers.iter().map(|name| (*name).to_owned()).collect(),
            labels: Vec::new(),
            checks: Vec::new(),
            comments: Vec::new(),
            reviews_error: None,
            files: 0,
            additions: 0,
            deletions: 0,
            truncated: false,
            head_sha: String::new(),
            merge_methods: Vec::new(),
            own: false,
            outside: false,
            from_fork: false,
        }
    }

    #[test]
    fn a_review_is_awaited_from_those_who_were_asked() {
        let words = |state, review, reviewers: &[&str]| {
            review_of(&detail(state, review, reviewers)).map(|(.., words)| words)
        };
        let none = ReviewDecision::None;
        assert_eq!(words(PrState::Open, none, &[]), None);
        assert_eq!(
            words(PrState::Open, none, &["ada"]),
            Some("Awaiting review")
        );
        assert_eq!(words(PrState::Merged, none, &["ada"]), None);
        assert_eq!(
            words(PrState::Merged, ReviewDecision::Approved, &[]),
            Some("Approved")
        );
    }
}
