//! The dialog that adds a project: an existing folder, a new one, or a clone.

use super::folders::{FolderBrowser, folder_name};
use crate::app::use_app;
use crate::router::Route;
use crate::ui::{Button, Dialog, Kind, Segmented, TextField};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{ProjectAdd, ProjectClone, ProjectCreate};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Open,
    Create,
    Clone,
}

/// The folder `git clone` would create, to name it on the button.
fn repository_name(url: &str) -> Option<&str> {
    let url = url.trim().trim_end_matches('/');
    let name = url.rsplit(['/', ':']).next()?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    (!name.is_empty() && name.len() < url.len()).then_some(name)
}

/// Why a folder name cannot be used.
fn name_error(name: &str) -> Option<&'static str> {
    let name = name.trim();
    if name.is_empty() {
        Some("Give the folder a name.")
    } else if name == "." || name == ".." || name.contains(['/', '\\']) {
        Some("A folder name has no slashes and is not only dots.")
    } else {
        None
    }
}

#[component]
pub fn AddProject() -> impl IntoView {
    let app = use_app();
    let way = RwSignal::new(Way::Open);
    // Shared, so that switching between the three keeps the folder chosen.
    let folder = RwSignal::new(String::new());
    let name = RwSignal::new(String::new());
    let url = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let close = move || app.ui.close_overlay();

    let submit = move || {
        let parent = folder.get_untracked();
        let problem = match way.get_untracked() {
            _ if busy.get_untracked() || parent.is_empty() => return,
            Way::Open => None,
            Way::Create => name.with_untracked(|name| name_error(name)),
            Way::Clone => url
                .with_untracked(|url| repository_name(url).is_none())
                .then_some(
                    "Paste the address of a repository, for example https://github.com/owner/name.",
                ),
        };
        error.set(problem.map(str::to_owned));
        if problem.is_some() {
            return;
        }
        busy.set(true);
        let (name, url) = (name.get_untracked(), url.get_untracked());
        let way = way.get_untracked();
        spawn_local(async move {
            let added = match way {
                Way::Open => app.net.call(ProjectAdd { path: parent }).await,
                Way::Create => {
                    let name = name.trim().to_owned();
                    app.net.call(ProjectCreate { parent, name }).await
                }
                Way::Clone => {
                    let url = url.trim().to_owned();
                    app.net.call(ProjectClone { url, parent }).await
                }
            };
            // The dialog may have been closed meanwhile; a clone goes on without it.
            let still_open = busy.try_set(false).is_none();
            match added {
                Ok(project) if still_open => {
                    close();
                    app.ui.nav_open.set(false);
                    let project = Some(project.id);
                    app.router.go(Route::New { project });
                }
                Ok(project) => app.ui.toasts.info(format!("{} added", project.name)),
                Err(failed) if still_open => error.set(Some(failed.message)),
                Err(failed) => app.ui.toasts.error(failed.message),
            }
        });
    };
    let action = move || match way.get() {
        Way::Open => match folder.get() {
            path if path.is_empty() => "Add project".to_owned(),
            path => format!("Add {}", folder_name(&path)),
        },
        Way::Create if busy.get() => "Creating".into(),
        Way::Create => "Create project".into(),
        Way::Clone if busy.get() => "Cloning".into(),
        Way::Clone => url.with(|url| match repository_name(url) {
            Some(name) => format!("Clone {name}"),
            None => "Clone project".to_owned(),
        }),
    };
    let footer = move || {
        view! {
            <Button on:click=move |_| close()>"Cancel"</Button>
            <Button
                kind=Kind::Primary busy
                disabled=Signal::derive(move || folder.with(String::is_empty))
                on:click=move |_| submit()
            >{action}</Button>
        }
        .into_any()
    };
    // Enter in a single field submits. The folder field keeps its own Enter.
    let on_enter = move |event: web_sys::KeyboardEvent| {
        if event.key() == "Enter" && !event.is_composing() {
            event.prevent_default();
            submit();
        }
    };
    view! {
        <Dialog title="Add a project" on_close=move |()| close() footer=Box::new(footer)>
            <Segmented
                label="Where the project comes from"
                options=vec![
                    (Way::Open, "Existing folder"),
                    (Way::Create, "New folder"),
                    (Way::Clone, "Clone a repository"),
                ]
                value=way
                on_change=move |chosen| {
                    way.set(chosen);
                    error.set(None);
                }
                disabled=busy
            />
            {move || match way.get() {
                Way::Open => view! { <FolderBrowser path=folder label="Folder on the server"/> }.into_any(),
                Way::Create => view! {
                    <TextField label="Name" value=name autofocus=true placeholder="my-project" on:keydown=on_enter
                        hint="Starts as a Git repository with one empty commit."/>
                    <FolderBrowser path=folder label="Create it in"/>
                }.into_any(),
                Way::Clone => view! {
                    <TextField label="Repository address" value=url autofocus=true mono=true
                        placeholder="https://github.com/owner/name" on:keydown=on_enter/>
                    <FolderBrowser path=folder label="Clone it into"/>
                }.into_any(),
            }}
            {move || error.get().map(|error| view! { <p class="form-error" role="alert">{error}</p> })}
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clones_are_named_after_their_repository() {
        for (url, name) in [
            ("https://github.com/owner/app.git", Some("app")),
            ("https://github.com/owner/app/", Some("app")),
            ("git@github.com:app.git", Some("app")),
            (" ssh://host/x/été ", Some("été")),
            ("", None),
            ("app", None),
            ("https://", None),
            ("https://host/.git", None),
        ] {
            assert_eq!(repository_name(url), name, "{url}");
        }
    }

    #[test]
    fn folder_names_are_one_path_segment() {
        for bad in ["", "  ", ".", "..", "a/b", r"a\b"] {
            assert!(name_error(bad).is_some(), "{bad}");
        }
        for good in ["app", ".config", "my app", "é"] {
            assert_eq!(name_error(good), None, "{good}");
        }
    }
}
