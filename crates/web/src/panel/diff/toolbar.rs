//! The row above the changes: which ones, and how they show.

use super::scope::{Choice, short_sha, title};
use super::{Changes, Counts};
use crate::clock::{ago, time_of_day};
use crate::panel::{Latest, Load, workspace_changes};
use crate::prefs::DiffLayout;
use crate::ui::{
    Combobox, Glyph, Icon, IconButton, Kind, MenuButton, MenuEntry, SelectOption, Size,
    button_classes,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{GitBranches, GitCommits};
use rustycrew_proto::{Branch, Commit, DiffScope, Millis};

/// Commits offered in the picker.
const COMMITS: u32 = 100;
/// Branches offered to compare with. A search finds the others.
const BRANCHES: u32 = 100;
/// The value of t!("Automatic", "Automatique") among the branches: no branch has an empty name.
const AUTOMATIC: &str = "";

#[component]
pub fn Toolbar(changes: Changes) -> impl IntoView {
    let is_branch = Memo::new(move |_| {
        changes
            .choice
            .with(|choice| *choice == Choice::Fixed(DiffScope::Branch))
    });
    view! {
        <div class="panel-head diff-head">
            <div class="diff-refs">
                <ScopePicker changes/>
                <Show when=move || is_branch.get()><Comparison changes/></Show>
            </div>
            <Tools changes/>
        </div>
    }
}

/// The commits of the branch, kept up to date.
fn commits(changes: Changes) -> RwSignal<Load<Vec<Commit>>> {
    let commits = RwSignal::new(Load::Waiting);
    let revision = changes
        .thread_id
        .with_value(|id| workspace_changes(changes.app, id));
    let latest = Latest::new();
    Effect::new(move || {
        if revision.get() == 0 {
            return;
        }
        let ticket = latest.next();
        let reply = changes.app.net.call(GitCommits {
            thread_id: changes.thread_id.get_value(),
            limit: COMMITS,
        });
        spawn_local(async move {
            let reply = reply.await;
            if latest.is(ticket) {
                commits.set(Load::from(reply));
            }
        });
    });
    commits
}

#[component]
fn ScopePicker(changes: Changes) -> impl IntoView {
    let app = changes.app;
    let turns = changes
        .thread_id
        .with_value(|id| RwSignal::from(app.open.open(id).turns));
    let commits = commits(changes);
    let entry = move |label: String, choice: Choice| {
        let own = choice.clone();
        MenuEntry::item(label, move || changes.choose(choice.clone()))
            .chosen(Signal::derive(move || changes.choice.with(|on| *on == own)))
    };
    let turn_entries = move || {
        let format = app.prefs.with_untracked(|p| p.time_format);
        turns.with_untracked(|turns| {
            let row = |turn: &rustycrew_proto::Turn| {
                let choice = Choice::Fixed(DiffScope::Turn {
                    turn_id: turn.id.clone(),
                });
                let at = turn.ended_at.unwrap_or(turn.started_at);
                entry(
                    t!(
                        format!("Turn {}", turn.ordinal),
                        format!("Tour {}", turn.ordinal)
                    ),
                    choice,
                )
                .detail(time_of_day(at, format))
                .into()
            };
            turns.iter().rev().map(row).collect()
        })
    };
    let commit_entries = move || {
        let now = app.clock.now.get_untracked();
        let note = |text: String| vec![MenuEntry::item(text, || {}).disabled(true).into()];
        commits.with_untracked(|commits| match commits {
            Load::Waiting => note(t!("Loading commits…", "Chargement des commits…").into()),
            Load::Failed(error) => note(error.message.clone()),
            Load::Ready(commits) if commits.is_empty() => note(
                t!(
                    "No commits on this branch.",
                    "Aucun commit sur cette branche."
                )
                .into(),
            ),
            Load::Ready(commits) => commits
                .iter()
                .map(|commit| commit_entry(commit, now, entry))
                .collect(),
        })
    };
    let entries = move || {
        let has_turns = turns.with_untracked(|turns| !turns.is_empty());
        let mut entries: Vec<MenuEntry> = vec![
            entry(
                t!("Changes", "Changements").into(),
                Choice::Fixed(DiffScope::Branch),
            )
            .into(),
            entry(
                t!("Uncommitted", "Non commité").into(),
                Choice::Fixed(DiffScope::Uncommitted),
            )
            .into(),
        ];
        if has_turns {
            entries.push(entry(t!("Latest turn", "Dernier tour").into(), Choice::LastTurn).into());
            entries.push(MenuEntry::Separator);
            entries.push(MenuEntry::submenu(t!("Turn", "Tour"), turn_entries).into());
        } else {
            entries.push(MenuEntry::Separator);
        }
        entries.push(
            MenuEntry::submenu("Commits", commit_entries) /* not translated */
                .into(),
        );
        entries
    };
    let label = Memo::new(move |_| {
        turns.with(|turns| {
            commits.with(|commits| {
                let known = match commits {
                    Load::Ready(commits) => commits.as_slice(),
                    _ => &[],
                };
                changes.choice.with(|choice| title(choice, turns, known))
            })
        })
    });
    let sha = move || {
        changes.choice.with(|choice| match choice {
            Choice::Fixed(DiffScope::Commit { sha }) => Some(short_sha(sha).to_owned()),
            _ => None,
        })
    };
    view! {
        <MenuButton
            label=Signal::derive(move || t!(
                format!("Diff scope: {}", label.get()),
                format!("Portée du diff : {}", label.get())
            ))
            entries class=format!("{} diff-scope", button_classes(Kind::Secondary, Size::Xs))
        >
            <span class="truncate">{move || label.get()}</span>
            <Glyph icon=Icon::ChevronDown/>
        </MenuButton>
        {move || sha().map(|sha| view! { <span class="diff-sha mono">{sha}</span> })}
    }
}

fn commit_entry(
    commit: &Commit,
    now: Millis,
    entry: impl Fn(String, Choice) -> crate::ui::menu::MenuItem,
) -> MenuEntry {
    let choice = Choice::Fixed(DiffScope::Commit {
        sha: commit.sha.clone(),
    });
    entry(commit.subject.clone(), choice)
        .detail(ago(now, commit.committed_at))
        .tip(t!(
            format!("{} by {}", short_sha(&commit.sha), commit.author),
            format!("{} par {}", short_sha(&commit.sha), commit.author)
        ))
        .into()
}

fn options(branches: &[Branch], head: Option<&str>) -> Vec<SelectOption> {
    let mut options = vec![SelectOption::new(AUTOMATIC, t!("Automatic", "Automatique"))];
    let others = branches
        .iter()
        .filter(|branch| Some(branch.name.as_str()) != head);
    options.extend(others.map(|branch| {
        SelectOption {
            detail: if branch.remote {
                t!("Remote", "Distante")
            } else {
                ""
            }
            .into(),
            ..SelectOption::new(&branch.name, &branch.name)
        }
    }));
    options
}

/// `crew/review → Automatic`: what the branch is compared with.
#[component]
fn Comparison(changes: Changes) -> impl IntoView {
    let app = changes.app;
    let branches = RwSignal::new(Load::<Vec<Branch>>::Waiting);
    let thread = changes
        .thread_id
        .with_value(|id| app.shell.thread_untracked(id));
    if let Some(thread) = &thread {
        let reply = app.net.call(GitBranches {
            project_id: thread.project_id.clone(),
            query: String::new(),
            cursor: None,
            limit: BRANCHES,
        });
        let start = thread.workspace.base_branch.clone();
        let any = untrack(|| app.shell.full_access());
        spawn_local(async move {
            let reply = reply.await.map(|mut page| {
                // The server refuses the others to a device that may only read.
                page.branches
                    .retain(|branch| any || branch.default || start.as_ref() == Some(&branch.name));
                page.branches
            });
            let _ = branches.try_set(Load::from(reply));
        });
    }
    let head = Memo::new(move |_| {
        let thread = changes.thread_id.with_value(|id| app.shell.thread(id));
        thread.and_then(|thread| thread.workspace.branch)
    });
    let options = Signal::derive(move || {
        branches.with(|branches| match branches {
            Load::Ready(branches) => options(branches, head.get().as_deref()),
            _ => options(&[], None),
        })
    });
    let status = move || {
        branches.with(|branches| match branches {
            Load::Waiting => Some(t!("Loading refs…", "Chargement des branches…").to_owned()),
            Load::Failed(error) => Some(error.message.clone()),
            Load::Ready(_) => None,
        })
    };
    let base = move || {
        changes
            .base
            .get()
            .unwrap_or_else(|| t!("Automatic", "Automatique").into())
    };
    view! {
        <div class="diff-comparison">
            <span class="diff-head-ref">
                <span class="truncate">{move || head.get()}</span>
                <Glyph icon=Icon::ArrowRight/>
            </span>
            <span class="diff-versus">{t!("vs", "vs")}</span>
            <Combobox
                options value=Signal::derive(move || changes.base.get().unwrap_or_default())
                on_change=move |name: String| {
                    changes.base.set(Some(name).filter(|name| name != AUTOMATIC));
                }
                label=Signal::derive(move || {
                    t!(
                        format!("Change comparison target. Currently {}", base()),
                        format!("Changer la cible de comparaison. Actuellement : {}", base())
                    )
                })
                class=button_classes(Kind::GhostMuted, Size::Xs)
                search={t!("Search refs…", "Rechercher une branche…")} empty={t!("No matching refs.", "Aucune branche trouvée.")} status
            >
                <span class="truncate">{base}</span>
                <Glyph icon=Icon::ChevronDown/>
            </Combobox>
        </div>
    }
}

#[component]
fn Tools(changes: Changes) -> impl IntoView {
    let prefs = changes.app.prefs;
    let listed = changes.listed;
    let some = Memo::new(move |_| listed.with(|files| !files.is_empty()));
    let total = Memo::new(move |_| {
        changes.files.with(|files| match files {
            Load::Ready(files) => files.iter().fold((0, 0), |sum, file| {
                (sum.0 + file.additions, sum.1 + file.deletions)
            }),
            _ => (0, 0),
        })
    });
    let all_closed =
        Memo::new(move |_| listed.with(|files| !files.iter().any(|f| changes.is_open(&f.path))));
    let split = prefs.memo(|p| p.diff_layout == DiffLayout::Split);
    let layout = move |icon: Icon, label: &'static str, layout: DiffLayout| {
        view! {
            <button
                type="button" aria-label=label data-tip=label
                aria-pressed=move || (split.get() == (layout == DiffLayout::Split)).to_string()
                on:click=move |_| prefs.update(|p| p.diff_layout = layout)
            ><Glyph icon/></button>
        }
    };
    let either = |on: Signal<bool>, yes: &'static str, no: &'static str| {
        Signal::derive(move || if on.get() { yes } else { no }.to_owned())
    };
    let wrap = prefs.memo(|p| p.wrap_code);
    let spaces = prefs.memo(|p| p.diff_ignore_whitespace);
    let tree = prefs.memo(|p| p.diff_tree_open);
    let hide_tests = Memo::new(move |_| changes.hide_tests.get());
    let tests = changes.tests;
    view! {
        <div class="diff-tools">
            <Show when=move || some.get()>
                <span class="diff-optional">
                    <Counts
                        additions=Signal::derive(move || total.get().0)
                        deletions=Signal::derive(move || total.get().1)
                    />
                </span>
            </Show>
            <span class:refreshing=move || changes.asking.get()>
                <IconButton
                    icon=Icon::RefreshCw label=either(changes.asking.into(), t!("Refreshing diff…", "Actualisation du diff…"), t!("Refresh diff", "Actualiser le diff"))
                    on:click=move |_| changes.refresh()
                />
            </span>
            <Show when=move || some.get()>
                <IconButton
                    icon=Signal::derive(move || {
                        if all_closed.get() { Icon::ChevronsUpDown } else { Icon::ChevronsDownUp }
                    })
                    label=either(all_closed.into(), t!("Expand all files", "Déplier tous les fichiers"), t!("Collapse all files", "Replier tous les fichiers"))
                    on:click=move |_| changes.fold_all(all_closed.get_untracked())
                />
            </Show>
            <span class="diff-optional icon-segments" role="group" aria-label={t!("Diff layout", "Disposition du diff")}>
                {layout(Icon::Rows3, t!("Stacked diff view", "Diff sur une colonne"), DiffLayout::Unified)}
                {layout(Icon::Columns2, t!("Split diff view", "Diff sur deux colonnes"), DiffLayout::Split)}
            </span>
            <IconButton
                icon=Icon::TextWrap pressed=wrap
                label=either(wrap.into(), t!("Disable line wrapping", "Désactiver le retour à la ligne"), t!("Enable line wrapping", "Activer le retour à la ligne"))
                on:click=move |_| prefs.update(|p| p.wrap_code = !p.wrap_code)
            />
            <IconButton
                icon=Icon::Pilcrow pressed=spaces
                label=either(spaces.into(), t!("Show whitespace changes", "Voir les changements d’espaces"), t!("Hide whitespace changes", "Masquer les changements d’espaces"))
                on:click=move |_| {
                    prefs.update(|p| p.diff_ignore_whitespace = !p.diff_ignore_whitespace);
                }
            />
            <Show when=move || { tests.get() > 0 }>
                <IconButton
                    icon=Icon::FlaskConicalOff pressed=hide_tests
                    label=Signal::derive(move || match (hide_tests.get(), tests.get()) {
                        (false, _) => t!("Hide test files", "Masquer les tests").to_owned(),
                        (true, 1) => t!("Show 1 hidden test file", "Afficher 1 fichier de test masqué")
                            .to_owned(),
                        (true, count) => t!(
                            format!("Show {count} hidden test files"),
                            format!("Afficher {count} fichiers de test masqués")
                        ),
                    })
                    on:click=move |_| changes.toggle_tests()
                />
            </Show>
            <Show when=move || some.get()>
                <IconButton
                    icon=Icon::FolderTree pressed=tree
                    label=either(tree.into(), t!("Hide file tree", "Masquer l’arborescence"), t!("Show file tree", "Afficher l’arborescence"))
                    on:click=move |_| prefs.update(|p| p.diff_tree_open = !p.diff_tree_open)
                />
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_is_not_compared_with_itself() {
        let branch = |name: &str, remote| Branch {
            name: name.into(),
            remote,
            current: false,
            checked_out_at: None,
            committed_at: 0,
            default: false,
            pr: None,
        };
        let branches = [
            branch("main", false),
            branch("crew/a", false),
            branch("origin/main", true),
        ];
        let options = options(&branches, Some("crew/a"));
        let names: Vec<_> = options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(names, ["Automatic", "main", "origin/main"]);
        assert_eq!(options[2].detail, "Remote");
        assert_eq!(super::options(&[], None).len(), 1);
    }
}
