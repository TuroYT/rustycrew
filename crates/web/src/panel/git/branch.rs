//! The branch: which one, how far from its remote, and going to another.

use super::{Action, Failure, Repo, Section};
use crate::clock::ago;
use crate::panel::{Latest, count};
use crate::ui::{Button, Dialog, Icon, IconButton, Kind, Select, SelectOption, TextField};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{GitBranches, GitPull, GitPush, GitSwitch};
use rustycrew_proto::{Branch, GitStatus, Millis};

/// Branches to go to. Those of the remote that exist here are left out.
fn options(
    branches: &[Branch],
    current: Option<&str>,
    ago: impl Fn(Millis) -> String,
) -> Vec<SelectOption> {
    let here = |name: &str| branches.iter().any(|b| !b.remote && b.name == name);
    let mut options: Vec<SelectOption> = branches
        .iter()
        .filter(|branch| {
            let short = branch.name.split_once('/').map_or("", |(_, name)| name);
            !(branch.remote && here(short))
        })
        .map(|branch| {
            let is_current = current == Some(&branch.name) && !branch.remote;
            // Git refuses to have one branch checked out twice.
            let elsewhere = branch.checked_out_at.as_ref().filter(|_| !is_current);
            SelectOption {
                hint: match elsewhere {
                    Some(path) => format!("Checked out in {path}"),
                    None => ago(branch.committed_at),
                },
                group: if branch.remote { "Remote" } else { "Local" }.into(),
                disabled: elsewhere.is_some(),
                ..SelectOption::new(&*branch.name, &*branch.name)
            }
        })
        .collect();
    // Without a commit yet, a branch is not in the list.
    if let Some(name) = current.filter(|name| !here(name)) {
        options.insert(0, SelectOption::new(name, name));
    }
    // Options of a group must follow each other.
    options.sort_by_key(|option| option.group == "Remote");
    options
}

/// Where the branch stands compared to its remote one.
fn standing(status: &GitStatus) -> String {
    let commits = |n: u32| count(n as usize, "commit");
    match (&status.upstream, status.ahead, status.behind) {
        _ if !status.has_remote => "This repository has no remote.".into(),
        _ if status.branch.is_none() => {
            "No branch: new commits are easily lost. Create one to keep them.".into()
        }
        (None, ..) => "Never pushed.".into(),
        (Some(upstream), 0, 0) => format!("Up to date with {upstream}."),
        (Some(upstream), ahead, 0) => format!("{} to push to {upstream}.", commits(ahead)),
        (Some(upstream), 0, behind) => format!("{} to pull from {upstream}.", commits(behind)),
        (Some(upstream), ahead, behind) => {
            format!(
                "{} to push and {} to pull, with {upstream}.",
                commits(ahead),
                commits(behind)
            )
        }
    }
}

/// What is wrong with the name of a new branch, before git is asked.
fn wrong_name(name: &str) -> Option<&'static str> {
    let odd = |c: char| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c);
    if name.contains(odd) {
        return Some("Spaces and ~ ^ : ? * [ \\ are not allowed.");
    }
    let odd_place = name.starts_with(['-', '/'])
        || name.ends_with(['/', '.'])
        || name.contains("..")
        || name.contains("//");
    odd_place.then_some("Git does not accept this name.")
}

fn can_push(status: &GitStatus) -> bool {
    status.branch.is_some() && status.has_remote && (status.upstream.is_none() || status.ahead > 0)
}

#[component]
pub fn Head(repo: Repo) -> impl IntoView {
    let app = repo.app;
    let full_access = Memo::new(move |_| app.shell.full_access());
    let branches = RwSignal::new(Vec::<Branch>::new());
    follow_branches(repo, branches);
    let current = Memo::new(move |_| repo.read(|status| status.branch.clone()));
    let options = Signal::derive(move || {
        let now = app.clock.now.get();
        let current = current.get();
        branches.with(|branches| options(branches, current.as_deref(), |at| ago(now, at)))
    });
    let switch = move |branch: String| {
        if current.get_untracked().as_ref() != Some(&branch) {
            let call = GitSwitch {
                thread_id: repo.thread(),
                branch,
                create: false,
            };
            repo.run(Action::Switch, call, move |status| repo.put(status));
        }
    };
    let naming = RwSignal::new(false);
    let busy = Signal::derive(move || repo.is_busy());
    let pull = move |_| {
        let call = GitPull {
            thread_id: repo.thread(),
        };
        repo.run(Action::Pull, call, move |status| repo.put(status));
    };
    let push = move |_| {
        let call = GitPush {
            thread_id: repo.thread(),
        };
        repo.run(Action::Push, call, move |status| repo.put(status));
    };
    let has_upstream = Memo::new(move |_| repo.read(|status| status.upstream.is_some()));
    let pushable = Memo::new(move |_| repo.read(can_push));
    view! {
        <section class="git-section" aria-label="Branch">
            <div class="git-branch">
                <Show
                    when=move || full_access.get()
                    fallback=move || view! {
                        <span class="mono">{move || current.get().unwrap_or_else(|| "No branch".into())}</span>
                    }
                >
                    <Select
                        label="Branch" placeholder="No branch" icon=Icon::GitBranch options
                        value=Signal::derive(move || current.get().unwrap_or_default())
                        on_change=switch disabled=busy
                    />
                    <IconButton icon=Icon::Plus label="New branch" disabled=busy on:click=move |_| naming.set(true)/>
                </Show>
                <span class="git-refresh">
                    <IconButton icon=Icon::RefreshCw label="Refresh" on:click=move |_| repo.refresh()/>
                </span>
            </div>
            <p class="git-standing">{move || repo.read(standing)}</p>
            <Show when=move || full_access.get() && (has_upstream.get() || pushable.get())>
                <div class="git-actions">
                    <Show when=move || has_upstream.get()>
                        <Button icon=Icon::ArrowDown busy=repo.runs(Action::Pull) disabled=busy on:click=pull>"Pull"</Button>
                    </Show>
                    <Show when=move || pushable.get()>
                        <Button icon=Icon::ArrowUp busy=repo.runs(Action::Push) disabled=busy on:click=push>"Push"</Button>
                    </Show>
                </div>
            </Show>
            <Failure repo section=Section::Branch/>
        </section>
        <Show when=move || naming.get()><NewBranch repo open=naming/></Show>
    }
}

