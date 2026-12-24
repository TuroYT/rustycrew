//! The last commits of the branch.

use super::Repo;
use crate::clock::Ago;
use crate::panel::Latest;
use crate::panel::Surface;
use crate::ui::{Button, Kind};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::GitCommits;
use rustycrew_proto::{Commit, DiffScope};

const FIRST: u32 = 10;
const MORE: u32 = 100;

#[component]
pub fn Commits(repo: Repo) -> impl IntoView {
    let commits = RwSignal::new(Vec::<Commit>::new());
    let limit = RwSignal::new(FIRST);
    let latest = Latest::new();
    Effect::new(move || {
        repo.again.track();
        let limit = limit.get();
        if repo.revision.get() == 0 {
            return;
        }
        let ticket = latest.next();
        let reply = repo.app.net.call(GitCommits {
            thread_id: repo.thread(),
            limit,
        });
        spawn_local(async move {
            // A repository without commits has none to list, and its status says the rest.
            if let Ok(found) = reply.await
                && latest.is(ticket)
            {
                commits.set(found);
            }
        });
    });
    let may_have_more =
        move || limit.get() == FIRST && commits.with(|commits| commits.len() >= FIRST as usize);
    view! {
        <Show when=move || commits.with(|commits| !commits.is_empty())>
            <section class="git-section" aria-label="Last commits">
                <header class="git-head"><h3>"Last commits"</h3></header>
                <ul class="git-commits">
                    <For each=move || commits.get() key=|commit| commit.sha.clone() let:commit>
                        <Row repo commit/>
                    </For>
                </ul>
                <Show when=may_have_more>
                    <Button kind=Kind::Ghost on:click=move |_| limit.set(MORE)>"Show more"</Button>
                </Show>
            </section>
        </Show>
    }
}

#[component]
fn Row(repo: Repo, commit: Commit) -> impl IntoView {
    let sha = commit.sha.clone();
    let short: String = sha.chars().take(7).collect();
    let show = move |_| {
        let scope = DiffScope::Commit { sha: sha.clone() };
        crate::panel::open(
            repo.app,
            Surface::Diff {
                scope: Some(scope),
                path: None,
            },
        );
    };
    view! {
        <li>
            <button type="button" class="git-commit" on:click=show>
                <span class="git-commit-subject" dir="auto">{commit.subject}</span>
                <span class="git-commit-hint">
                    <span class="mono">{short}</span>" "{commit.author}" "<Ago at=commit.committed_at/>
                </span>
            </button>
        </li>
    }
}
