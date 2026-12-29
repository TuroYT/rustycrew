//! The command palette: actions, threads, projects and settings behind one search field,
//! and the steps some of them need. [`items`] says what is listed, [`score`] in which order,
//! [`add_project`] how a folder is chosen. Styles: `styles/palette.css`.

mod add_project;
pub mod cursor;
mod items;
mod row;
mod score;

use crate::app::{App, use_app};
use crate::commands::Commands;
use crate::router::{Route, Section};
use crate::sidebar::search::{Hits, search_messages};
use crate::thread_actions;
use crate::ui::dialog::Modal;
use crate::ui::{Button, Glyph, Icon, IconButton, Kbd, Kind, Size, Spinner, Toast, refocus};
use add_project::{Browser, Goal, HOME, is_path, next_goal, rooted};
use cursor::Cursor;
use items::{Group, Item, Run, Sources, count_use};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::ProjectId;
use rustycrew_proto::rpc::SearchHit;

/// What the palette shows. Every page but the first has a way back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Root,
    NewThread,
    Themes,
    Appearance,
    AddProject,
    /// The name of a new project.
    Name,
    /// The address of a repository.
    Url,
    /// The owner and the name of a repository on GitHub.
    GitHub,
    /// The folder of a project, or the one that will hold it.
    Folder(Goal),
    /// The message for what another app shared.
    Share,
}

impl Page {
    /// Whether the field takes an answer instead of searching a list.
    fn is_form(&self) -> bool {
        matches!(self, Self::Name | Self::Url | Self::GitHub)
    }

    fn placeholder(&self) -> &'static str {
        match self {
            Self::Root => t!(
                "Search commands, projects, and threads...",
                "Rechercher commandes, projets et fils…"
            ),
            Self::Name => t!(
                "Enter project name (e.g. my-app)",
                "Nom du projet (ex. mon-app)"
            ),
            Self::Url => t!("Enter Git clone URL", "URL de clonage Git"),
            Self::GitHub => t!(
                "Enter repository (e.g. owner/name)",
                "Dépôt (ex. propriétaire/nom)"
            ),
            Self::Folder(_) => t!(
                "Enter path (e.g. ~/projects/my-app)",
                "Chemin (ex. ~/projets/mon-app)"
            ),
            Self::Share => t!(
                "Search threads and projects...",
                "Rechercher fils et projets…"
            ),
            _ => t!("Search...", "Rechercher…"),
        }
    }

    /// What a form expects.
    fn hint(&self) -> &'static str {
        match self {
            Self::Name => t!(
                "Enter a name for the project and press Enter to continue.",
                "Saisissez un nom de projet et appuyez sur Entrée pour continuer."
            ),
            Self::Url => t!(
                "Enter a Git clone URL and press Enter to continue.",
                "Saisissez une URL de clonage Git et appuyez sur Entrée pour continuer."
            ),
            _ => t!(
                "Enter a repository path and press Enter to continue.",
                "Saisissez le chemin d’un dépôt et appuyez sur Entrée pour continuer."
            ),
        }
    }
}

struct Step {
    page: Page,
    /// What was typed, for the way back.
    text: String,
}

/// `Copy`: hand it to the rows.
#[derive(Clone, Copy)]
struct Palette {
    app: App,
    steps: RwSignal<Vec<Step>>,
    page: Memo<Page>,
    text: RwSignal<String>,
    cursor: Cursor,
    groups: Memo<Vec<Group>>,
    browser: Browser,
    /// Why the answer of a form was refused.
    error: RwSignal<Option<&'static str>>,
    field: NodeRef<html::Input>,
}