fn follow_branches(repo: Repo, branches: RwSignal<Vec<Branch>>) {
    let latest = Latest::new();
    Effect::new(move || {
        repo.again.track();
        if repo.revision.get() == 0 {
            return;
        }
        let ticket = latest.next();
        let reply = repo.app.net.call(GitBranches {
            project_id: repo.project_id.get_value(),
            query: String::new(),
            cursor: None,
            // As many as the server gives at once.
            limit: 200,
        });
        spawn_local(async move {
            // Without a list the picker still names the current branch.
            if let Ok(found) = reply.await
                && latest.is(ticket)
            {
                branches.set(found.branches);
            }
        });
    });
}

#[component]
fn NewBranch(repo: Repo, open: RwSignal<bool>) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let refused = RwSignal::new(None::<String>);
    let busy = repo.runs(Action::Switch);
    let problem = Signal::derive(move || {
        let wrong = name.with(|name| wrong_name(name.trim()));
        wrong.map(str::to_owned).or_else(|| refused.get())
    });
    // A new name deserves a new try.
    Effect::new(move || {
        name.track();
        refused.set(None);
    });
    let ready =
        Memo::new(move |_| name.with(|n| !n.trim().is_empty() && wrong_name(n.trim()).is_none()));
    let create = move || {
        if !ready.get_untracked() || repo.busy.with_untracked(Option::is_some) {
            return;
        }
        let call = GitSwitch {
            thread_id: repo.thread(),
            branch: name.with_untracked(|name| name.trim().to_owned()),
            create: true,
        };
        repo.busy.set(Some(Action::Switch));
        let reply = repo.app.net.call(call);
        spawn_local(async move {
            let reply = reply.await;
            repo.busy.try_set(None);
            match reply {
                Ok(status) => {
                    repo.put(status);
                    open.try_set(false);
                }
                Err(error) => {
                    refused.try_set(Some(error.message));
                }
            }
        });
    };
    let footer = move || {
        view! {
            <Button on:click=move |_| open.set(false)>"Cancel"</Button>
            <Button kind=Kind::Primary busy disabled=Signal::derive(move || !ready.get()) on:click=move |_| create()>
                "Create and switch"
            </Button>
        }
        .into_any()
    };
    view! {
        <Dialog title="New branch" size="small" on_close=move |()| open.set(false) footer=Box::new(footer)>
            <form on:submit=move |event| { event.prevent_default(); create(); }>
                <TextField
                    label="Name" value=name mono=true autofocus=true error=problem
                    hint="It starts from the current commit. Uncommitted changes come along."
                />
            </form>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str, remote: bool, at: Option<&str>) -> Branch {
        Branch {
            name: name.into(),
            remote,
            current: false,
            checked_out_at: at.map(Into::into),
            committed_at: 0,
            default: false,
            pr: None,
        }
    }

    #[test]
    fn branches_already_here_or_elsewhere_are_not_offered() {
        let branches = [
            branch("origin/main", true, None),
            branch("main", false, Some("/repo")),
            branch("origin/feat/x", true, None),
            branch("fix", false, Some("/other")),
        ];
        let options = options(&branches, Some("main"), |_| "now".into());
        let shown: Vec<_> = options
            .iter()
            .map(|o| (o.value.as_str(), o.disabled, o.group.as_str()))
            .collect();
        let expected = [
            ("main", false, "Local"),
            ("fix", true, "Local"),
            ("origin/feat/x", false, "Remote"),
        ];
        assert_eq!(shown, expected);
        assert!(options[1].hint.contains("/other"));
    }

    #[test]
    fn a_branch_without_commits_is_named() {
        let options = options(&[], Some("main"), |_| String::new());
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].value, "main");
    }

    #[test]
    fn the_standing_is_a_sentence() {
        let mut status = GitStatus {
            branch: Some("a".into()),
            ..GitStatus::default()
        };
        assert!(standing(&status).contains("no remote"));
        assert!(!can_push(&status));
        status.has_remote = true;
        assert_eq!(standing(&status), "Never pushed.");
        assert!(can_push(&status));
        status.upstream = Some("origin/a".into());
        assert_eq!(standing(&status), "Up to date with origin/a.");
        assert!(!can_push(&status));
        status.ahead = 1;
        assert_eq!(standing(&status), "1 commit to push to origin/a.");
        status.behind = 2;
        assert_eq!(
            standing(&status),
            "1 commit to push and 2 commits to pull, with origin/a."
        );
        status.branch = None;
        assert!(standing(&status).starts_with("No branch"));
        assert!(!can_push(&status));
    }

    #[test]
    fn names_git_refuses_are_caught() {
        for name in ["a b", "a~1", "-a", "a..b", "a/", "/a", "a.", "a//b", "é\t"] {
            assert!(wrong_name(name).is_some(), "{name}");
        }
        for name in ["", "main", "feat/é-1", "a.b"] {
            assert_eq!(wrong_name(name), None, "{name}");
        }
    }
}
