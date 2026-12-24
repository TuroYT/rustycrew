//! The pull request of the branch.

use super::{Action, Failure, Repo, Section};
use crate::panel::count;
use crate::panel::drafts::{self, Field};
use crate::ui::{Button, Glyph, Icon, IconButton, Kind, Switch};
use leptos::prelude::*;
use rustycrew_proto::rpc::{PrCreate, PrDraft, PrRefresh, PrText};
use rustycrew_proto::{CheckState, GitStatus, PrState, PullRequest};
use std::time::Duration;

/// How often running checks are looked at.
const CHECK_AGAIN: Duration = Duration::from_secs(30);

fn state_name(state: PrState) -> &'static str {
    match state {
        PrState::Draft => "Draft",
        PrState::Open => "Open",
        PrState::Merged => "Merged",
        PrState::Closed => "Closed",
    }
}

/// `None` when the repository checks nothing.
fn checks_name(checks: CheckState) -> Option<(&'static str, &'static str)> {
    match checks {
        CheckState::None => None,
        CheckState::Pending => Some(("Checks are running", "pr-pending")),
        CheckState::Passing => Some(("Checks passed", "pr-passing")),
        CheckState::Failing => Some(("Checks failed", "pr-failing")),
    }
}

/// Why no pull request can be opened.
fn obstacle(status: &GitStatus, base: Option<&str>) -> Option<String> {
    if !status.has_remote {
        return Some("Add a remote on GitHub to open a pull request.".into());
    }
    if !status.can_open_pr {
        return Some(
            "Pull requests need a GitHub repository and the gh tool, signed in on the server. Run gh auth login there."
                .into(),
        );
    }
    let Some(branch) = &status.branch else {
        return Some("Create a branch to open a pull request.".into());
    };
    (base == Some(branch.as_str()))
        .then(|| format!("Create a branch to open a pull request: this one is {branch}."))
}

#[component]
pub fn Request(repo: Repo) -> impl IntoView {
    let app = repo.app;
    let request = Memo::new(move |_| {
        repo.thread_id
            .with_value(|id| app.shell.thread(id))
            .and_then(|thread| thread.pull_request)
    });
    let base = Memo::new(move |_| {
        let project = repo.project_id.with_value(|id| app.shell.project(id));
        project.and_then(|project| project.default_branch)
    });
    follow(repo, request);
    let another = RwSignal::new(false);
    // The branch goes on after its request was merged or closed.
    let done = Memo::new(move |_| {
        request.with(|request| {
            let state = request.as_ref().map(|request| request.state);
            matches!(state, Some(PrState::Merged | PrState::Closed))
        })
    });
    let writing =
        Memo::new(move |_| request.with(Option::is_none) || (done.get() && another.get()));
    let full_access = Memo::new(move |_| app.shell.full_access());
    view! {
        <section class="git-section" aria-label="Pull request">
            <header class="git-head"><h3>"Pull request"</h3></header>
            {move || request.get().map(|request| view! { <Shown repo request/> })}
            <Show when=move || done.get() && !another.get() && full_access.get()>
                <div class="git-actions">
                    <Button on:click=move |_| another.set(true)>"Open another one"</Button>
                </div>
            </Show>
            <Show when=move || writing.get()>
                {move || match base.with(|base| repo.read(|status| obstacle(status, base.as_deref()))) {
                    Some(reason) => view! { <p class="git-none">{reason}</p> }.into_any(),
                    None if full_access.get() => view! { <Form repo another/> }.into_any(),
                    None => view! { <p class="git-none">"There is none for this branch."</p> }.into_any(),
                }}
            </Show>
            <Failure repo section=Section::Request/>
        </section>
    }
}

/// Asks again when the workspace changed, and regularly while checks run: they end on
/// their own time, and nothing tells the server.
fn follow(repo: Repo, request: Memo<Option<PullRequest>>) {
    let is_open = Memo::new(move |_| {
        request.with(|request| {
            let state = request.as_ref().map(|request| request.state);
            matches!(state, Some(PrState::Open | PrState::Draft))
        })
    });
    let is_checked = Memo::new(move |_| {
        request.with(|request| {
            let checks = request.as_ref().map(|request| request.checks);
            is_open.get() && checks == Some(CheckState::Pending)
        })
    });
    let ask = move || {
        let call = PrRefresh {
            thread_id: repo.thread(),
        };
        repo.app.net.call_then(call, |_| {});
    };
    Effect::new(move || {
        if is_open.get() && repo.revision.get() > 0 {
            ask();
        }
    });
    Effect::new(move || {
        if !is_checked.get() || repo.revision.get() == 0 {
            return;
        }
        if let Ok(timer) = set_interval_with_handle(ask, CHECK_AGAIN) {
            on_cleanup(move || timer.clear());
        }
    });
}

