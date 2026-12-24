//! A pull request in the right panel: its state, text, checks and comments.

use super::checks::{self, Checks};
use crate::app::use_app;
use crate::clock::Ago;
use crate::net::Connection;
use crate::panel::diff::Counts;
use crate::panel::{Latest, Load, workspace_changes};
use crate::prefs::storage;
use crate::thread::markdown::Markdown;
use crate::ui::{
    Button, Glyph, Icon, IconButton, Kind, PrMark, ScrollFade, Size, Skeleton, button_classes,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{PrDetailGet, PrRefresh};
use rustycrew_proto::{Mergeable, PrComment, PrDetail, PrState, ReviewDecision, ThreadId};
use std::time::Duration;

/// How often running checks are looked at: they end on their own time, and nothing tells
/// the server.
const CHECK_AGAIN: Duration = Duration::from_secs(30);

fn state_name(state: PrState) -> &'static str {
    match state {
        PrState::Draft => "Draft",
        PrState::Open => "Open",
        PrState::Merged => "Merged",
        PrState::Closed => "Closed",
    }
}

fn is_open(state: PrState) -> bool {
    matches!(state, PrState::Open | PrState::Draft)
}

/// Icon, class and words of the review. `None` when none is asked for.
fn review_of(detail: &PrDetail) -> Option<(Icon, &'static str, &'static str)> {
    match detail.review {
        ReviewDecision::Approved => Some((Icon::UserCheck, "review-approved", "Approved")),
        ReviewDecision::ChangesRequested => {
            Some((Icon::UserRoundX, "review-changes", "Changes requested"))
        }
        ReviewDecision::ReviewRequired => {
            Some((Icon::UserRound, "review-awaited", "Awaiting review"))
        }
        ReviewDecision::None => (is_open(detail.pr.state) && !detail.reviewers.is_empty())
            .then_some((Icon::UserRound, "review-awaited", "Awaiting review")),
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
    let request = follow(thread_id, number);
    let retry = move |_| request.again.update(|times| *times += 1);
    let detail = move || {
        request.found.with(|found| match found {
            Load::Ready(Some(detail)) => Some(detail.clone()),
            _ => None,
        })
    };
    // The scrolled box outlives what is in it, and keeps its place.
    let is_known = Memo::new(move |_| detail().is_some());
    move || {
        if is_known.get() {
            return view! {
                <ScrollFade class="request-scroll">
                    {move || detail().map(|detail| view! {
                        <Detail detail asking=request.asking on_refresh=retry/>
                    })}
                </ScrollFade>
            }
            .into_any();
        }
        match request.found.get() {
            Load::Waiting | Load::Ready(Some(_)) => view! {
                <div class="request" aria-busy="true">
                    <span class="unseen" role="status">"Loading the pull request"</span>
                    <Skeleton width="70%" height="1.25rem"/>
                    <Skeleton width="45%"/>
                    <Skeleton height="8rem"/>
                </div>
            }
            .into_any(),
            Load::Failed(error) => view! {
                <div class="empty">
                    <h2>"The pull request could not be read"</h2>
                    <pre class="panel-failure">{error.message}</pre>
                    <Button on:click=retry>"Try again"</Button>
                </div>
            }
            .into_any(),
            Load::Ready(None) => view! {
                <div class="empty">
                    <h2>{format!("Pull request #{number} was not found")}</h2>
                    <p>"It may have been deleted, or the gh tool of the server cannot see it."</p>
                    <Button on:click=retry>"Try again"</Button>
                </div>
            }
            .into_any(),
        }
    }
}

#[component]
fn Detail(
    detail: PrDetail,
    asking: RwSignal<bool>,
    #[prop(into)] on_refresh: Callback<web_sys::MouseEvent>,
) -> impl IntoView {
    let review = review_of(&detail);
    let conflicts = is_open(detail.pr.state) && detail.mergeable == Mergeable::Conflicting;
    let PrDetail {
        pr,
        author,
        body,
        reviewers,
        labels,
        checks,
        comments,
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
                            <Glyph icon=Icon::TriangleAlert/>{format!("Conflicts with {}", pr.base)}
                        </p>
                    })}
                    <div class="request-links">
                        <a
                            class=button_classes(Kind::Outline, Size::Xs)
                            href=pr.url.clone() target="_blank" rel="noopener noreferrer"
                        ><Glyph icon=Icon::ExternalLink/>"Open in browser"</a>
                        <IconButton
                            icon=Icon::RefreshCw label="Refresh" size=Size::Xs disabled=asking
                            on:click=move |event| on_refresh.run(event)
                        />
                    </div>
                </header>
                <Facts review reviewers labels/>
                <section>
                    <h3>"Description"</h3>
                    {if body.trim().is_empty() {
                        view! { <p class="note"><em>"No description provided."</em></p> }.into_any()
                    } else {
                        view! { <Markdown text=body streaming=false/> }.into_any()
                    }}
                    {truncated.then(|| view! {
                        <p class="note">"Some of the text was too long to show here. Open it in the browser to read the rest."</p>
                    })}
                </section>
                <section><h3>"Checks"</h3><Checks checks/></section>
                <Comments comments/>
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
                <dt><Glyph icon=Icon::Users/>"Reviewers"</dt>
                <dd>
                    {review.map(|(icon, class, words)| view! {
                        <span class=class><Glyph icon/>{words}</span>
                    })}
                    {reviewers.into_iter().map(|name| view! { <span dir="auto">{name}</span> }).collect_view()}
                </dd>
            })}
            {(!labels.is_empty()).then(|| view! {
                <dt><Glyph icon=Icon::Tag/>"Labels"</dt>
                <dd>{labels.into_iter().map(|name| view! {
                    <span class="badge badge-outline" dir="auto">{name}</span>
                }).collect_view()}</dd>
            })}
        </dl>
    }
}

