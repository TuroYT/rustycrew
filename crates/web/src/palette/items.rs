//! What the palette lists: actions, threads, projects and settings, at rest and for a query.

use super::Page;
use super::score::{Match, Query, STRONG, find, use_factor};
use crate::app::App;
use crate::clock;
use crate::commands::{CATALOG, Commands, Spec};
use crate::fleet::rows::{Glimpse, Threads};
use crate::new_thread::project_of;
use crate::phone::share::Target;
use crate::prefs::{Palette, PrefsData, Theme};
use crate::settings::index::{self, Entry};
use crate::state::sidebar::folders;
use crate::ui::{Brand, Icon};
use leptos::prelude::*;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::{MessageHit, SearchHit};
use rustycrew_proto::*;
use std::cmp::Reverse;
use std::collections::BTreeSet;

/// Threads listed before anything is typed.
const RECENT: usize = 12;
/// Fewer where projects are listed below, so that these are in sight on a phone.
const RECENT_TO_SHARE: usize = 3;
const MOST_SUGGESTIONS: usize = 3;
const MOST_THREADS: usize = 20;
/// Projects listed next to threads that match too.
const MOST_PROJECTS: usize = 3;
const MOST_ELSEWHERE: usize = 10;
const MOST_SETTINGS: usize = 3;
const MOST_MESSAGES: usize = 10;
/// How many entries keep a count of their uses.
const MOST_COUNTED: usize = 300;

