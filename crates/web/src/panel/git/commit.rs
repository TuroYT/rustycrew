//! Changed files, and the commit made of them.

use super::{Action, Failure, Repo, Section};
use crate::panel::Surface;
use crate::panel::diff::file::{KindMark, ask_discard};
use crate::panel::drafts::{self, Field};
use crate::panel::{Path, copy_path, count};
use crate::ui::{Button, Glyph, Icon, Kind, MenuButton, MenuEntry};
use leptos::prelude::*;
use rustycrew_proto::rpc::{GitCommit, GitDraftMessage, GitPush};
use rustycrew_proto::{ChangeKind, DiffScope, FileStatus};
use std::collections::BTreeSet;

/// What to give `GitCommit::paths`, or `None` when nothing is chosen. Everything is
/// `Some(None)`: a merge can only be committed whole.
fn chosen(files: &[FileStatus], excluded: &BTreeSet<String>) -> Option<Option<Vec<String>>> {
    let paths: Vec<String> = files
        .iter()
        .filter(|file| !excluded.contains(&file.path))
        .map(|file| file.path.clone())
        .collect();
    match paths.len() {
        0 => None,
        n if n == files.len() => Some(None),
        _ => Some(Some(paths)),
    }
}

/// A row is drawn again when anything it shows changed.
fn key(file: &FileStatus) -> (String, ChangeKind, bool) {
    (file.path.clone(), file.kind, file.conflicted)
}

/// Length of the first line, from which it is cut in most lists of commits.
const SUBJECT: usize = 72;

fn long_subject(message: &str) -> bool {
    let subject = message.lines().next().unwrap_or_default();
    subject.chars().count() > SUBJECT
}

#[component]
pub fn Changes(repo: Repo) -> impl IntoView {
    let app = repo.app;
    let files = Memo::new(move |_| repo.read(|status| status.files.clone()));
    // Files left out, so that a file changed later is in by default.
    let excluded = RwSignal::new(BTreeSet::<String>::new());
    let picked = Memo::new(move |_| {
        let excluded = excluded.get();
        files.with(|files| files.iter().filter(|f| !excluded.contains(&f.path)).count())
    });
    let total = Memo::new(move |_| files.with(Vec::len));
    let full_access = Memo::new(move |_| app.shell.full_access());
    let pick_all = move |event| {
        if event_target_checked(&event) {
            excluded.set(BTreeSet::new());
        } else {
            excluded
                .set(files.with_untracked(|files| files.iter().map(|f| f.path.clone()).collect()));
        }
    };
    let some = move || picked.get() > 0 && picked.get() < total.get();
    view! {
        <section class="git-section" aria-label="Changes">
            <header class="git-head">
                <h3>"Changes"</h3>
                <Show when=move || { total.get() > 0 && full_access.get() }>
                    <label class="git-all">
                        <input
                            type="checkbox"
                            prop:checked=move || picked.get() == total.get()
                            prop:indeterminate=some
                            on:change=pick_all
                        />
                        {move || format!("{} of {}", picked.get(), count(total.get(), "file"))}
                    </label>
                </Show>
            </header>
            <Show
                when=move || { total.get() > 0 }
                fallback=|| view! { <p class="git-none">"Everything is committed."</p> }
            >
                <ul class="git-files">
                    <For each=move || files.get() key=key let:file>
                        <Row repo excluded file/>
                    </For>
                </ul>
                <Show when=move || full_access.get()><Message repo files excluded picked/></Show>
            </Show>
            <Failure repo section=Section::Commit/>
        </section>
    }
}

#[component]
fn Row(repo: Repo, excluded: RwSignal<BTreeSet<String>>, file: FileStatus) -> impl IntoView {
    let app = repo.app;
    let path = StoredValue::new(file.path.clone());
    let kind = file.kind;
    let full_access = untrack(|| app.shell.full_access());
    let included =
        move || path.with_value(|path| excluded.with(|excluded| !excluded.contains(path)));
    let pick = move |event| {
        let path = path.get_value();
        excluded.update(|excluded| {
            if event_target_checked(&event) {
                excluded.remove(&path);
            } else {
                excluded.insert(path);
            }
        });
    };
    let show = move |_| {
        crate::panel::open(
            app,
            Surface::Diff {
                scope: Some(DiffScope::Uncommitted),
                path: Some(path.get_value()),
            },
        );
    };
    let entries = move || {
        let mut entries = vec![path.with_value(|path| copy_path(app, path))];
        if full_access {
            entries.push(MenuEntry::Separator);
            let discard = move || {
                let status = move |status| repo.put(status);
                ask_discard(app, repo.thread(), path.get_value(), kind, status);
            };
            entries.push(
                MenuEntry::item("Discard changes", discard)
                    .icon(Icon::Undo2)
                    .danger()
                    .into(),
            );
        }
        entries
    };
    view! {
        <li class="git-file">
            {full_access.then(|| view! {
                <input
                    type="checkbox" aria-label=format!("Commit {}", file.path)
                    prop:checked=included on:change=pick
                />
            })}
            <button type="button" class="git-file-name" on:click=show>
                <KindMark kind/>
                <Path path=file.path.clone()/>
                {file.conflicted.then(|| view! { <small class="git-conflict">"Conflict"</small> })}
            </button>
            <MenuButton label="File actions" entries><Glyph icon=Icon::Ellipsis/></MenuButton>
        </li>
    }
}