fn ordered(mut comments: Vec<PrComment>, newest_first: bool) -> Vec<PrComment> {
    comments.sort_by_key(|comment| comment.created_at);
    if newest_first {
        comments.reverse();
    }
    comments
}

/// The order chosen for comments, kept by the browser.
const ORDER: &str = "rustycrew:pr-comments-newest-first";

#[component]
fn Comments(comments: Vec<PrComment>) -> impl IntoView {
    let total = comments.len();
    let newest_first = RwSignal::new(storage::get_json(ORDER).unwrap_or(true));
    let turn = move |_| {
        let newest = !newest_first.get_untracked();
        newest_first.set(newest);
        storage::set(ORDER, &newest);
    };
    let list = move || ordered(comments.clone(), newest_first.get());
    view! {
        <section>
            <header class="request-comments">
                <h3>{format!("Comments ({total})")}</h3>
                <Show when=move || { total > 1 }>
                    <Button kind=Kind::GhostMuted size=Size::Xs icon=Icon::ArrowUpDown on:click=turn>
                        {move || if newest_first.get() { "Newest first" } else { "Oldest first" }}
                    </Button>
                </Show>
            </header>
            {(total == 0).then(|| view! { <p class="note">"No comments yet."</p> })}
            {move || list().into_iter().map(|comment| view! {
                <article class="request-comment">
                    <header>
                        <strong dir="auto">{comment.author}</strong>
                        <Ago at=comment.created_at/>
                        {comment.url.map(|url| view! {
                            <a
                                href=url target="_blank" rel="noopener noreferrer"
                                aria-label="Open the comment in the browser"
                                data-tip="Open the comment in the browser"
                            ><Glyph icon=Icon::ExternalLink/></a>
                        })}
                    </header>
                    <Markdown text=comment.body streaming=false/>
                </article>
            }).collect_view()}
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{CheckState, PullRequest};

    fn detail(state: PrState, review: ReviewDecision, reviewers: &[&str]) -> PrDetail {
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
            files: 0,
            additions: 0,
            deletions: 0,
            truncated: false,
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

    #[test]
    fn comments_go_both_ways() {
        let comment = |at| PrComment {
            author: String::new(),
            body: String::new(),
            created_at: at,
            url: None,
        };
        let at = |newest| {
            let comments = ordered(vec![comment(2), comment(3), comment(1)], newest);
            comments.iter().map(|c| c.created_at).collect::<Vec<_>>()
        };
        assert_eq!(at(true), [3, 2, 1]);
        assert_eq!(at(false), [1, 2, 3]);
        assert!(ordered(Vec::new(), true).is_empty());
    }
}
