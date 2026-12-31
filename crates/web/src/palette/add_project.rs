//! Adding a project in the palette: a folder of the server, a new one, or a clone. The
//! field holds a path, and the list shows the folders it goes through.

use super::items::{Item, Run};
use crate::app::App;
use crate::paths::{is_absolute, is_windows, last_slash, slashed};
use crate::router::Route;
use crate::ui::{Icon, Toast};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{Text, t, text, tf};
use rustycrew_proto::rpc::{FolderListing, FoldersBrowse, ProjectAdd, ProjectClone, ProjectCreate};
use rustycrew_proto::{DirEntry, GitTarget, RpcError};
use std::collections::HashMap;

/// Folders drawn at once. Typing narrows them.
const MOST_FOLDERS: usize = 200;
/// Where browsing starts.
pub const HOME: &str = "~/";

/// The path meant by a field where a whole one was pasted after what it held: `~//srv` is
/// `/srv`.
pub fn rooted(mut text: &str) -> &str {
    while let Some(rest) = text.strip_prefix(HOME) {
        if !(is_absolute(rest) || rest.starts_with(HOME)) {
            break;
        }
        text = rest;
    }
    text
}

/// What the chosen folder is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Goal {
    /// The folder is the project.
    Add,
    /// A new project goes in it.
    Create { name: String },
    /// A copy of a repository goes in it.
    Clone { url: String, name: String },
}

// Text

/// Whether someone who types this means a folder.
pub fn is_path(text: &str) -> bool {
    text == "~"
        || is_windows(text)
        || ["/", "~/", "./", "../"]
            .iter()
            .any(|start| text.starts_with(start))
}

/// The folder a path goes through, and what is typed after it.
fn split(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let at = last_slash(text).map_or(0, |at| at + 1);
    match &text[at..] {
        "~" if at == 0 => (text, ""),
        ".." => (text, ""),
        leaf => (&text[..at], leaf),
    }
}

/// The path as the server needs it: a relative one starts from the project on screen.
/// `None` without a project.
fn absolute(path: &str, project: Option<&str>) -> Option<String> {
    if is_absolute(path) || path.starts_with('~') {
        return Some(path.to_owned());
    }
    Some(format!("{}{path}", slashed(project?)))
}

/// The folder that `git clone` makes for an address.
fn repository_name(url: &str) -> Option<&str> {
    let url = url.trim().trim_end_matches('/');
    let name = url.rsplit(['/', ':']).next()?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    (!name.is_empty() && name.len() < url.len()).then_some(name)
}

/// The address of a GitHub repository, from `owner/name` or its address.
fn github_url(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches('/');
    if text.contains("://") || text.starts_with("git@") {
        return repository_name(text).map(|_| text.to_owned());
    }
    let path = text.strip_prefix("github.com/").unwrap_or(text);
    let (owner, name) = path.split_once('/')?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    let is_word = |word: &str| {
        let fits = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        !word.is_empty() && word != "." && word != ".." && word.chars().all(fits)
    };
    (is_word(owner) && is_word(name)).then(|| format!("https://github.com/{owner}/{name}.git"))
}

/// Why a folder name cannot be used.
fn name_error(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some(t!("Give the project a name.", "Donnez un nom au projet."))
    } else if name == "." || name == ".." || name.contains(['/', '\\']) {
        Some(t!(
            "A project name has no slashes and is not only dots.",
            "Un nom de projet n’a pas de barre oblique et ne se compose pas que de points."
        ))
    } else {
        None
    }
}

/// The address without the user name and the password it may hold.
fn shown_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let end = rest.find('/').unwrap_or(rest.len());
    let host = rest[..end].rfind('@').map_or(0, |at| at + 1);
    format!("{scheme}://{}", &rest[host..])
}

// Folders

fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

/// The folders for what is typed after the last slash: those that start with it, then those
/// that hold it. Hidden ones only when asked for.
fn matching<'a>(folders: &'a [DirEntry], leaf: &str) -> Vec<&'a DirEntry> {
    let wanted = leaf.to_lowercase();
    let mut found: Vec<(bool, &DirEntry)> = folders
        .iter()
        .filter(|folder| is_hidden(leaf) || !is_hidden(&folder.name))
        .filter_map(|folder| {
            let at = folder.name.to_lowercase().find(&wanted)?;
            Some((at != 0, folder))
        })
        .collect();
    found.sort_by_key(|(inside, _)| *inside);
    found.into_iter().map(|(_, folder)| folder).collect()
}

