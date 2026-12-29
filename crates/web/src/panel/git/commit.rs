//! The dialog that commits: which files, and with what message.

use super::plan::{self, Action};
use super::work::{self, Task};
use super::{Latest, Repo};
use crate::panel::diff::Counts;
use crate::panel::drafts::{self, Field};
use crate::panel::{self, Path, Surface};
use crate::ui::{Button, Checkbox, Dialog, Kind, Size, Spinner};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::GitDiffGet;
use rustycrew_proto::{DiffScope, FileStatus};
use std::collections::{BTreeSet, HashMap};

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

/// Added and removed lines by path.
type Lines = HashMap<String, (u32, u32)>;

/// What the chosen files add up to. Files without a known count weigh nothing.
fn sum(files: &[FileStatus], excluded: &BTreeSet<String>, lines: &Lines) -> (u32, u32) {
    files
        .iter()
        .filter(|file| !excluded.contains(&file.path))
        .filter_map(|file| lines.get(&file.path))
        .fold((0, 0), |(a, d), (more, less)| (a + more, d + less))
}

/// The status has no counts: they come from the changes themselves.
fn count_lines(repo: Repo) -> RwSignal<Option<Lines>> {
    let lines = RwSignal::new(None);
    let latest = Latest::new();
    Effect::new(move || {
        if repo.revision.get() == 0 {
            return;
        }
        let ticket = latest.next();
        let reply = repo.app.net.call(GitDiffGet {
            thread_id: repo.thread(),
            scope: DiffScope::Uncommitted,
            ignore_whitespace: false,
            base: None,
        });
        spawn_local(async move {
            let reply = reply.await;
            // The files can be committed without their counts.
            if let (true, Ok(diff)) = (latest.is(ticket), reply) {
                let files = diff.files.into_iter();
                let counted = files.map(|file| (file.path, (file.additions, file.deletions)));
                lines.set(Some(counted.collect()));
            }
        });
    });
    lines
}

#[component]
pub fn CommitDialog(repo: Repo) -> impl IntoView {
    let app = repo.app;
    let files = Memo::new(move |_| repo.read(|status| status.files.clone()));
    // Files left out, so that a file changed later is in by default.
    let excluded = RwSignal::new(BTreeSet::<String>::new());
    let message = RwSignal::new(drafts::text(&repo.thread(), &Field::CommitMessage));
    let write = move |text: String| {
        drafts::set_text(&repo.thread(), Field::CommitMessage, text.clone());
        message.set(text);
    };
    let nothing = Signal::derive(move || {
        files.with(|files| {
            let files = files.as_deref().unwrap_or_default();
            excluded.with(|excluded| chosen(files, excluded).is_none())
        })
    });
    let commit = move |new_branch: bool| {
        let paths = files.with_untracked(|files| {
            let files = files.as_deref().unwrap_or_default();
            excluded.with_untracked(|excluded| chosen(files, excluded))
        });
        let Some(paths) = paths else { return };
        let text = message.get_untracked();
        let task = Task {
            message: Some(text).filter(|text| !text.trim().is_empty()),
            paths,
            new_branch,
            ..Task::new(Action::Commit)
        };
        app.ui.close_overlay();
        work::start(app, &repo.thread(), task);
    };
    view! {
        <Dialog
            title={t!("Commit changes", "Commiter les changements")}
            description={t!("Review and confirm your commit. Leave the message blank to auto-generate one.", "Vérifiez et confirmez votre commit. Laissez le message vide pour qu’il soit généré.")}
            on_close=move |()| app.ui.close_overlay()
            footer=Box::new(move || view! {
                <Button size=Size::Sm on:click=move |_| app.ui.close_overlay()>{t!("Cancel", "Annuler")}</Button>
                <Button size=Size::Sm disabled=nothing on:click=move |_| commit(true)>
                    {t!("Commit on new branch", "Sur une nouvelle branche")}
                </Button>
                <Button kind=Kind::Primary size=Size::Sm disabled=nothing on:click=move |_| commit(false)>
                    "Commit" // not translated
                </Button>
            }.into_any())
        >
            <div class="commit-box">
                <Where repo/>
                <Files repo files excluded/>
            </div>
            <label class="commit-message">
                {t!("Commit message (optional)", "Message du commit (facultatif)")}
                <textarea
                    class="input" rows="3" dir="auto" autofocus
                    placeholder={t!("Leave empty to auto-generate", "Laisser vide pour le générer")}
                    prop:value=message
                    on:input=move |event| write(event_target_value(&event))
                    on:keydown=move |event| {
                        if event.key() == "Enter" && (event.ctrl_key() || event.meta_key()) {
                            event.prevent_default();
                            commit(false);
                        }
                    }
                ></textarea>
            </label>
        </Dialog>
    }
}