#[component]
fn Message(
    repo: Repo,
    files: Memo<Vec<FileStatus>>,
    excluded: RwSignal<BTreeSet<String>>,
    picked: Memo<usize>,
) -> impl IntoView {
    let thread = repo.thread();
    let message = RwSignal::new(drafts::text(&thread, &Field::CommitMessage));
    let write = move |text: String| {
        drafts::set_text(&repo.thread(), Field::CommitMessage, text.clone());
        message.try_set(text);
    };
    let busy = Signal::derive(move || repo.is_busy());
    let draft = move |_| {
        let call = GitDraftMessage {
            thread_id: repo.thread(),
        };
        repo.run(Action::DraftMessage, call, move |text| {
            let before = message.try_get_untracked().unwrap_or_default();
            write(text);
            if !before.trim().is_empty() {
                let undo = move || write(before.clone());
                let toasts = repo.app.ui.toasts;
                toasts.with_action("Your message was replaced by the draft", "Undo", undo);
            }
        });
    };
    let ready =
        Memo::new(move |_| picked.get() > 0 && message.with(|text| !text.trim().is_empty()));
    let commit = move |push: bool| {
        let paths = files.with_untracked(|files| excluded.with_untracked(|out| chosen(files, out)));
        let Some(paths) = paths.filter(|_| ready.get_untracked()) else {
            return;
        };
        let call = GitCommit {
            thread_id: repo.thread(),
            message: message.get_untracked(),
            paths,
        };
        let action = if push {
            Action::CommitAndPush
        } else {
            Action::Commit
        };
        repo.run(action, call, move |commit| {
            write(String::new());
            repo.refresh();
            if push {
                let call = GitPush {
                    thread_id: repo.thread(),
                };
                repo.run(Action::Push, call, move |status| {
                    repo.app.ui.toasts.info("Committed and pushed");
                    repo.put(status);
                });
            } else {
                repo.app
                    .ui
                    .toasts
                    .info(format!("Committed: {}", commit.subject));
            }
        });
    };
    let can_push = Memo::new(move |_| repo.read(|s| s.has_remote && s.branch.is_some()));
    view! {
        <div class="git-message">
            <textarea
                class="input" rows="4" aria-label="Commit message" dir="auto"
                placeholder="Say what changed and why"
                prop:value=message
                on:input=move |event| write(event_target_value(&event))
                on:keydown=move |event| {
                    if event.key() == "Enter" && (event.ctrl_key() || event.meta_key()) {
                        event.prevent_default();
                        commit(false);
                    }
                }
            ></textarea>
            <Show when=move || message.with(|text| long_subject(text))>
                <p class="note">{format!("The first line is longer than {SUBJECT} characters. Lists of commits cut it.")}</p>
            </Show>
            <div class="git-actions">
                <Button kind=Kind::Ghost busy=repo.runs(Action::DraftMessage) disabled=busy on:click=draft>
                    "Draft message"
                </Button>
                <span class="git-actions-end">
                    <Show when=move || can_push.get()>
                        <Button
                            busy=repo.runs(Action::CommitAndPush)
                            disabled=Signal::derive(move || busy.get() || !ready.get())
                            on:click=move |_| commit(true)
                        >"Commit and push"</Button>
                    </Show>
                    <Button
                        kind=Kind::Primary busy=repo.runs(Action::Commit)
                        disabled=Signal::derive(move || busy.get() || !ready.get())
                        on:click=move |_| commit(false)
                    >{move || format!("Commit {}", count(picked.get(), "file"))}</Button>
                </span>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> FileStatus {
        FileStatus {
            path: path.into(),
            old_path: None,
            kind: ChangeKind::Modified,
            untracked: false,
            conflicted: false,
        }
    }

    #[test]
    fn everything_is_committed_as_a_whole() {
        let files = [file("a"), file("b")];
        let out = |paths: &[&str]| paths.iter().map(|p| (*p).to_owned()).collect();
        assert_eq!(chosen(&files, &out(&[])), Some(None));
        // Left out earlier, and committed elsewhere since.
        assert_eq!(chosen(&files, &out(&["gone"])), Some(None));
        assert_eq!(chosen(&files, &out(&["a"])), Some(Some(vec!["b".into()])));
        assert_eq!(chosen(&files, &out(&["a", "b"])), None);
        assert_eq!(chosen(&[], &out(&[])), None);
    }

    #[test]
    fn long_subjects_are_counted_in_characters() {
        assert!(!long_subject(&"é".repeat(72)));
        assert!(long_subject(&"é".repeat(73)));
        assert!(!long_subject(&format!("fix\n{}", "x".repeat(100))));
        assert!(!long_subject(""));
    }
}