impl Palette {
    fn new(app: App, page: Page) -> Self {
        let sources = StoredValue::new(Sources::gather(app, app.prefs.dark.get_untracked()));
        let mut steps = Vec::new();
        if page != Page::Share {
            steps.push(Step {
                page: Page::Root,
                text: String::new(),
            });
        }
        if page != Page::Root {
            steps.push(Step {
                page,
                text: String::new(),
            });
        }
        let steps = RwSignal::new(steps);
        let page = Memo::new(move |_| {
            steps.with(|steps| {
                steps
                    .last()
                    .map(|step| step.page.clone())
                    .unwrap_or_default()
            })
        });
        let text = RwSignal::new(String::new());
        let browser = Browser::new(
            app,
            text.into(),
            Signal::derive(move || page.with(|page| matches!(page, Page::Folder(_)))),
        );
        let hits = search_messages(app, move || {
            let is_searched = page.with(|page| *page == Page::Root);
            let text = text.get();
            if is_searched && !text.starts_with('>') {
                text
            } else {
                String::new()
            }
        });
        let groups = Memo::new(move |_| {
            page.with(|page| match page {
                Page::Folder(_) => {
                    let (items, _) = browser.rows.get();
                    if items.is_empty() {
                        Vec::new()
                    } else {
                        vec![Group {
                            name: t!("Directories", "Dossiers"),
                            items,
                        }]
                    }
                }
                page => {
                    let found: Vec<SearchHit> = match hits.get() {
                        Hits::Found(found) => found,
                        _ => Vec::new(),
                    };
                    sources.with_value(|sources| text.with(|text| sources.list(page, text, &found)))
                }
            })
        });
        let count =
            Memo::new(move |_| groups.with(|groups| groups.iter().map(|g| g.items.len()).sum()));
        let palette = Self {
            app,
            steps,
            page,
            text,
            cursor: Cursor::new(count),
            groups,
            browser,
            error: RwSignal::new(None),
            field: NodeRef::new(),
        };
        provide_context(Searching(hits));
        palette
    }

    fn is_deep(self) -> bool {
        self.steps.with(|steps| steps.len() > 1)
    }

    fn close(self) {
        // Whoever leaves without a choice does not want it.
        if self.page.with_untracked(|page| *page == Page::Share)
            && let Some(phone) = crate::phone::get()
        {
            phone.decline();
        }
        self.app.ui.close_overlay();
    }

    fn write(self, text: String) {
        self.text.set(text);
        self.error.set(None);
        // In a path, Enter is about what is typed until a folder is picked.
        self.cursor.reset(
            !self
                .page
                .with_untracked(|page| matches!(page, Page::Folder(_))),
        );
        if let Some(field) = self.field.get_untracked() {
            refocus(Some(&field));
        }
    }

    /// Goes one step further. `left` is what the step before shows on the way back.
    fn enter(self, page: Page, left: String) {
        let text = if matches!(page, Page::Folder(_)) {
            HOME.to_owned()
        } else {
            String::new()
        };
        self.steps.update(|steps| {
            if let Some(last) = steps.last_mut() {
                last.text = left;
            }
            steps.push(Step {
                page,
                text: String::new(),
            });
        });
        self.write(text);
    }

    /// One step back, or out.
    fn back(self) {
        if !untrack(|| self.is_deep()) {
            return self.close();
        }
        self.steps.update(|steps| {
            steps.pop();
        });
        let text = self
            .steps
            .with_untracked(|steps| steps.last().map(|step| step.text.clone()));
        self.write(text.unwrap_or_default());
    }

    fn typed(self, mut text: String) {
        if self
            .page
            .with_untracked(|page| matches!(page, Page::Folder(_)))
        {
            text = rooted(&text).to_owned();
        }
        let takes_paths = self
            .page
            .with_untracked(|page| matches!(page, Page::Root | Page::AddProject));
        if takes_paths && is_path(&text) && untrack(|| self.app.shell.full_access()) {
            self.enter(Page::Folder(Goal::Add), String::new());
        }
        self.write(text);
    }

    fn item(self, at: usize) -> Option<Item> {
        self.groups.with_untracked(|groups| {
            groups
                .iter()
                .flat_map(|group| &group.items)
                .nth(at)
                .cloned()
        })
    }