/// What choosing an entry does.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Command(&'static str),
    /// Goes one step further, with the field empty.
    Page(Page),
    Thread(ThreadId),
    /// A thread of another machine.
    Elsewhere(String, ThreadId),
    /// Opens a thread where a message holds the words.
    Message(ThreadId, String),
    NewThread(ProjectId),
    /// Opens the last thread of a project, or a new one.
    Project(ProjectId),
    PinProject(ProjectId),
    ProjectSettings,
    CopyLink(ThreadId),
    Restart(ThreadId),
    FolderMode,
    Theme(Theme),
    Palette(Palette),
    Setting(&'static str),
    /// A command of a project, in a terminal.
    Script(ProjectId, String),
    /// Puts what another app shared in a message.
    Share(Target),
    /// Writes this path in the field.
    Browse(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keys {
    Of(&'static str),
    /// The nth entry of the page, from 0.
    Nth(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    Icon(Icon),
    Brand(Brand),
    Project(ProjectId),
}

/// The second line of an entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Below {
    #[default]
    None,
    Text(String),
    /// Text of a message, whose words are marked.
    Excerpt(String),
    /// Where the thread works, and how it goes.
    Thread(ThreadId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Names the entry in the count of uses. Unique in a list.
    pub key: String,
    pub picture: Picture,
    pub title: String,
    /// Character from which the title is a name.
    pub name_from: Option<usize>,
    /// Characters of the title that matched.
    pub chars: Vec<usize>,
    pub keywords: Vec<String>,
    /// Quieter, after the title.
    pub detail: String,
    pub below: Below,
    pub keys: Option<Keys>,
    /// The theme or the mode in use.
    pub current: bool,
    /// Factor from the use made of it.
    pub weight: f32,
    pub run: Run,
}

impl Item {
    pub fn new(key: impl Into<String>, icon: Icon, title: impl Into<String>, run: Run) -> Self {
        Self {
            key: key.into(),
            picture: Picture::Icon(icon),
            title: title.into(),
            name_from: None,
            chars: Vec::new(),
            keywords: Vec::new(),
            detail: String::new(),
            below: Below::None,
            keys: None,
            current: false,
            weight: 1.0,
            run,
        }
    }

    pub fn words(mut self, words: &str) -> Self {
        self.keywords
            .extend(words.split(',').map(|word| word.trim().to_owned()));
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn below(mut self, text: impl Into<String>) -> Self {
        self.below = Below::Text(text.into());
        self
    }

    fn of_project(mut self, project: &Project) -> Self {
        self.picture = Picture::Project(project.id.clone());
        self.keywords.push(project.path.clone());
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: &'static str,
    pub items: Vec<Item>,
}

fn group(name: &'static str, items: Vec<Item>) -> Option<Group> {
    (!items.is_empty()).then_some(Group { name, items })
}

/// What the palette can offer, gathered when it opens so that nothing moves meanwhile.
pub struct Sources {
    /// Listed at rest.
    actions: Vec<Item>,
    /// The other commands and the scripts of the projects, found by typing only.
    more: Vec<Item>,
    /// By last use.
    threads: Vec<Item>,
    /// Threads of the other machines by last use, found by typing only.
    elsewhere: Vec<Item>,
    open: Option<ThreadId>,
    projects: Vec<Item>,
    new_in: Vec<Item>,
    themes: Vec<Item>,
    appearance: Vec<Item>,
}

fn count(prefs: &PrefsData, key: &str) -> u32 {
    prefs.palette_opens.get(key).copied().unwrap_or(0)
}

/// Remembers that an entry was chosen, and forgets the least used past a number of them.
pub fn count_use(prefs: &mut PrefsData, key: &str) {
    let uses = prefs.palette_opens.entry(key.to_owned()).or_default();
    *uses = uses.saturating_add(1);
    while prefs.palette_opens.len() > MOST_COUNTED {
        let others = prefs
            .palette_opens
            .iter()
            .filter(|(other, _)| *other != key);
        let Some(least) = others
            .min_by_key(|(_, uses)| **uses)
            .map(|(key, _)| key.clone())
        else {
            break;
        };
        prefs.palette_opens.remove(&least);
    }
}

pub fn thread_key(id: &ThreadId) -> String {
    format!("thread:{id}")
}

fn thread_item(thread: &Thread, project: Option<&Project>, opens: u32, now: Millis) -> Item {
    let key = thread_key(&thread.id);
    let run = Run::Thread(thread.id.clone());
    let mut item = Item::new(key, Icon::MessageSquare, thread.title.clone(), run);
    item.below = Below::Thread(thread.id.clone());
    item.keywords
        .extend(project.map(|project| project.name.clone()));
    item.keywords.extend(thread.workspace.branch.clone());
    item.keywords.extend(
        thread
            .pull_request
            .as_ref()
            .map(|pr| format!("#{}", pr.number)),
    );
    let age = now.saturating_sub(thread.last_activity_at);
    item.weight = use_factor(age, opens, thread.pinned, thread.settled_at.is_some());
    item
}

/// The threads of another machine.
fn elsewhere(threads: &Threads, now: Millis) -> Vec<Item> {
    let item = |glimpse: &Glimpse| {
        let machine = &threads.machine;
        let key = format!("elsewhere:{machine}:{}", glimpse.id);
        let run = Run::Elsewhere(machine.clone(), glimpse.id.clone());
        let mut item = Item::new(key, Icon::Laptop, glimpse.title.clone(), run);
        item.below = Below::Text(match glimpse.project.is_empty() {
            true => threads.name.clone(),
            false => format!("{} · {}", threads.name, glimpse.project),
        });
        item.keywords = vec![threads.name.clone(), glimpse.project.clone()];
        item.keywords.extend(glimpse.branch.clone());
        item.keywords
            .extend(glimpse.pr.map(|number| format!("#{number}")));
        let age = now.saturating_sub(glimpse.at);
        item.weight = use_factor(age, 0, false, glimpse.settled);
        item
    };
    threads.glimpses.iter().map(item).collect()
}

/// The commands that the palette opens itself or lists under another name.
fn is_listed_apart(spec: &Spec) -> bool {
    spec.id == "palette.open" || spec.id == "theme.choose" || spec.id.starts_with("thread.jump.")
}

pub fn themes(prefs: &PrefsData, dark: bool) -> Vec<Item> {
    let item = |&palette: &Palette| {
        let key = format!("theme:{palette:?}");
        let mut item = Item::new(key, Icon::Palette, palette.label(), Run::Palette(palette));
        item.current = prefs.palette(dark) == palette;
        item.words(t!(
            "theme, colors, appearance",
            "thème, couleurs, apparence, theme, colors, appearance"
        ))
    };
    Palette::ALL.iter().map(item).collect()
}

fn appearance(prefs: &PrefsData) -> Vec<Item> {
    let item = |&theme: &Theme| {
        let icon = match theme {
            Theme::System => Icon::Monitor,
            Theme::Light => Icon::Sun,
            Theme::Dark => Icon::Moon,
        };
        let key = format!("appearance:{theme:?}");
        let mut item = Item::new(key, icon, theme.label(), Run::Theme(theme));
        item.current = prefs.theme == theme;
        item.words(t!(
            "appearance, mode, color scheme",
            "apparence, mode, jeu de couleurs, appearance, mode, color scheme"
        ))
    };
    Theme::ALL.iter().map(item).collect()
}

/// The ways to add a project.
fn add_project() -> Vec<Item> {
    use super::add_project::Goal;
    let page = |key: &str, icon, title: &str, page| Item::new(key, icon, title, Run::Page(page));
    let mut github = page(
        "add:github",
        Icon::Link,
        t!("GitHub repository", "Dépôt GitHub"),
        Page::GitHub,
    )
    .below(t!(
        "Clone from its owner and name",
        "Cloner à partir du propriétaire et du nom"
    ))
    .words(t!(
        "clone, remote, repository, repo, git, github",
        "cloner, distant, dépôt, clone, remote, repository, repo, git, github"
    ));
    github.picture = Picture::Brand(Brand::GitHub);
    vec![
        page(
            "add:folder",
            Icon::FolderPlus,
            t!("Local folder", "Dossier local"),
            Page::Folder(Goal::Add),
        )
        .below(t!(
            "Browse a folder on disk",
            "Parcourir un dossier du disque"
        ))
        .words(t!(
            "local, folder, directory, browse, existing",
            "dossier, répertoire, parcourir, existant, local, folder, directory, browse, existing"
        )),
        page(
            "add:new",
            Icon::FolderGit2,
            t!("New project", "Nouveau projet"),
            Page::Name,
        )
        .below(t!(
            "Start a new Git repository from a name",
            "Créer un dépôt Git à partir d’un nom"
        ))
        .words(t!(
            "new project, create, empty, repository, git init",
            "nouveau projet, créer, vide, dépôt, new project, create, empty, repository, git init"
        )),
        page("add:url", Icon::Link, t!("Git URL", "URL Git"), Page::Url)
            .below(t!(
                "Clone from a remote URL",
                "Cloner à partir d’une URL distante"
            ))
            .words(t!(
                "clone, remote, repository, repo, git, ssh, https",
                "cloner, distant, dépôt, clone, remote, repository, repo, git, ssh, https"
            )),
        github,
    ]
}

/// What the actions at rest depend on.
struct Here<'a> {
    commands: &'a Commands,
    full_access: bool,
    folder_mode: bool,
    project: Option<&'a Project>,
    thread: Option<&'a ThreadId>,
}

fn actions(here: &Here<'_>) -> Vec<Item> {
    let command = |id: &'static str, icon, title: &str, words: &str| {
        here.commands.answers(id).then(|| {
            let mut item = Item::new(format!("command:{id}"), icon, title, Run::Command(id));
            item.keys = Some(Keys::Of(id));
            item.words(words)
        })
    };
    let page = |key: &str, icon, title: &str, page, words: &str, keys: Option<&'static str>| {
        let mut item = Item::new(key, icon, title, Run::Page(page)).words(words);
        item.keys = keys.map(Keys::Of);
        item
    };
    let full = here.full_access;
    let new_here = here.project.filter(|_| full).map(|project| {
        let run = Run::NewThread(project.id.clone());
        let start = t!("New thread in ", "Nouveau fil dans ");
        let mut item = Item::new(
            "new-here",
            Icon::SquarePen,
            format!("{start}{}", project.name),
            run,
        );
        item.name_from = Some(start.chars().count());
        item.keys = Some(Keys::Of("thread.new_here"));
        item.words(t!(
            "new thread, chat, create, draft",
            "nouveau fil, discussion, créer, brouillon, new thread, chat, create, draft"
        ))
    });
    let new_in = full.then(|| {
        page(
            "new-in",
            Icon::SquarePen,
            t!("New thread in...", "Nouveau fil dans…"),
            Page::NewThread,
            t!(
                "new thread, project, pick, choose, select",
                "nouveau fil, projet, choisir, new thread, project, pick, choose, select"
            ),
            Some("thread.new"),
        )
    });
    let without = full.then(|| {
        command(
            "thread.new_without_project",
            Icon::MessageSquareDashed,
            t!("New thread without a project", "Nouveau fil sans projet"),
            t!("new thread, no project, scratch, chat, question", "nouveau fil, sans projet, discussion, question, new thread, no project, scratch, chat, question"),
        )
    });
    let copy_link = here.thread.map(|id| {
        Item::new(
            "copy-link",
            Icon::Link,
            t!("Copy thread link", "Copier le lien du fil"),
            Run::CopyLink(id.clone()),
        )
        .words(t!(
            "copy, share, link, url, thread",
            "copier, partager, lien, fil, copy, share, link, url, thread"
        ))
    });
    let restart = here.thread.filter(|_| full).map(|id| {
        Item::new(
            "restart",
            Icon::RotateCcw,
            t!("Restart agent session", "Redémarrer la session de l’agent"),
            Run::Restart(id.clone()),
        )
        .words(t!("restart, reset, reload, agent, session, skills, plugins, mcp", "redémarrer, relancer, recharger, restart, reset, reload, agent, session, skills, plugins, mcp"))
    });
    let new_project = full.then(|| {
        page(
            "new-project",
            Icon::FolderGit2,
            t!("New project", "Nouveau projet"),
            Page::Name,
            t!("new project, create project, empty, repository, repo, git init", "nouveau projet, créer un projet, vide, dépôt, new project, create project, empty, repository, repo, git init"),
            None,
        )
    });
    let add = full.then(|| {
        page(
            "add-project",
            Icon::FolderPlus,
            common::ADD_PROJECT.get(),
            Page::AddProject,
            t!("add project, open, folder, directory, browse, clone, repository, git url, github", "ajouter un projet, ouvrir, dossier, répertoire, parcourir, cloner, dépôt, add project, open, folder, directory, browse, clone, repository, git url, github"),
            None,
        )
    });
    let boring = if here.folder_mode {
        t!(
            "Turn off boring sidebar",
            "Désactiver la barre latérale sobre"
        )
    } else {
        t!("Turn on boring sidebar", "Activer la barre latérale sobre")
    };
    let boring = Item::new("folder-mode", Icon::Folder, boring, Run::FolderMode)
        .words(t!("toggle boring sidebar, projects, folders, list, classic", "barre latérale sobre, projets, dossiers, liste, classique, toggle boring sidebar, projects, folders, list, classic"));
    let pin = here.project.filter(|_| full).map(|project| {
        let (icon, title) = if project.pinned {
            (Icon::PinOff, t!("Unpin project", "Désépingler le projet"))
        } else {
            (Icon::Pin, t!("Pin project", "Épingler le projet"))
        };
        Item::new(
            "pin-project",
            icon,
            title,
            Run::PinProject(project.id.clone()),
        )
        .detail(project.name.clone())
        .words(t!(
            "pin, unpin, project, favorite",
            "épingler, désépingler, projet, favori, pin, unpin, project, favorite"
        ))
    });
    let settings = here.project.map(|project| {
        Item::new(
            "project-settings",
            Icon::Folder,
            common::PROJECT_SETTINGS.get(),
            Run::ProjectSettings,
        )
        .detail(project.name.clone())
        .words(t!("project, settings, configure, scripts, model, name", "projet, réglages, configurer, modèle, nom, project, settings, configure, scripts, model, name"))
    });
    let next = command(
        "area.next",
        Icon::Monitor,
        t!("Focus Next Workspace Area", "Aller à la zone suivante"),
        t!(
            "accessibility, navigation, focus, F6",
            "accessibilité, accessibility, navigation, focus, F6"
        ),
    );
    let previous = command(
        "area.previous",
        Icon::Monitor,
        t!(
            "Focus Previous Workspace Area",
            "Aller à la zone précédente"
        ),
        t!(
            "accessibility, navigation, focus, F6",
            "accessibilité, accessibility, navigation, focus, F6"
        ),
    );
    [
        new_here,
        new_in,
        without.flatten(),
        command(
            "thread.find",
            Icon::TextSearch,
            t!("Find in current thread", "Rechercher dans ce fil"),
            t!("find, search, messages, plans", "rechercher, chercher, messages, plans, find, search, messages, plans"),
        ),
        copy_link,
        restart,
        command(
            "files.go",
            Icon::FileSearch,
            t!("Go to file", "Aller au fichier"),
            t!("open file, file picker, find file, quick open", "ouvrir un fichier, trouver un fichier, open file, file picker, find file, quick open"),
        ),
        command(
            "project.search",
            Icon::TextSearch,
            t!("Search project contents", "Rechercher dans le projet"),
            t!("search project, find in files, grep, content search, text search", "chercher dans les fichiers, recherche de texte, search project, find in files, grep, content search, text search"),
        ),
        new_project,
        command(
            "sessions.import",
            Icon::History,
            t!("Import Claude sessions", "Importer des sessions Claude"),
            t!("import, past sessions, history, conversations, threads, resume, continue, terminal, codex, claude code", "importer, anciennes sessions, historique, fils, reprendre, import, past sessions, history, conversations, threads, resume, continue, terminal, codex, claude code"),
        ),
        add,
        Some(boring),
        command(
            "pull_requests.open",
            Icon::GitPullRequestArrow,
            t!("Open pull requests", "Ouvrir les pull requests"),
            t!("pull requests, prs, review, github, merge", "relecture, fusion, pull requests, prs, review, github, merge"),
        ),
        command(
            "usage.open",
            Icon::ChartNoAxesColumn,
            t!("Open usage", "Ouvrir l’utilisation"),
            t!("usage, tokens, cost, spend, limits, stats, analytics", "utilisation, consommation, coût, dépenses, limites, statistiques, usage, tokens, cost, spend, limits, stats, analytics"),
        ),
        next,
        previous,
        command(
            "settings.open",
            Icon::Settings,
            t!("Open settings", "Ouvrir les réglages"),
            t!("settings, preferences, configuration, keybindings", "réglages, préférences, raccourcis, settings, preferences, configuration, keybindings"),
        ),
        Some(page(
            "theme",
            Icon::Palette,
            t!("Change theme", "Changer de thème"),
            Page::Themes,
            t!("appearance, colors, palette", "apparence, couleurs, palette, appearance, colors, palette"),
            Some("theme.choose"),
        )),
        Some(page(
            "appearance",
            Icon::Monitor,
            t!("Change appearance", "Changer d’apparence"),
            Page::Appearance,
            t!("light, dark, system, mode, toggle", "clair, sombre, système, mode, basculer, light, dark, system, mode, toggle"),
            Some("theme.next"),
        )),
        pin,
        settings,
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The other commands that would do something now.
fn other_commands(commands: &Commands, actions: &[Item]) -> Vec<Item> {
    let listed = |spec: &Spec| {
        actions
            .iter()
            .any(|item| item.keys == Some(Keys::Of(spec.id)))
    };
    CATALOG
        .iter()
        .filter(|spec| commands.answers(spec.id) && !is_listed_apart(spec) && !listed(spec))
        .map(|spec| {
            let key = format!("command:{}", spec.id);
            let title = spec.title.get();
            let mut item = Item::new(key, Icon::Command, title, Run::Command(spec.id));
            item.keys = Some(Keys::Of(spec.id));
            item.keywords.push(spec.group.get().to_owned());
            item
        })
        .collect()
}

fn scripts(projects: &[Project], mac: bool) -> impl Iterator<Item = Item> {
    let each = projects
        .iter()
        .flat_map(|project| project.actions.iter().map(move |a| (project, a)));
    each.map(move |(project, action)| {
        let run = Run::Script(project.id.clone(), action.command.clone());
        let key = format!("script:{}:{}", project.id, action.name);
        let item = Item::new(
            key,
            crate::actions::icon(action.icon),
            tf!("Run {}", "Lancer {}", action.name),
            run,
        );
        let detail = match crate::actions::keys_label(action, mac) {
            Some(keys) => format!("{} · {keys}", project.name),
            None => project.name.clone(),
        };
        let mut item = item.detail(detail).words("script");
        item.keywords
            .extend([project.name.clone(), action.command.clone()]);
        item
    })
}

fn new_in(projects: &[Project], current: Option<&ProjectId>) -> Vec<Item> {
    let mut ordered: Vec<&Project> = projects.iter().collect();
    ordered.sort_by_key(|project| Some(&project.id) != current);
    let item = |(at, project): (usize, &Project)| {
        let key = format!("new-in:{}", project.id);
        let run = Run::NewThread(project.id.clone());
        let mut item = Item::new(key, Icon::Folder, project.name.clone(), run).of_project(project);
        item.below = Below::Text(project.path.clone());
        item.keys = (at < 9).then_some(Keys::Nth(at));
        item
    };
    ordered.into_iter().enumerate().map(item).collect()
}

/// Last in the list of projects to start a thread in.
fn no_project() -> Item {
    let run = Run::Command("thread.new_without_project");
    let mut item = Item::new(
        "new-in:none",
        Icon::MessageSquareDashed,
        t!("No project", "Aucun projet"),
        run,
    );
    item.below = Below::Text(
        t!(
            "Start in a folder of its own",
            "Démarrer dans un dossier à part"
        )
        .into(),
    );
    item
}

/// The same entry, to put something in its message.
fn to_share(item: &Item) -> Item {
    let target = match &item.run {
        Run::Thread(id) => Target::Thread(id.clone()),
        Run::NewThread(id) => Target::New(Some(id.clone())),
        _ => Target::New(None),
    };
    Item {
        keys: None,
        run: Run::Share(target),
        ..item.clone()
    }
}

impl Sources {
    /// Everything as it is now. Tracks nothing.
    pub fn gather(app: App, dark: bool) -> Self {
        untrack(|| Self::now(app, dark))
    }

    fn now(app: App, dark: bool) -> Self {
        let mut threads: Vec<Thread> = app.shell.threads.with(|threads| {
            let all = threads.values().map(|thread| thread.get());
            // A side conversation is found in its thread.
            all.filter(|thread| thread.archived_at.is_none() && !thread.is_side())
                .collect()
        });
        threads.sort_by_key(|thread| Reverse(thread.last_activity_at));
        let ids: Vec<ThreadId> = threads.iter().map(|thread| thread.id.clone()).collect();
        let known = app.shell.projects.get();
        let last = |id: &ThreadId| {
            let thread = threads.iter().find(|thread| thread.id == *id);
            thread.map(|thread| (thread.project_id.clone(), thread.last_activity_at))
        };
        let open = app.current_thread();
        // The new thread on screen has a project, even when its address names none.
        let project = project_of(app, app.current_project().as_ref()).map(|project| project.id);
        let full_access = app.shell.full_access();
        let now = clock::now();
        app.prefs.with(|prefs| {
            let order = folders(&known, &ids, last, &BTreeSet::new(), prefs.project_order);
            let by_id = |id: &ProjectId| known.iter().find(|project| project.id == *id);
            let projects: Vec<Project> = order
                .iter()
                .filter_map(|folder| by_id(&folder.id))
                .cloned()
                .collect();
            let actions = actions(&Here {
                commands: &app.commands,
                full_access,
                folder_mode: prefs.folder_mode,
                project: project.as_ref().and_then(by_id),
                thread: open.as_ref().map(|thread| &thread.id),
            });
            let mut more = other_commands(&app.commands, &actions);
            let (mut new_threads, mut opened) = (Vec::new(), Vec::new());
            if full_access {
                more.extend(scripts(&projects, app.commands.is_mac()));
                new_threads = new_in(&projects, project.as_ref());
            }
            for project in &projects {
                let key = format!("project:{}", project.id);
                let run = Run::Project(project.id.clone());
                let item = Item::new(key, Icon::Folder, project.name.clone(), run);
                opened.push(item.detail(project.path.clone()).of_project(project));
            }
            let mut sources = Self {
                actions,
                more,
                threads: threads
                    .iter()
                    .map(|thread| {
                        let opens = count(prefs, &thread_key(&thread.id));
                        thread_item(thread, by_id(&thread.project_id), opens, now)
                    })
                    .collect(),
                elsewhere: crate::fleet::get().map_or_else(Vec::new, |fleet| {
                    let others = fleet.elsewhere();
                    others.iter().flat_map(|one| elsewhere(one, now)).collect()
                }),
                open: open.map(|thread| thread.id),
                projects: opened,
                new_in: new_threads,
                themes: themes(prefs, dark),
                appearance: appearance(prefs),
            };
            sources.weigh(prefs);
            sources
        })
    }

    /// What is chosen often comes first. Threads are weighed already.
    fn weigh(&mut self, prefs: &PrefsData) {
        let lists = [
            &mut self.actions,
            &mut self.more,
            &mut self.projects,
            &mut self.new_in,
            &mut self.themes,
            &mut self.appearance,
        ];
        for item in lists.into_iter().flatten() {
            // As old as can be: only the count matters.
            item.weight = use_factor(Millis::MAX, count(prefs, &item.key), false, false);
        }
    }

    /// The list of a page for what is typed.
    pub fn list(&self, page: &Page, text: &str, hits: &[SearchHit]) -> Vec<Group> {
        let (name, items) = match page {
            Page::Root => return self.root(text, hits),
            Page::Share => return self.share(text),
            Page::NewThread => {
                let mut items = self.new_in.clone();
                items.push(no_project());
                (common::PROJECTS.get(), items)
            }
            Page::Themes => (t!("Change theme", "Changer de thème"), self.themes.clone()),
            Page::Appearance => (
                t!("Change appearance", "Changer d’apparence"),
                self.appearance.clone(),
            ),
            Page::AddProject => (common::ADD_PROJECT.get(), add_project()),
            // These have lists of their own, or none.
            Page::Name | Page::Url | Page::GitHub | Page::Folder(_) => return Vec::new(),
        };
        let query = Query::new(text);
        if query.is_empty() {
            return group(name, items).into_iter().collect();
        }
        let found = [false, true]
            .into_iter()
            .find_map(|typos| group(name, ranked(&query, &items, typos).items));
        match found {
            Some(found) => vec![found],
            None => self.root(text, hits),
        }
    }

    /// The messages that can take what another app shared: of a thread, or of a new one.
    fn share(&self, text: &str) -> Vec<Group> {
        let threads = self.threads.iter().map(to_share).collect::<Vec<_>>();
        let without = no_project();
        let new_in = self.new_in.iter().chain([&without]).map(to_share);
        let new_in = new_in.collect::<Vec<_>>();
        let query = Query::new(text);
        let groups = |threads, new_in| {
            let groups = [
                group(t!("Threads", "Fils"), threads),
                group(t!("New thread in", "Nouveau fil dans"), new_in),
            ];
            groups.into_iter().flatten().collect::<Vec<_>>()
        };
        if query.is_empty() {
            let recent = threads.into_iter().take(RECENT_TO_SHARE).collect();
            return groups(recent, new_in);
        }
        let found = |typos| {
            let mut threads = ranked(&query, &threads, typos).items;
            threads.truncate(MOST_THREADS);
            groups(threads, ranked(&query, &new_in, typos).items)
        };
        let exact = found(false);
        if exact.is_empty() { found(true) } else { exact }
    }

    fn root(&self, text: &str, hits: &[SearchHit]) -> Vec<Group> {
        if let Some(rest) = text.trim_start().strip_prefix('>') {
            let all: Vec<Item> = self.actions.iter().chain(&self.more).cloned().collect();
            let query = Query::new(rest);
            let items = if query.is_empty() {
                all
            } else {
                Some(ranked(&query, &all, false).items)
                    .filter(|items| !items.is_empty())
                    .unwrap_or_else(|| ranked(&query, &all, true).items)
            };
            return group(common::ACTIONS.get(), items).into_iter().collect();
        }
        let query = Query::new(text);
        if query.is_empty() {
            let recent = self.threads.iter().filter(|item| match &item.run {
                Run::Thread(id) => Some(id) != self.open.as_ref(),
                _ => true,
            });
            let recent = recent.take(RECENT).cloned().collect();
            let groups = [
                group(common::ACTIONS.get(), self.actions.clone()),
                group(t!("Recent Threads", "Fils récents"), recent),
            ];
            return groups.into_iter().flatten().collect();
        }
        let mut found = self.search(&query, text, false);
        if !found.iter().any(|(best, _)| *best >= STRONG) {
            found = self.search(&query, text, true);
        }
        found.sort_by(|(a, _), (b, _)| b.total_cmp(a));
        let messages = messages(text, hits);
        found
            .into_iter()
            .map(|(_, group)| group)
            .chain(group(t!("In messages", "Dans les messages"), messages))
            .collect()
    }

    /// Each group that has something, with the quality of its best match.
    fn search(&self, query: &Query, text: &str, typos: bool) -> Vec<(f32, Group)> {
        let actions: Vec<Item> = self.actions.iter().chain(&self.more).cloned().collect();
        let steps = |start: &str, items: &[Item]| -> Vec<Item> {
            items
                .iter()
                .map(|item| {
                    let mut item = item.clone();
                    item.title = format!("{start}{}", item.title);
                    item.name_from = Some(start.chars().count());
                    item.keys = None;
                    item
                })
                .collect()
        };
        let mut suggestions = steps(t!("New thread in ", "Nouveau fil dans "), &self.new_in);
        suggestions.extend(steps(t!("Theme: ", "Thème : "), &self.themes));
        suggestions.extend(steps(t!("Appearance: ", "Apparence : "), &self.appearance));
        let threads = ranked(query, &self.threads, typos);
        let projects = ranked(query, &self.projects, typos);
        let most = if threads.items.is_empty() {
            projects.items.len()
        } else {
            MOST_PROJECTS
        };
        let groups = [
            (common::ACTIONS.get(), ranked(query, &actions, typos)),
            (
                t!("Suggestions", "Suggestions"),
                ranked(query, &suggestions, typos).most(MOST_SUGGESTIONS),
            ),
            (t!("Threads", "Fils"), threads.most(MOST_THREADS)),
            (
                t!("On other machines", "Sur d’autres machines"),
                ranked(query, &self.elsewhere, typos).most(MOST_ELSEWHERE),
            ),
            (common::PROJECTS.get(), projects.most(most)),
            (common::SETTINGS.get(), settings(query, text)),
        ];
        groups
            .into_iter()
            .filter_map(|(name, ranked)| Some((ranked.best, group(name, ranked.items)?)))
            .collect()
    }
}

struct Ranked {
    /// The quality of the best match, whatever its use.
    best: f32,
    items: Vec<Item>,
}

impl Ranked {
    fn most(mut self, most: usize) -> Self {
        self.items.truncate(most);
        self
    }
}

/// The entries that match, the best first. Those as good keep their order.
fn ranked(query: &Query, items: &[Item], typos: bool) -> Ranked {
    let mut found: Vec<(f32, Match, &Item)> = items
        .iter()
        .filter_map(|item| {
            let found = find(query, &item.title, &item.keywords, typos)?;
            Some((found.quality * item.weight, found, item))
        })
        .collect();
    found.sort_by(|(a, ..), (b, ..)| b.total_cmp(a));
    let best = found
        .iter()
        .map(|(_, found, _)| found.quality)
        .fold(0.0, f32::max);
    let items = found.into_iter().map(|(_, found, item)| Item {
        chars: found.chars,
        ..item.clone()
    });
    Ranked {
        best,
        items: items.collect(),
    }
}

fn settings(query: &Query, text: &str) -> Ranked {
    let item = |entry: &&'static Entry| {
        let key = format!("setting:{}", entry.id);
        let mut item = Item::new(
            key,
            Icon::Settings2,
            entry.title.get(),
            Run::Setting(entry.id),
        );
        item.detail = entry.section.label().to_owned();
        item.keywords = vec![
            entry.hint.get().to_owned(),
            entry.section.label().to_owned(),
        ];
        item
    };
    let items: Vec<Item> = index::search(text, crate::phone::get().is_some())
        .iter()
        .map(item)
        .collect();
    ranked(query, &items, false).most(MOST_SETTINGS)
}

/// The messages that hold the text. Threads found by their title are listed already.
fn messages(text: &str, hits: &[SearchHit]) -> Vec<Item> {
    let item = |(hit, message): (&SearchHit, &MessageHit)| {
        let key = format!("message:{}", message.item_id);
        let run = Run::Message(
            hit.thread_id.clone(),
            text.trim().trim_matches('"').to_owned(),
        );
        let mut item = Item::new(key, Icon::MessageSquareText, hit.title.clone(), run);
        item.below = Below::Excerpt(hit.snippet.clone());
        item
    };
    hits.iter()
        .filter_map(|hit| Some((hit, hit.message.as_ref()?)))
        .map(item)
        .take(MOST_MESSAGES)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sidebar::tests::{project, thread};
    use rustycrew_proto::rpc::MessageRole;

    fn named(id: &str, title: &str) -> Thread {
        let mut thread = thread(id, "p");
        thread.title = title.into();
        thread
    }

    fn sources() -> Sources {
        let mut shop = project("p", 1);
        shop.name = "Shop".into();
        shop.actions.push(ProjectAction {
            name: "Test".into(),
            command: "cargo test".into(),
            on_worktree: false,
            ..ProjectAction::default()
        });
        let prefs = PrefsData::default();
        let threads = [
            named("login", "Rename the login form"),
            named("bills", "Settle invoices"),
        ];
        let threads = threads
            .iter()
            .map(|thread| thread_item(thread, Some(&shop), 0, 0));
        Sources {
            actions: vec![
                Item::new(
                    "a",
                    Icon::Settings,
                    "Open settings",
                    Run::Command("settings.open"),
                )
                .words("preferences"),
                Item::new("b", Icon::Palette, "Change theme", Run::Page(Page::Themes))
                    .words("colors"),
            ],
            more: scripts(std::slice::from_ref(&shop), false).collect(),
            threads: threads.collect(),
            elsewhere: elsewhere(
                &Threads {
                    machine: "mac_2".into(),
                    name: "attic".into(),
                    glimpses: vec![
                        Glimpse::of(&named("login", "Repair the boiler"), None, true).unwrap(),
                    ],
                },
                0,
            ),
            open: Some("bills".into()),
            projects: vec![Item::new(
                "project:p",
                Icon::Folder,
                "Shop",
                Run::Project("p".into()),
            )],
            new_in: new_in(std::slice::from_ref(&shop), None),
            themes: themes(&prefs, false),
            appearance: appearance(&prefs),
        }
    }

    #[test]
    fn threads_of_other_machines_are_found_by_typing_only() {
        let sources = sources();
        let is_elsewhere = |group: &Group| {
            let mut items = group.items.iter();
            items.any(|item| matches!(item.run, Run::Elsewhere(..)))
        };
        assert!(!sources.root("", &[]).iter().any(is_elsewhere));
        for query in ["boiler", "attic"] {
            let groups = sources.root(query, &[]);
            let group = groups.iter().find(|group| is_elsewhere(group)).unwrap();
            assert_eq!(group.name, "On other machines");
            // The same id as a thread of this machine, and still another thread.
            assert_eq!(
                group.items[0].run,
                Run::Elsewhere("mac_2".into(), "login".into())
            );
            assert_eq!(group.items[0].below, Below::Text("attic".into()));
        }
    }

    fn names(groups: &[Group]) -> Vec<(&str, Vec<&str>)> {
        groups
            .iter()
            .map(|group| {
                (
                    group.name,
                    group.items.iter().map(|i| i.title.as_str()).collect(),
                )
            })
            .collect()
    }

    fn hit(id: &str, message: Option<&str>) -> SearchHit {
        SearchHit {
            thread_id: id.into(),
            title: format!("Thread {id}"),
            project_id: "p".into(),
            snippet: "a word".into(),
            message: message.map(|item| MessageHit {
                item_id: item.into(),
                ordinal: 1,
                role: MessageRole::User,
                created_at: 0,
            }),
        }
    }

    #[test]
    fn a_share_goes_to_a_thread_or_a_new_one_and_nowhere_else() {
        let sources = sources();
        let all = sources.list(&Page::Share, " ", &[]);
        let expected = [
            // The open one too: it may well be the one meant.
            ("Threads", vec!["Rename the login form", "Settle invoices"]),
            ("New thread in", vec!["Shop", "No project"]),
        ];
        assert_eq!(names(&all), expected);
        let runs: Vec<_> = all.into_iter().flat_map(|group| group.items).collect();
        let runs: Vec<_> = runs.into_iter().map(|item| item.run).collect();
        let expected = [
            Target::Thread("login".into()),
            Target::Thread("bills".into()),
            Target::New(Some("p".into())),
            Target::New(None),
        ];
        assert_eq!(runs, expected.map(Run::Share));
        let found = sources.list(&Page::Share, "login", &[]);
        assert_eq!(names(&found), [("Threads", vec!["Rename the login form"])]);
        // Never the settings or the actions, unlike the other pages.
        assert!(sources.list(&Page::Share, "settings", &[]).is_empty());
    }

    #[test]
    fn at_rest_the_open_thread_is_not_among_the_recent_ones() {
        assert_eq!(
            names(&sources().list(&Page::Root, "  ", &[])),
            [
                ("Actions", vec!["Open settings", "Change theme"]),
                ("Recent Threads", vec!["Rename the login form"]),
            ]
        );
    }

    #[test]
    fn an_angle_bracket_keeps_the_actions_only() {
        let all = sources().list(&Page::Root, ">", &[]);
        assert_eq!(
            names(&all),
            [("Actions", vec!["Open settings", "Change theme", "Run Test"])]
        );
        let some = sources().list(&Page::Root, "> settings", &[]);
        assert_eq!(names(&some), [("Actions", vec!["Open settings"])]);
        assert!(sources().list(&Page::Root, "> login", &[]).is_empty());
    }

    #[test]
    fn the_group_of_the_best_match_comes_first_and_messages_last() {
        let hits = [hit("x", Some("m1")), hit("login", None)];
        let found = sources().list(&Page::Root, "login form", &hits);
        assert_eq!(
            names(&found),
            [
                ("Threads", vec!["Rename the login form"]),
                ("In messages", vec!["Thread x"])
            ]
        );
        let found = sources().list(&Page::Root, "shop", &[]);
        assert_eq!(
            names(&found)[0],
            ("Projects", vec!["Shop"]),
            "the whole name"
        );
        assert_eq!(
            names(&found)[1],
            ("Suggestions", vec!["New thread in Shop"])
        );
    }

    #[test]
    fn slips_are_forgiven_only_when_nothing_else_is_found() {
        let found = sources().list(&Page::Root, "lgoin", &[]);
        assert_eq!(names(&found), [("Threads", vec!["Rename the login form"])]);
        assert!(sources().list(&Page::Root, "zzzz", &[]).is_empty());
    }

    #[test]
    fn a_submenu_without_a_match_searches_everything() {
        let themes = sources().list(&Page::Themes, "ocean", &[]);
        assert_eq!(names(&themes), [("Change theme", vec!["Ocean"])]);
        let other = sources().list(&Page::Themes, "login form", &[]);
        assert_eq!(names(&other), [("Threads", vec!["Rename the login form"])]);
    }

    #[test]
    fn the_current_theme_and_mode_are_marked() {
        let sources = sources();
        let marked = |items: &[Item]| items.iter().filter(|item| item.current).count();
        assert_eq!(
            (marked(&sources.themes), marked(&sources.appearance)),
            (1, 1)
        );
    }

    #[test]
    fn the_project_on_screen_leads_and_nine_have_a_number() {
        let projects: Vec<Project> = (0..11).map(|at| project(&format!("p{at}"), at)).collect();
        let items = new_in(&projects, Some(&"p4".into()));
        assert_eq!(items[0].run, Run::NewThread("p4".into()));
        assert_eq!(items[8].keys, Some(Keys::Nth(8)));
        assert_eq!(items[9].keys, None);
        assert!(new_in(&[], None).is_empty());
    }

    #[test]
    fn counts_of_uses_are_bounded_and_keep_the_most_used() {
        let mut prefs = PrefsData::default();
        count_use(&mut prefs, "often");
        count_use(&mut prefs, "often");
        for at in 0..MOST_COUNTED {
            count_use(&mut prefs, &format!("once:{at}"));
        }
        assert_eq!(prefs.palette_opens.len(), MOST_COUNTED);
        assert_eq!(prefs.palette_opens["often"], 2);
        let newest = format!("once:{}", MOST_COUNTED - 1);
        assert!(prefs.palette_opens.contains_key(&newest));
    }

    #[test]
    fn use_brings_an_entry_forward() {
        let mut sources = sources();
        let mut prefs = PrefsData::default();
        for _ in 0..4 {
            count_use(&mut prefs, "b");
        }
        sources.weigh(&prefs);
        assert!(sources.actions[1].weight > sources.actions[0].weight);
    }
}