/// The folder and the branch of the commit.
#[component]
fn Where(repo: Repo) -> impl IntoView {
    let app = repo.app;
    let folder = Memo::new(move |_| {
        let thread = app.shell.thread(&repo.thread())?;
        let project = app.shell.project(&thread.project_id)?;
        Some(project.name)
    });
    let branch = move || {
        repo.read(|status| {
            let branch = status.branch.clone();
            branch.unwrap_or_else(|| t!("(detached HEAD)", "(HEAD détachée)").into())
        })
    };
    let is_default = move || repo.read(plan::is_default) == Some(true);
    view! {
        <dl class="commit-where">
            <dt>{t!("Folder", "Dossier")}</dt>
            <dd class="truncate" dir="auto">{folder}</dd>
            <dt>{t!("Branch", "Branche")}</dt>
            <dd>
                <span>{branch}</span>
                <Show when=is_default><em>{t!("Default branch", "Branche par défaut")}</em></Show>
            </dd>
        </dl>
    }
}

#[component]
fn Files(
    repo: Repo,
    files: Memo<Option<Vec<FileStatus>>>,
    excluded: RwSignal<BTreeSet<String>>,
) -> impl IntoView {
    let lines = count_lines(repo);
    let editing = RwSignal::new(false);
    let total = Memo::new(move |_| files.with(|files| files.as_ref().map_or(0, Vec::len)));
    let picked = Memo::new(move |_| {
        files.with(|files| {
            let files = files.iter().flatten();
            excluded.with(|excluded| files.filter(|f| !excluded.contains(&f.path)).count())
        })
    });
    let all = Signal::derive(move || picked.get() == total.get());
    let pick_all = move |on: bool| {
        let paths = files.with_untracked(|files| {
            let files = files.iter().flatten();
            files.map(|file| file.path.clone()).collect()
        });
        excluded.set(if on { BTreeSet::new() } else { paths });
    };
    let sums = Memo::new(move |_| {
        let files = files.get().unwrap_or_default();
        let lines = lines.get()?;
        Some(excluded.with(|excluded| sum(&files, excluded, &lines)))
    });
    let listed = move || files.get().unwrap_or_default();
    let is_ready = Memo::new(move |_| files.with(Option::is_some));
    view! {
        <div class="commit-files">
            <header>
                <Show when=move || { editing.get() && total.get() > 0 }>
                    <Checkbox
                        label={t!("Include all files", "Inclure tous les fichiers")} bare=true checked=all
                        partly=Signal::derive(move || picked.get() > 0 && !all.get())
                        on_change=pick_all
                    />
                </Show>
                <span>{t!("Files", "Fichiers")}</span>
                <Show when=move || !all.get() && !editing.get()>
                    <span class="tabular">{move || t!(
                        format!("({} of {})", picked.get(), total.get()),
                        format!("({} sur {})", picked.get(), total.get())
                    )}</span>
                </Show>
                <Show when=move || { total.get() > 0 }>
                    <Button
                        kind=Kind::Ghost size=Size::Xs
                        on:click=move |_| editing.update(|editing| *editing = !*editing)
                    >{move || if editing.get() {
                        t!("Done", "Terminé")
                    } else {
                        t!("Edit", "Modifier")
                    }}</Button>
                </Show>
            </header>
            {move || match (repo.error(), is_ready.get(), total.get()) {
                (Some(error), ..) => view! {
                    <div class="commit-error" role="alert">
                        <span>{error}</span>
                        <Button size=Size::Xs on:click=move |_| repo.refresh()>{t!("Retry", "Réessayer")}</Button>
                    </div>
                }.into_any(),
                (None, false, _) => view! { <Spinner label={t!("Reading the changes", "Lecture des changements")}/> }.into_any(),
                (None, true, 0) => view! { <p>{t!("none", "aucun")}</p> }.into_any(),
                (None, true, _) => view! {
                    <ul>
                        <For each=listed key=|file| (file.path.clone(), file.conflicted) let:file>
                            <File repo file excluded editing lines/>
                        </For>
                    </ul>
                    {move || sums.get().map(|(additions, deletions)| view! {
                        <footer><Counts additions deletions/></footer>
                    })}
                }.into_any(),
            }}
        </div>
    }
}