    fn choose(self, at: usize) {
        if self.browser.is_busy.get_untracked() {
            return;
        }
        let Some(item) = self.item(at) else {
            return;
        };
        match item.run {
            Run::Page(page) => self.enter(page, self.text.get_untracked()),
            Run::Browse(path) => self.write(path),
            run => {
                // Taken before the palette closes, which would give it up.
                if let Run::Share(target) = &run {
                    crate::phone::share::deliver(self.app, target.clone());
                }
                self.close();
                self.app.ui.nav_open.set(false);
                self.app.prefs.update(|prefs| count_use(prefs, &item.key));
                let app = self.app;
                // Once the palette is gone, since commands may move the focus.
                request_animation_frame(move || do_run(app, run));
            }
        }
    }

    /// Takes the answer of a form, or adds the folder of the field.
    fn submit(self) {
        match self.page.get_untracked() {
            Page::Folder(goal) => self.browser.submit(&goal),
            page if page.is_form() => {
                let text = self.text.get_untracked();
                match next_goal(&page, &text) {
                    Ok(goal) => self.enter(Page::Folder(goal), text),
                    Err(why) => self.error.set(Some(why)),
                }
            }
            _ => {}
        }
    }

    fn on_key(self, event: &web_sys::KeyboardEvent) {
        if event.is_composing() {
            return;
        }
        let commands = self.app.commands;
        let is_busy = self.browser.is_busy.get_untracked();
        let is_empty = self.text.with_untracked(String::is_empty);
        let is_folder = self
            .page
            .with_untracked(|page| matches!(page, Page::Folder(_)));
        let picked = untrack(|| self.cursor.picked());
        match event.key().as_str() {
            "Escape" => self.back(),
            // Pressed again, the shortcut that opened the palette closes it.
            "k" if is_primary(commands, event) => self.close(),
            _ if is_busy => return,
            // not translated
            "Backspace" if is_empty && !event.repeat() && untrack(|| self.is_deep()) => self.back(),
            // not translated
            "Tab" if is_folder && !event.shift_key() => {
                let entered = picked
                    .and_then(|at| self.item(at))
                    .and_then(|item| match item.run {
                        Run::Browse(path) => Some(path),
                        _ => None,
                    });
                // Without a folder to go to, Tab leaves the field as it does elsewhere.
                match entered.or_else(|| self.browser.complete()) {
                    Some(path) => self.write(path),
                    None => return,
                }
            }
            "Enter" => match picked {
                Some(at) if !is_primary(commands, event) => self.choose(at),
                _ => self.submit(),
            },
            _ => {
                let nth = digit(&event.code()).filter(|_| {
                    let numbered = self.page.with_untracked(|page| *page == Page::NewThread);
                    numbered && (event.alt_key() || is_primary(commands, event))
                });
                match nth {
                    Some(at) => self.choose(at),
                    None => {
                        self.cursor.on_key(event);
                        return;
                    }
                }
            }
        }
        event.prevent_default();
        event.stop_propagation();
    }
}

/// The position of a key among the digits from 1, wherever the layout puts them.
fn digit(code: &str) -> Option<usize> {
    let digit: usize = // not translated
        code.strip_prefix("Digit")?.parse().ok()?;
    digit.checked_sub(1)
}

fn is_primary(commands: Commands, event: &web_sys::KeyboardEvent) -> bool {
    if commands.is_mac() {
        event.meta_key()
    } else {
        event.ctrl_key()
    }
}

/// Opens the last thread of a project that is still going on, else a new one.
fn open_project(app: App, id: ProjectId) {
    let last = app.shell.threads.with_untracked(|threads| {
        let threads = threads.values().map(|thread| thread.get_untracked());
        threads
            .filter(|t| t.project_id == id && t.archived_at.is_none() && t.settled_at.is_none())
            .filter(|t| t.snoozed_until.is_none())
            .max_by_key(|t| t.last_activity_at)
            .map(|t| t.id)
    });
    app.router.go(match last {
        Some(thread) => Route::Thread(thread),
        None => Route::New { project: Some(id) },
    });
}