/// The entries for a path, and how many more there are.
fn rows(text: &str, listing: &FolderListing) -> (Vec<Item>, usize) {
    let (parent, leaf) = split(text);
    let parent = slashed(parent);
    let mut items = Vec::new();
    if let Some(up) = listing.parent.as_deref().filter(|_| leaf.is_empty()) {
        items.push(Item::new(
            "folder:..",
            Icon::CornerLeftUp,
            "..",
            Run::Browse(slashed(up)),
        ));
    }
    let found = matching(&listing.folders, leaf);
    let more = found.len().saturating_sub(MOST_FOLDERS);
    items.extend(found.into_iter().take(MOST_FOLDERS).map(|folder| {
        let icon = if folder.is_git {
            Icon::FolderGit2
        } else {
            Icon::Folder
        };
        // Above the drives of Windows there is nothing that their names could follow.
        let path = if is_windows(&folder.name) {
            folder.name.clone()
        } else {
            slashed(&format!("{parent}{}", folder.name))
        };
        Item::new(
            format!("folder:{}", folder.name),
            icon,
            folder.name.clone(),
            Run::Browse(path),
        )
    }));
    (items, more)
}

/// What Tab makes of the path: the only folder that starts so, or what all those share.
fn complete(text: &str, folders: &[DirEntry]) -> Option<String> {
    let (parent, leaf) = split(text);
    let wanted = leaf.to_lowercase();
    let found = matching(folders, leaf);
    let mut starting = found
        .iter()
        .filter(|f| f.name.to_lowercase().starts_with(&wanted));
    let first = starting.next()?;
    let mut shared: Vec<char> = first.name.chars().collect();
    let mut alone = true;
    for folder in starting {
        alone = false;
        let same = shared.iter().zip(folder.name.chars());
        let same = same
            .take_while(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
            .count();
        shared.truncate(same);
    }
    let shared: String = shared.into_iter().collect();
    let done = format!("{}{shared}", slashed(parent));
    let done = if alone { slashed(&done) } else { done };
    (alone || shared.chars().count() > leaf.chars().count()).then_some(done)
}

// What Enter does

#[derive(Clone, Debug, PartialEq, Eq)]
enum Plan {
    Add { path: String },
    Create { parent: String, name: String },
    Clone { url: String, parent: String },
}

/// What happens to the folder of the field. `listing` is that of the folder it goes through.
fn plan(
    goal: &Goal,
    text: &str,
    project: Option<&str>,
    listing: &FolderListing,
) -> Result<Plan, &'static str> {
    let (parent, leaf) = split(text);
    let leaf = leaf.trim_end();
    let inside = absolute(parent, project).ok_or(NO_PROJECT.get())?;
    let exists = leaf.is_empty() || listing.folders.iter().any(|folder| folder.name == leaf);
    let whole = format!("{}{leaf}", slashed(&inside));
    match goal {
        Goal::Add if exists => Ok(Plan::Add { path: whole }),
        Goal::Add => match name_error(leaf) {
            Some(why) => Err(why),
            None => Ok(Plan::Create {
                parent: inside,
                name: leaf.to_owned(),
            }),
        },
        _ if !exists => Err(t!(
            "Choose a folder that exists.",
            "Choisissez un dossier existant."
        )),
        Goal::Create { name } => Ok(Plan::Create {
            parent: whole,
            name: name.clone(),
        }),
        Goal::Clone { url, .. } => Ok(Plan::Clone {
            url: url.clone(),
            parent: whole,
        }),
    }
}

const NO_PROJECT: Text = text!(
    "Relative paths require an active project.",
    "Les chemins relatifs demandent un projet actif."
);