#[component]
fn Shown(repo: Repo, request: PullRequest) -> impl IntoView {
    let checks = checks_name(request.checks);
    let check = move |_| {
        let call = PrRefresh {
            thread_id: repo.thread(),
        };
        repo.run(Action::CheckRequest, call, |_| {});
    };
    view! {
        <div class="pr">
            <Glyph icon=Icon::GitPullRequestArrow/>
            <div class="pr-text">
                <a href=request.url.clone() target="_blank" rel="noopener noreferrer" dir="auto">
                    {request.title}" "<span class="pr-number">{format!("#{}", request.number)}</span>
                </a>
                <p>
                    {state_name(request.state)}", "
                    <span class="mono">{request.head}</span>" into "<span class="mono">{request.base}</span>
                </p>
                {checks.map(|(text, class)| view! { <p class=class>{text}</p> })}
            </div>
            <IconButton
                icon=Icon::RefreshCw label="Check again" disabled=repo.runs(Action::CheckRequest) on:click=check
            />
        </div>
    }
}

#[component]
fn Form(repo: Repo, another: RwSignal<bool>) -> impl IntoView {
    let thread = repo.thread();
    let title = RwSignal::new(drafts::text(&thread, &Field::PrTitle));
    let body = RwSignal::new(drafts::text(&thread, &Field::PrBody));
    let as_draft = RwSignal::new(false);
    let write = move |text: PrText| {
        let id = repo.thread();
        drafts::set_text(&id, Field::PrTitle, text.title.clone());
        drafts::set_text(&id, Field::PrBody, text.body.clone());
        title.try_set(text.title);
        body.try_set(text.body);
    };
    let written = move || PrText {
        title: title.try_get_untracked().unwrap_or_default(),
        body: body.try_get_untracked().unwrap_or_default(),
    };
    let busy = Signal::derive(move || repo.is_busy());
    let draft = move |_| {
        let call = PrDraft {
            thread_id: repo.thread(),
        };
        repo.run(Action::DraftRequest, call, move |text| {
            let before = written();
            write(text);
            if !(before.title.trim().is_empty() && before.body.trim().is_empty()) {
                let undo = move || write(before.clone());
                let toasts = repo.app.ui.toasts;
                toasts.with_action("Your text was replaced by the draft", "Undo", undo);
            }
        });
    };
    let open = move |_| {
        let call = PrCreate {
            thread_id: repo.thread(),
            text: written(),
            draft: as_draft.get_untracked(),
        };
        repo.run(Action::OpenRequest, call, move |request| {
            write(PrText::default());
            another.try_set(false);
            repo.app
                .ui
                .toasts
                .info(format!("Pull request #{} opened", request.number));
            repo.refresh();
        });
    };
    let nameless = Memo::new(move |_| title.with(|title| title.trim().is_empty()));
    let left_out = Memo::new(move |_| repo.read(|status| status.files.len()));
    view! {
        <div class="pr-form">
            <input
                type="text" class="input" aria-label="Title" placeholder="Title" dir="auto" autocomplete="off"
                prop:value=title
                on:input=move |event| write(PrText { title: event_target_value(&event), ..written() })
            />
            <textarea
                class="input" rows="6" aria-label="Description" placeholder="Description, in Markdown" dir="auto"
                prop:value=body
                on:input=move |event| write(PrText { body: event_target_value(&event), ..written() })
            ></textarea>
            <Switch label="Open as a draft" checked=as_draft on_change=move |on| as_draft.set(on)/>
            <Show when=move || { left_out.get() > 0 }>
                <p class="note">{move || format!("{} not committed will not be in it.", count(left_out.get(), "file"))}</p>
            </Show>
            <div class="git-actions">
                <Button kind=Kind::Ghost busy=repo.runs(Action::DraftRequest) disabled=busy on:click=draft>
                    "Draft text"
                </Button>
                <span class="git-actions-end">
                    <Button
                        kind=Kind::Primary busy=repo.runs(Action::OpenRequest)
                        disabled=Signal::derive(move || busy.get() || nameless.get())
                        on:click=open
                    >"Push and open"</Button>
                </span>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_prevents_a_request_is_said() {
        let mut status = GitStatus {
            branch: Some("main".into()),
            ..GitStatus::default()
        };
        let reason = |status: &GitStatus| obstacle(status, Some("main"));
        assert!(reason(&status).unwrap().contains("remote"));
        status.has_remote = true;
        assert!(reason(&status).unwrap().contains("gh auth login"));
        status.can_open_pr = true;
        assert!(reason(&status).unwrap().contains("this one is main"));
        status.branch = Some("feat/é".into());
        assert_eq!(reason(&status), None);
        status.branch = None;
        assert!(reason(&status).unwrap().contains("Create a branch"));
    }
}