fn do_run(app: App, run: Run) {
    let project = |id: &ProjectId| untrack(|| app.shell.project(id));
    match run {
        Run::Command(id) => {
            if !app.commands.run(id) {
                app.ui.toasts.show(
                    Toast::error(t!(
                        "Unable to run command",
                        "Impossible de lancer la commande"
                    ))
                    .text(t!(
                        "It is not available on this screen.",
                        "Elle n’est pas disponible sur cet écran."
                    )),
                );
            }
        }
        Run::Thread(id) => app.router.go(Route::Thread(id)),
        Run::Message(id, words) => {
            app.router.go(Route::Thread(id.clone()));
            app.ui.find.set(Some((id, words)));
        }
        Run::NewThread(id) => app.router.go(Route::New { project: Some(id) }),
        Run::Project(id) => open_project(app, id),
        Run::PinProject(id) => {
            if let Some(project) = project(&id) {
                crate::sidebar::toggle_project_pinned(app, &project);
            }
        }
        Run::ProjectSettings => app.router.go(Route::Settings(Section::Projects)),
        Run::CopyLink(id) => thread_actions::copy_link(app, &id),
        Run::Restart(id) => thread_actions::restart_agent(app, id),
        Run::FolderMode => app
            .prefs
            .update(|prefs| prefs.folder_mode = !prefs.folder_mode),
        Run::Theme(theme) => app.prefs.update(|prefs| prefs.theme = theme),
        Run::Palette(palette) => app.prefs.update(|prefs| {
            prefs.palette_light = palette;
            prefs.palette_dark = palette;
        }),
        Run::Setting(id) => crate::settings::open_row(app, id),
        Run::Script(id, command) => app.open_terminal(&id, Some(command)),
        // These stay in the palette.
        Run::Page(_) | Run::Browse(_) => {}
        // Under way since it was chosen.
        Run::Share(_) => {}
    }
}

/// How far the server is with the messages.
#[derive(Clone, Copy)]
struct Searching(RwSignal<Hits>);

#[component]
pub fn CommandPalette(#[prop(optional)] page: Page) -> impl IntoView {
    let palette = Palette::new(use_app(), page);
    let cursor = palette.cursor;
    let label = move || {
        if palette.is_deep() {
            t!("Back", "Retour")
        } else {
            t!("Close", "Fermer")
        }
    };
    view! {
        <Modal label={t!("Command palette", "Palette de commandes")} class="dialog floating palette" on_close=move |()| palette.close()>
            <div class="palette-field">
                {move || if palette.is_deep() {
                    view! { <IconButton icon=Icon::ArrowLeft label={t!("Back", "Retour")} on:click=move |_| palette.back()/> }.into_any()
                } else {
                    view! { <span class="palette-lens"><Glyph icon=Icon::Search/></span> }.into_any()
                }}
                <input
                    type="text" autofocus=true autocomplete="off" autocapitalize="off" spellcheck="false" enterkeyhint="go"
                    class="palette-input" node_ref=palette.field
                    placeholder=move || palette.page.with(Page::placeholder)
                    aria-label=move || palette.page.with(Page::placeholder)
                    role="combobox" aria-expanded="true" aria-autocomplete="list"
                    aria-controls=cursor.list_id()
                    aria-activedescendant=move || cursor.active()
                    aria-invalid=move || palette.error.get().map(|_| "true")
                    readonly=palette.browser.is_busy
                    prop:value=palette.text
                    on:input=move |event| palette.typed(event_target_value(&event))
                    on:keydown=move |event| palette.on_key(&event)
                />
                <Submit palette/>
            </div>
            <Summary palette/>
            <div class="palette-list" role="listbox" id=cursor.list_id() aria-label={t!("Results", "Résultats")}>
                {move || rows(palette, palette.groups.get())}
            </div>
            <Note palette/>
            <footer class="palette-foot">
                {move || (!palette.page.with(Page::is_form)).then(|| view! {
                    <span class="kbd-group"><Kbd keys="↑"/><Kbd keys="↓"/><span>{t!("Navigate", "Parcourir")}</span></span>
                })}
                <span class="kbd-group"><Kbd keys={t!("Enter", "Entrée")}/><span>{move || enter_label(palette)}</span></span>
                {move || palette.is_deep().then(|| view! {
                    <span class="kbd-group"><Kbd keys={t!("Backspace", "Retour")}/><span>{t!("Back", "Revenir")}</span></span>
                })}
                <span class="kbd-group"><Kbd keys={t!("Esc", "Échap")}/><span>{label}</span></span>
            </footer>
        </Modal>
    }
}