#[component]
fn File(
    repo: Repo,
    file: FileStatus,
    excluded: RwSignal<BTreeSet<String>>,
    editing: RwSignal<bool>,
    lines: RwSignal<Option<Lines>>,
) -> impl IntoView {
    let app = repo.app;
    let path = StoredValue::new(file.path.clone());
    let included = Memo::new(move |_| {
        path.with_value(|path| excluded.with(|excluded| !excluded.contains(path)))
    });
    let pick = move |on: bool| {
        excluded.update(|excluded| {
            if on {
                path.with_value(|path| excluded.remove(path));
            } else {
                excluded.insert(path.get_value());
            }
        });
    };
    let open = move |_| {
        app.ui.close_overlay();
        let surface = Surface::File {
            path: path.get_value(),
            line: None,
        };
        panel::open(app, surface);
    };
    let counts = move || {
        let lines = lines.with(|lines| {
            let lines = lines.as_ref()?;
            path.with_value(|path| lines.get(path).copied())
        });
        lines.map(|(additions, deletions)| view! { <Counts additions deletions/> })
    };
    let label = t!(
        format!("Include {}", file.path),
        format!("Inclure {}", file.path)
    );
    view! {
        <li class:commit-excluded=move || !included.get()>
            <Show when=move || editing.get()>
                <Checkbox label=label.clone() bare=true checked=included on_change=pick/>
            </Show>
            <button type="button" on:click=open>
                <Path path=file.path/>
                {file.conflicted.then(|| view! { <em>{t!("Conflict", "Conflit")}</em> })}
                {move || if included.get() {
                    counts().into_any()
                } else {
                    view! { <small>{t!("Excluded", "Exclu")}</small> }.into_any()
                }}
            </button>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::ChangeKind;

    fn file(path: &str) -> FileStatus {
        FileStatus {
            path: path.into(),
            old_path: None,
            kind: ChangeKind::Modified,
            untracked: false,
            conflicted: false,
        }
    }

    fn out(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|path| (*path).to_owned()).collect()
    }

    #[test]
    fn everything_is_committed_as_a_whole() {
        let files = [file("a"), file("b")];
        assert_eq!(chosen(&files, &out(&[])), Some(None));
        // Left out earlier, and committed elsewhere since.
        assert_eq!(chosen(&files, &out(&["gone"])), Some(None));
        assert_eq!(chosen(&files, &out(&["a"])), Some(Some(vec!["b".into()])));
        assert_eq!(chosen(&files, &out(&["a", "b"])), None);
        assert_eq!(chosen(&[], &out(&[])), None);
    }

    #[test]
    fn only_chosen_files_are_counted() {
        let files = [file("a"), file("é"), file("unknown")];
        let lines = Lines::from([("a".into(), (1, 2)), ("é".into(), (10, 0))]);
        assert_eq!(sum(&files, &out(&[]), &lines), (11, 2));
        assert_eq!(sum(&files, &out(&["é"]), &lines), (1, 2));
        assert_eq!(sum(&[], &out(&[]), &lines), (0, 0));
    }
}