/// The steps that only ask for a text.
pub fn next_goal(page: &super::Page, text: &str) -> Result<Goal, &'static str> {
    use super::Page;
    let text = text.trim();
    let clone = |url: &str| {
        let name = repository_name(url)?.to_owned();
        Some(Goal::Clone {
            url: url.to_owned(),
            name,
        })
    };
    match page {
        Page::Url => clone(text).ok_or(t!(
            "This is not the address of a repository, such as https://github.com/owner/name.",
            "Ce n’est pas l’adresse d’un dépôt, comme https://github.com/propriétaire/nom."
        )),
        Page::GitHub => github_url(text).and_then(|url| clone(&url)).ok_or(t!(
            "Enter the owner and the name of the repository, such as owner/name.",
            "Saisissez le propriétaire et le nom du dépôt, comme propriétaire/nom."
        )),
        _ => match name_error(text) {
            Some(why) => Err(why),
            None => Ok(Goal::Create {
                name: text.to_owned(),
            }),
        },
    }
}

// The folder being browsed

/// `Copy`. Lists the folder that the path of the field goes through.
#[derive(Clone, Copy)]
pub struct Browser {
    app: App,
    text: Signal<String>,
    /// Folder of the project on screen when the palette opened.
    project: StoredValue<Option<String>>,
    known: StoredValue<HashMap<String, FolderListing>>,
    listing: RwSignal<Option<FolderListing>>,
    is_loading: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    /// A project is being added.
    pub is_busy: RwSignal<bool>,
    /// The entries, and how many more there are. They stay until the next folder is known,
    /// so that the list never blinks.
    pub rows: Memo<(Vec<Item>, usize)>,
}

impl Browser {
    /// `text` is read as a path while `is_on`.
    pub fn new(app: App, text: Signal<String>, is_on: Signal<bool>) -> Self {
        let project = untrack(|| app.current_project().and_then(|id| app.shell.project(&id)));
        let listing = RwSignal::new(None::<FolderListing>);
        let is_loading = RwSignal::new(false);
        let rows = Memo::new(move |before: Option<&(Vec<Item>, usize)>| {
            if let Some(before) = before.filter(|_| is_loading.get()) {
                return before.clone();
            }
            let of = |listing: &FolderListing| text.with(|text| rows(text, listing));
            listing.with(|listing| listing.as_ref().map(of).unwrap_or_default())
        });
        let browser = Self {
            app,
            text,
            project: StoredValue::new(project.map(|project| project.path)),
            known: StoredValue::default(),
            listing,
            is_loading,
            error: RwSignal::new(None),
            is_busy: RwSignal::new(false),
            rows,
        };
        let folder = Memo::new(move |_| is_on.get().then(|| browser.folder()));
        Effect::new(move || match folder.get() {
            Some(Some(folder)) => browser.browse(folder),
            Some(None) => browser.show(Err(NO_PROJECT.get().to_owned())),
            None => {}
        });
        browser
    }

    /// The folder that the typed path goes through, absolute. Tracked.
    fn folder(self) -> Option<String> {
        let folder = self.text.with(|text| split(text).0.to_owned());
        self.project
            .with_value(|project| absolute(&folder, project.as_deref()))
    }

    fn show(self, found: Result<FolderListing, String>) {
        let (listing, error) = match found {
            Ok(listing) => (Some(listing), None),
            Err(error) => (None, Some(error)),
        };
        self.is_loading.set(false);
        self.listing.set(listing);
        self.error.set(error);
    }

    fn browse(self, folder: String) {
        if let Some(known) = self.known.with_value(|known| known.get(&folder).cloned()) {
            return self.show(Ok(known));
        }
        self.is_loading.set(true);
        let call = FoldersBrowse {
            path: Some(folder.clone()),
        };
        self.app.net.call_then(call, move |reply| {
            let still = self.is_busy.try_get_untracked().is_some()
                && untrack(|| self.folder()).as_ref() == Some(&folder);
            if let Ok(listing) = &reply {
                self.known
                    .try_update_value(|known| known.insert(folder, listing.clone()));
            }
            if still {
                self.show(reply.map_err(|error| error.message));
            }
        });
    }