fn rows(palette: Palette, groups: Vec<Group>) -> impl IntoView {
    let mut at = 0;
    groups
        .into_iter()
        .map(|group| {
            let first = at;
            at += group.items.len();
            let rows = group.items.into_iter().enumerate();
            let rows =
                rows.map(|(offset, item)| view! { <row::Row palette at=first + offset item/> });
            view! {
                <div class="palette-group" role="group" aria-label=group.name>
                    <div class="palette-heading" aria-hidden="true">{group.name}</div>
                    {rows.collect_view()}
                </div>
            }
        })
        .collect_view()
}

/// What Enter does now.
fn enter_label(palette: Palette) -> &'static str {
    palette.page.with(|page| match page {
        Page::Folder(goal) if palette.cursor.picked().is_none() => palette.browser.action(goal),
        page if page.is_form() => t!("Continue", "Continuer"),
        _ => t!("Select", "Choisir"),
    })
}

/// The button at the end of the field, on the pages where Enter takes what is typed.
#[component]
fn Submit(palette: Palette) -> impl IntoView {
    let browser = palette.browser;
    let is_shown = Memo::new(move |_| {
        palette
            .page
            .with(|page| page.is_form() || matches!(page, Page::Folder(_)))
    });
    let label = move || {
        palette.page.with(|page| match page {
            Page::Folder(goal) => browser.action(goal),
            _ => t!("Continue", "Continuer"),
        })
    };
    let disabled = Signal::derive(move || {
        palette.page.with(|page| match page {
            Page::Folder(goal) => !browser.is_ready(goal),
            _ => palette.text.with(|text| text.trim().is_empty()),
        })
    });
    let keys = move || match palette.cursor.picked() {
        Some(_) if palette.app.commands.is_mac() => t!("⌘Enter", "⌘Entrée"),
        Some(_) => t!("Ctrl+Enter", "Ctrl+Entrée"),
        None => t!("Enter", "Entrée"),
    };
    view! {
        <Show when=move || is_shown.get()>
            <Button
                kind=Kind::Outline size=Size::Xs disabled busy=browser.is_busy
                on:mousedown=|event: web_sys::MouseEvent| event.prevent_default()
                on:click=move |_| palette.submit()
            >
                {label}
                <Kbd keys/>
            </Button>
        </Show>
    }
}

/// The project that the chosen folder will hold, or what was shared.
#[component]
fn Summary(palette: Palette) -> impl IntoView {
    let known = move || {
        palette.page.with(|page| match page {
            Page::Folder(goal) => palette.browser.summary(goal),
            Page::Share => crate::phone::get().and_then(|phone| phone.offer_in_words()),
            _ => None,
        })
    };
    let icon = move || match palette.page.with(|page| *page == Page::Share) {
        true => Icon::Paperclip,
        false => Icon::FolderGit2,
    };
    move || {
        known().map(|(name, about)| {
            view! {
                <div class="palette-summary">
                    <Glyph icon=icon()/>
                    <span class="palette-text">
                        <span class="palette-title truncate" dir="auto">{name}</span>
                        <span class="palette-below truncate" dir="auto">{about}</span>
                    </span>
                </div>
            }
        })
    }
}