    fn plan(self, goal: &Goal) -> Option<Result<Plan, &'static str>> {
        if self.is_loading.get() {
            return None;
        }
        self.listing.with(|listing| {
            let listing = listing.as_ref()?;
            let of = |text: &String| {
                self.project
                    .with_value(|project| plan(goal, text, project.as_deref(), listing))
            };
            Some(self.text.with(of))
        })
    }

    /// Whether Enter would do something.
    pub fn is_ready(self, goal: &Goal) -> bool {
        matches!(self.plan(goal), Some(Ok(_)))
    }

    pub fn action(self, goal: &Goal) -> &'static str {
        match (goal, self.plan(goal)) {
            (Goal::Add, Some(Ok(Plan::Create { .. }))) => t!("Create & Add", "Créer et ajouter"),
            (Goal::Add, _) => t!("Add", "Ajouter"),
            (Goal::Create { .. }, _) => t!("Create", "Créer"),
            (Goal::Clone { .. }, _) => t!("Clone", "Cloner"),
        }
    }

    /// What to say when no folder is listed, and whether it went wrong.
    pub fn note(self, goal: &Goal) -> (String, bool) {
        if self.is_loading.get() {
            return (
                t!("Loading folders...", "Chargement des dossiers…").into(),
                false,
            );
        }
        if let Some(error) = self.error.get() {
            return (error, true);
        }
        match self.plan(goal) {
            Some(Ok(Plan::Create { .. })) if *goal == Goal::Add => (
                t!(
                    "Press Enter to create this folder and add it as a project.",
                    "Appuyez sur Entrée pour créer ce dossier et l’ajouter comme projet."
                )
                .into(),
                false,
            ),
            Some(Ok(_)) => (
                t!("There are no folders here.", "Aucun dossier ici.").into(),
                false,
            ),
            Some(Err(why)) => (why.into(), true),
            None => (String::new(), false),
        }
    }

    pub fn complete(self) -> Option<String> {
        let listing = self.listing.read_untracked();
        let listing = listing
            .as_ref()
            .filter(|_| !self.is_loading.get_untracked())?;
        complete(&self.text.read_untracked(), &listing.folders)
    }

    /// The project about to be made: its name, and what is known of it.
    pub fn summary(self, goal: &Goal) -> Option<(String, String)> {
        let (name, start) = match goal {
            Goal::Add => return None,
            Goal::Create { name } => (name, t!("Creates", "Crée").to_owned()),
            Goal::Clone { url, name } => (name, tf!("{} into", "{} dans", shown_url(url))),
        };
        let folder = self.text.with(|text| slashed(text.trim()));
        Some((name.clone(), format!("{start} {folder}{name}")))
    }

    /// How far the clone is.
    pub fn progress(self, goal: &Goal) -> Option<String> {
        let Goal::Clone { url, .. } = goal else {
            return None;
        };
        let running = self.app.git.of(&GitTarget::Clone {
            url: shown_url(url),
        })?;
        Some(match running.detail {
            Some(detail) => format!("{} {detail}", running.label),
            None => running.label,
        })
    }

    /// Adds the project, then opens a thread in it.
    pub fn submit(self, goal: &Goal) {
        if self.is_busy.get_untracked() {
            return;
        }
        let Some(Ok(plan)) = untrack(|| self.plan(goal)) else {
            return;
        };
        self.is_busy.set(true);
        let app = self.app;
        let failed = if matches!(plan, Plan::Clone { .. }) {
            t!("Clone failed", "Échec du clonage")
        } else {
            t!("Failed to add project", "Impossible d’ajouter le projet")
        };
        spawn_local(async move {
            let is_clone = matches!(plan, Plan::Clone { .. });
            let added = match plan {
                Plan::Add { path } => app.net.call(ProjectAdd { path, trust: None }).await,
                Plan::Create { parent, name } => app.net.call(ProjectCreate { parent, name }).await,
                Plan::Clone { url, parent } => app.net.call(ProjectClone { url, parent }).await,
            };
            let added = match added {
                Err(RpcError {
                    untrusted: Some(folder),
                    ..
                }) => {
                    if !crate::trust::ask(app, std::slice::from_ref(&folder)).await {
                        let _ = self.is_busy.try_set(false);
                        if is_clone {
                            app.ui.toasts.info(tf!(
                                "Not added. The clone is in {}",
                                "Non ajouté. Le clone est dans {}",
                                folder.path
                            ));
                        }
                        return;
                    }
                    let trust = Some(folder.path.clone());
                    let path = folder.path;
                    app.net.call(ProjectAdd { path, trust }).await
                }
                added => added,
            };
            // The palette may have been closed meanwhile; a clone goes on without it.
            let is_open = self.is_busy.try_set(false).is_none();
            match added {
                Ok(project) if is_open => {
                    app.ui.close_overlay();
                    app.ui.nav_open.set(false);
                    let project = Some(project.id);
                    app.router.go(Route::New { project });
                }
                Ok(project) => {
                    app.ui
                        .toasts
                        .success(tf!("{} added", "{} ajouté", project.name));
                }
                Err(error) => {
                    app.ui.toasts.show(Toast::error(failed).text(error.message));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> DirEntry {
        DirEntry {
            name: name.into(),
            path: format!("/home/me/{name}"),
            is_dir: true,
            is_git: name == "app",
        }
    }

    fn listing(names: &[&str]) -> FolderListing {
        FolderListing {
            path: "/home/me".into(),
            parent: Some("/home".into()),
            folders: names.iter().map(|name| folder(name)).collect(),
        }
    }

    fn titles(text: &str, names: &[&str]) -> Vec<String> {
        let (items, _) = rows(text, &listing(names));
        items.into_iter().map(|item| item.title).collect()
    }

    #[test]
    fn a_path_is_the_folder_it_goes_through_and_a_beginning() {
        for (text, parts) in [
            ("", ("", "")),
            ("~", ("~", "")),
            ("~/", ("~/", "")),
            ("~/co", ("~/", "co")),
            ("/", ("/", "")),
            ("/srv", ("/", "srv")),
            ("/srv/..", ("/srv/..", "")),
            ("/srv/.", ("/srv/", ".")),
            ("../é", ("../", "é")),
            ("app", ("", "app")),
            (" ~/a", ("~/", "a")),
            (r"/a\b", ("/", r"a\b")),
            (r"C:\", (r"C:\", "")),
            (r"C:\Users\é", (r"C:\Users\", "é")),
            (r"C:\Users\..", (r"C:\Users\..", "")),
        ] {
            assert_eq!(split(text), parts, "{text:?}");
        }
    }

    #[test]
    fn a_whole_path_pasted_after_the_home_folder_is_that_path() {
        for (text, meant) in [
            ("~//tmp/x", "/tmp/x"),
            ("~//", "/"),
            ("~/~/x", "~/x"),
            ("~/~//x", "/x"),
            (r"~/C:\x", r"C:\x"),
            ("~/", "~/"),
            ("~/a//b", "~/a//b"),
            ("~/~x", "~/~x"),
            ("/srv/~//x", "/srv/~//x"),
            ("", ""),
        ] {
            assert_eq!(rooted(text), meant, "{text:?}");
        }
    }

    #[test]
    fn what_looks_like_a_path_is_browsed() {
        assert!(
            ["~", "~/x", "/", "./", "../a", r"C:\", "d:/x"]
                .iter()
                .all(|text| is_path(text))
        );
        assert!(
            ["", "a/b", "~x", ".", "..", "fix /login"]
                .iter()
                .all(|text| !is_path(text))
        );
    }

    #[test]
    fn relative_paths_start_from_the_project() {
        assert_eq!(absolute("../x", Some("/srv/app")).unwrap(), "/srv/app/../x");
        assert_eq!(absolute("", Some("/")).unwrap(), "/");
        assert_eq!(absolute("~/x", None).unwrap(), "~/x");
        assert_eq!(absolute(r"C:\x", None).unwrap(), r"C:\x");
        assert_eq!(absolute("x", Some(r"C:\app")).unwrap(), r"C:\app\x");
        assert_eq!(absolute("x", None), None);
    }

    #[test]
    fn hidden_folders_show_when_asked_for_and_beginnings_come_first() {
        let names = ["app", "my-app", "web", ".config"];
        assert_eq!(titles("~/", &names), ["..", "app", "my-app", "web"]);
        assert_eq!(titles("~/APP", &names), ["app", "my-app"]);
        assert_eq!(titles("~/.", &names), [".config"]);
        assert_eq!(titles("~/.c", &names), [".config"]);
        assert!(titles("~/zzz", &names).is_empty());
    }

    #[test]
    fn long_lists_are_cut_and_say_by_how_much() {
        let names: Vec<String> = (0..=MOST_FOLDERS).map(|at| format!("f{at}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(rows("~/f", &listing(&names)).1, 1);
        assert_eq!(rows("~/f", &listing(&names[1..])).1, 0);
    }

    #[test]
    fn a_folder_opens_where_the_path_was() {
        let (items, _) = rows("~/a", &listing(&["app"]));
        assert_eq!(items[0].run, Run::Browse("~/app/".into()));
        let (items, _) = rows("~", &listing(&["app"]));
        assert_eq!(items[0].run, Run::Browse("/home/".into()));
        assert_eq!(items[1].run, Run::Browse("~/app/".into()));
        let (items, _) = rows(r"C:\Users\", &listing(&["me"]));
        assert_eq!(items[1].run, Run::Browse(r"C:\Users\me\".into()));
        let (items, _) = rows("/", &listing(&[r"C:\"]));
        assert_eq!(items[1].run, Run::Browse(r"C:\".into()));
    }

    #[test]
    fn tab_goes_as_far_as_the_folders_agree() {
        let folders: Vec<DirEntry> = ["code", "Codex", "docs"].map(folder).into();
        assert_eq!(complete("~/d", &folders).as_deref(), Some("~/docs/"));
        assert_eq!(complete(r"C:\d", &folders).as_deref(), Some(r"C:\docs\"));
        assert_eq!(complete("~/c", &folders).as_deref(), Some("~/code"));
        assert_eq!(complete("~/code", &folders), None, "both still fit");
        assert_eq!(complete("~/z", &folders), None);
        assert_eq!(complete("~/", &[]), None);
        let accents: Vec<DirEntry> = ["été", "étang"].map(folder).into();
        assert_eq!(complete("/é", &accents).as_deref(), Some("/ét"));
    }

    #[test]
    fn enter_adds_what_exists_and_creates_the_rest() {
        let plan = |goal: &Goal, text: &str| super::plan(goal, text, None, &listing(&["app"]));
        let add = |path: &str| Ok(Plan::Add { path: path.into() });
        assert_eq!(plan(&Goal::Add, "~/app"), add("~/app"));
        assert_eq!(plan(&Goal::Add, "~/app/"), add("~/app/"));
        assert_eq!(plan(&Goal::Add, "~"), add("~/"));
        let create = Plan::Create {
            parent: "~/".into(),
            name: "new".into(),
        };
        assert_eq!(plan(&Goal::Add, "~/new "), Ok(create));
        assert_eq!(plan(&Goal::Add, "new"), Err(NO_PROJECT.get()));

        let goal = Goal::Create {
            name: "shop".into(),
        };
        let create = Plan::Create {
            parent: "~/app".into(),
            name: "shop".into(),
        };
        assert_eq!(plan(&goal, "~/app"), Ok(create));
        assert!(plan(&goal, "~/none").is_err());
    }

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
    fn github_repositories_go_by_owner_and_name() {
        let url = Some("https://github.com/owner/app.git".to_owned());
        for text in [
            "owner/app",
            " owner/app/ ",
            "github.com/owner/app",
            "owner/app.git",
        ] {
            assert_eq!(github_url(text), url, "{text}");
        }
        let whole = "https://github.com/owner/app";
        assert_eq!(github_url(whole).as_deref(), Some(whole));
        for bad in [
            "", "app", "/app", "owner/", "a/b/c", "a b/c", "../..", "https://",
        ] {
            assert_eq!(github_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn project_names_are_one_path_segment() {
        for bad in ["", ".", "..", "a/b", r"a\b"] {
            assert!(name_error(bad).is_some(), "{bad}");
        }
        for good in ["app", ".config", "my app", "é"] {
            assert_eq!(name_error(good), None, "{good}");
        }
    }

    #[test]
    fn a_password_in_an_address_is_not_shown() {
        assert_eq!(shown_url("https://me:key@host/a"), "https://host/a");
        assert_eq!(shown_url("https://host/a@b"), "https://host/a@b");
        assert_eq!(shown_url("git@host:a"), "git@host:a");
        assert_eq!(shown_url("https://me@"), "https://");
    }
}