/// What the list cannot say: that it waits, that it is empty, or what went wrong.
#[component]
fn Note(palette: Palette) -> impl IntoView {
    let Searching(hits) = expect_context();
    let is_empty = Memo::new(move |_| palette.groups.with(Vec::is_empty));
    let browser = palette.browser;
    let folder = move |goal: &Goal| {
        if browser.is_busy.get() {
            let label = browser.progress(goal).unwrap_or_else(|| {
                t!(
                    format!("{}...", busy_label(goal)),
                    format!("{}…", busy_label(goal))
                )
            });
            return Some((label, Tone::Busy));
        }
        let more = browser.rows.with(|(_, more)| *more);
        if more > 0 {
            return Some((
                t!(
                    format!("{more} more. Type to narrow the list."),
                    format!("{more} de plus. Tapez pour affiner la liste.")
                ),
                Tone::Quiet,
            ));
        }
        let (note, is_wrong) = browser.note(goal);
        let tone = if is_wrong { Tone::Wrong } else { Tone::Quiet };
        (is_empty.get() && !note.is_empty()).then_some((note, tone))
    };
    let note = move || -> Option<(String, Tone)> {
        palette.page.with(|page| {
            let quiet = |text: &str| Some((text.to_owned(), Tone::Quiet));
            match page {
                Page::Folder(goal) => folder(goal),
                page if page.is_form() => match palette.error.get() {
                    Some(why) => Some((why.to_owned(), Tone::Wrong)),
                    None => quiet(page.hint()),
                },
                _ => match hits.get() {
                    Hits::Asked if is_empty.get() => Some((
                        t!(
                            "Searching thread messages…",
                            "Recherche dans les messages des fils…"
                        )
                        .into(),
                        Tone::Busy,
                    )),
                    Hits::Asked => Some((
                        t!("Searching messages…", "Recherche dans les messages…").into(),
                        Tone::Busy,
                    )),
                    Hits::Failed => Some((
                        t!(
                            "Couldn't search thread messages.",
                            "Impossible de chercher dans les messages."
                        )
                        .into(),
                        Tone::Wrong,
                    )),
                    _ if !is_empty.get() => None,
                    _ if palette.text.with(|text| text.trim_start().starts_with('>')) => {
                        quiet(t!("No matching actions.", "Aucune action trouvée."))
                    }
                    _ if palette.text.with(|text| text.trim().is_empty()) => quiet(t!(
                        "There are no projects yet.",
                        "Aucun projet pour l’instant."
                    )),
                    _ => quiet(t!(
                        "No matching commands, projects, or threads.",
                        "Aucune commande, aucun projet ni fil trouvé."
                    )),
                },
            }
        })
    };
    let note = Memo::new(move |_| note());
    view! {
        <div role="status">
            {move || note.get().map(|(text, tone)| view! {
                <p class="palette-note" class:wrong=tone == Tone::Wrong class:alone=move || is_empty.get()>
                    {(tone == Tone::Busy).then(|| view! { <Spinner/> })}
                    {text}
                </p>
            })}
        </div>
    }
}

fn busy_label(goal: &Goal) -> &'static str {
    match goal {
        Goal::Add => t!("Adding the project", "Ajout du projet"),
        Goal::Create { .. } => t!("Creating the project", "Création du projet"),
        Goal::Clone { .. } => t!("Cloning", "Clonage"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Quiet,
    Busy,
    Wrong,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_count_from_the_first() {
        assert_eq!(digit("Digit1"), Some(0));
        assert_eq!(digit("Digit9"), Some(8));
        assert_eq!(digit("Digit0"), None);
        assert_eq!(digit("KeyA"), None);
        assert_eq!(digit(""), None);
    }
}
