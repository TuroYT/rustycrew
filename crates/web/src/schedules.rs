//! The scheduled tasks, a page of the settings. Styles: `styles/schedules.css`.

mod data;

use crate::app::{App, use_app};
use crate::clock::{AgoLong, full_date, now, until};
use crate::router::Route;
use crate::settings::config::ConfigPicker;
use crate::settings::controls::{Block, locked};
use crate::ui::{
    Badge, BadgeKind, Button, Choice, Combobox, Dialog, Glyph, Icon, Kind, MenuButton, MenuEntry,
    Question, Segmented, Select, SelectOption, Size, TextField, button_classes,
};
use data::{Defaults, Form, TEMPLATES, Template, Unit, When, Where};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{ScheduleDelete, ScheduleRunNow, ScheduleSave};
use rustycrew_proto::{
    Millis, RunConfig, RunStatus, Schedule, ScheduleId, ScheduleTarget, WorkspaceKind,
};

/// A date-time field's text, read in the browser's time zone.
fn local_millis(text: &str) -> Option<Millis> {
    let (year, month, day, hour, minute) = data::split_local(text)?;
    let date = js_sys::Date::new_with_year_month_day_hr_min(
        u32::try_from(year).ok()?,
        i32::try_from(month).ok()? - 1,
        i32::try_from(day).ok()?,
        i32::try_from(hour).ok()?,
        i32::try_from(minute).ok()?,
    );
    let time = date.get_time();
    time.is_finite().then_some(time as Millis)
}

/// The text a date-time field shows for an instant, in the browser's time zone.
fn local_input(at: Millis) -> String {
    let date = js_sys::Date::new(&(at as f64).into());
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}",
        date.get_full_year(),
        date.get_month() + 1,
        date.get_date(),
        date.get_hours(),
        date.get_minutes()
    )
}

/// The IANA name of the browser's time zone, if it says one.
fn browser_zone() -> Option<String> {
    static ZONE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ZONE.get_or_init(|| {
        let options =
            js_sys::Intl::DateTimeFormat::new(&js_sys::Array::new(), &js_sys::Object::new())
                .resolved_options();
        js_sys::Reflect::get(&options, &"timeZone".into())
            .ok()?
            .as_string()
            .filter(|zone| !zone.is_empty())
    })
    .clone()
}

/// What the editor starts from.
#[derive(Clone)]
enum Draft {
    Blank,
    Template(&'static Template),
    Edit(Box<Schedule>),
}

/// Prompts that run on their own. Data: `Shell::schedules`, `ScheduleSave`.
#[component]
pub fn Schedules() -> impl IntoView {
    let app = use_app();
    let editing = RwSignal::new(None::<Draft>);
    let locked = locked();
    let ids = Memo::new(move |_| {
        let mut all = app.shell.schedules.get();
        data::order(&mut all);
        all.into_iter().map(|s| s.id).collect::<Vec<_>>()
    });
    let none = move || ids.with(Vec::is_empty);
    view! {
        <Show
            when=move || !none()
            fallback=move || view! { <Empty editing locked/> }
        >
            <Block
                description={t!("Each task sends its prompt to an agent on its own, and shows up in the sidebar as a thread when it runs.", "Chaque tâche envoie seule son prompt à un agent et apparaît dans la barre latérale comme un fil quand elle s’exécute.")}
                actions=move || view! {
                    <Button
                        kind=Kind::Ghost size=Size::Xs icon=Icon::Plus disabled=locked
                        on:click=move |_| editing.set(Some(Draft::Blank))
                    >
                        {t!("New task", "Nouvelle tâche")}
                    </Button>
                }
            >
                <For each=move || ids.get() key=|id| id.clone() let:id>
                    <Item id editing locked/>
                </For>
            </Block>
        </Show>
        {move || editing.get().map(|draft| view! {
            <Editor draft on_close=move || editing.set(None)/>
        })}
    }
}

#[component]
fn Empty(editing: RwSignal<Option<Draft>>, locked: Signal<bool>) -> impl IntoView {
    let templates = TEMPLATES
        .iter()
        .map(|template| {
            view! {
                <li>
                    <div>
                        <strong>{template.name.get()}</strong>
                        <span>{template.detail.get()}</span>
                    </div>
                    <Button
                        size=Size::Xs kind=Kind::Outline disabled=locked
                        attr:aria-label=t!(
                            format!("Use the template {}", template.name.get()),
                            format!("Utiliser le modèle {}", template.name.get())
                        )
                        on:click=move |_| editing.set(Some(Draft::Template(template)))
                    >
                        {t!("Use template", "Utiliser le modèle")}
                    </Button>
                </li>
            }
        })
        .collect_view();
    view! {
        <div class="schedule-empty">
            <h2 class="cut">{t!("No scheduled tasks yet", "Aucune tâche planifiée")}</h2>
            <p>
                {t!("A task runs a prompt on a schedule, in a project checkout or a new worktree, and shows up in the sidebar as a thread when it runs.", "Une tâche exécute un prompt selon un horaire, dans la copie d’un projet ou un nouveau worktree, et apparaît dans la barre latérale comme un fil.")}
            </p>
            <Button
                kind=Kind::Primary icon=Icon::Plus disabled=locked
                on:click=move |_| editing.set(Some(Draft::Blank))
            >
                {t!("New task", "Nouvelle tâche")}
            </Button>
            <div class="schedule-tiles">
                <section aria-labelledby="schedule-examples">
                    <h3 id="schedule-examples">{t!("Start from an example", "Partir d’un exemple")}</h3>
                    <ul class="schedule-examples">{templates}</ul>
                </section>
                <section aria-labelledby="schedule-how">
                    <h3 id="schedule-how">{t!("How a run works", "Comment se passe une exécution")}</h3>
                    <dl>
                        <dt>{t!("On schedule", "À l’heure prévue")}</dt>
                        <dd>{t!("The task starts at its time as long as RustyCrew is running.", "La tâche démarre à son heure tant que RustyCrew est lancé.")}</dd>
                        <dt>{t!("In its workspace", "Dans son espace de travail")}</dt>
                        <dd>{t!("A project checkout or a fresh worktree, with the model you chose.", "La copie d’un projet ou un worktree neuf, avec le modèle choisi.")}</dd>
                        <dt>{t!("As a thread", "Comme un fil")}</dt>
                        <dd>{t!("It lands in the sidebar as a thread, like any other run.", "Elle arrive dans la barre latérale comme un fil, comme les autres.")}</dd>
                    </dl>
                </section>
            </div>
        </div>
    }
}

fn target_text(app: App, target: &ScheduleTarget) -> String {
    match target {
        ScheduleTarget::NewThread { project_id, .. } => {
            let name = app.shell.project(project_id).map_or_else(
                || t!("a removed project", "un projet supprimé").to_owned(),
                |p| p.name,
            );
            t!(
                format!("New thread in {name}"),
                format!("Nouveau fil dans {name}")
            )
        }
        ScheduleTarget::Thread { thread_id } => {
            let title = app.shell.thread(thread_id).map_or_else(
                || t!("a thread that no longer exists", "un fil qui n’existe plus").to_owned(),
                |t| t.title,
            );
            t!(format!("Continues {title}"), format!("Continue {title}"))
        }
        ScheduleTarget::Unknown => t!(
            "Update to see what it starts",
            "Mettez à jour pour voir ce qu’elle lance"
        )
        .to_owned(),
    }
}

fn badge_kind(status: RunStatus) -> BadgeKind {
    match status {
        RunStatus::Never | RunStatus::Queued | RunStatus::Unknown => BadgeKind::Outline,
        RunStatus::Running => BadgeKind::Secondary,
        RunStatus::Succeeded => BadgeKind::Success,
        RunStatus::Failed => BadgeKind::Error,
    }
}

#[component]
fn Item(id: ScheduleId, editing: RwSignal<Option<Draft>>, locked: Signal<bool>) -> impl IntoView {
    let app = use_app();
    let schedule = {
        let id = id.clone();
        Memo::new(move |_| {
            app.shell
                .schedules
                .with(|all| all.iter().find(|s| s.id == id).cloned())
        })
    };
    // Redraws the switch where the server has it, after a save that failed.
    let bump = RwSignal::new(0u32);
    let saving = RwSignal::new(false);
    let running = RwSignal::new(false);
    let toggle = {
        let id = id.clone();
        move |enabled: bool| {
            // The newest copy, since it may have changed since the row was drawn.
            let Some(mut spec) = schedule.get_untracked().map(|s| s.spec) else {
                return;
            };
            spec.enabled = enabled;
            saving.set(true);
            let reply = app.net.call(ScheduleSave {
                id: Some(id.clone()),
                spec,
            });
            spawn_local(async move {
                if let Err(error) = reply.await {
                    app.ui.toasts.error(error.message);
                    let _ = bump.try_update(|n| *n += 1);
                }
                let _ = saving.try_set(false);
            });
        }
    };
    let edit = Callback::new(move |()| {
        if let Some(current) = schedule.get_untracked() {
            // The form would replace what it cannot show.
            if !rustycrew_proto::version::is_known(&current.spec) {
                return app
                    .ui
                    .toasts
                    .error(t!("This task uses something newer than this page. Update to edit it.", "Cette tâche utilise quelque chose de plus récent que cette page. Mettez à jour pour la modifier."));
            }
            editing.set(Some(Draft::Edit(Box::new(current))));
        }
    });
    let run_now = {
        let id = id.clone();
        Callback::new(move |()| {
            if running.get_untracked() {
                return;
            }
            running.set(true);
            let reply = app.net.call(ScheduleRunNow { id: id.clone() });
            spawn_local(async move {
                match reply.await {
                    Ok(()) => app.ui.toasts.info(t!("Run started", "Exécution lancée")),
                    Err(error) => app.ui.toasts.error(error.message),
                }
                let _ = running.try_set(false);
            });
        })
    };
    let remove = {
        let id = id.clone();
        Callback::new(move |()| {
            let id = id.clone();
            let name = schedule
                .get_untracked()
                .map(|s| s.spec.name)
                .unwrap_or_default();
            app.ui.ask(
                Question::new(
                    t!(
                        format!("Delete \"{name}\"?"),
                        format!("Supprimer « {name} » ?")
                    ),
                    t!(
                        "This cannot be undone. Threads it already started are kept.",
                        "Cette action est définitive. Les fils déjà lancés sont conservés."
                    ),
                ),
                vec![Choice::danger(
                    t!("Delete task", "Supprimer la tâche"),
                    move || app.run(ScheduleDelete { id: id.clone() }),
                )],
            );
        })
    };
    move || {
        let current = schedule.get()?;
        let spec = current.spec;
        let enabled = spec.enabled;
        let name = spec.name.clone();
        let zone = data::zone_suffix(spec.time_zone.as_deref(), browser_zone().as_deref());
        let when = data::recurrence_text(&spec.recurrence, &zone, |at| {
            full_date(at, app.prefs.with(|p| p.time_format))
        });
        let next_run_at = current.next_run_at;
        let state =
            move || data::state_text(enabled, next_run_at, |at| until(app.clock.now.get(), at));
        let status = current.last_status;
        let badge = data::run_label(status)
            .map(|label| view! { <Badge kind=badge_kind(status) small=true>{label}</Badge> });
        let thread = current.last_thread_id.map(|id| {
            view! {
                <span><a href=app.router.href(Route::Thread(id))>{t!("Open thread", "Ouvrir le fil")}</a></span>
            }
        });
        let last = current
            .last_run_at
            .map(|at| view! { <span>{t!("Ran ", "Exécutée ")} <AgoLong at/></span> });
        let failed = (status == RunStatus::Failed)
            .then_some(current.last_error)
            .flatten()
            .map(|error| view! { <span class="schedule-error" role="status" dir="auto">{error}</span> });
        let toggle = toggle.clone();
        let menu_name = name.clone();
        let switch_name = name.clone();
        Some(view! {
            <div class="srow schedule-row" class:schedule-paused=!enabled>
                <div class="srow-text">
                    <h3 dir="auto">{name}</h3>
                    <p class="srow-hint schedule-prompt" dir="auto">{spec.prompt}</p>
                    <p class="srow-note schedule-line">
                        <span>{when}</span>
                        <span>{state}</span>
                        <span dir="auto">{target_text(app, &spec.target)}</span>
                        {badge}
                        {last}
                        {thread}
                        {failed}
                    </p>
                </div>
                <div class="srow-control">
                    {move || {
                        bump.track();
                        let toggle = toggle.clone();
                        view! {
                            <input
                                type="checkbox" role="switch" class="toggle"
                                aria-label=t!(
                                    format!("Enable {switch_name}"),
                                    format!("Activer {switch_name}")
                                )
                                prop:checked=enabled
                                disabled=move || locked.get() || saving.get()
                                on:change=move |event| toggle(event_target_checked(&event))
                            />
                        }
                    }}
                    <MenuButton
                        label=t!(
                            format!("More for {menu_name}"),
                            format!("Plus pour {menu_name}")
                        ) disabled=locked
                        entries=move || vec![
                            MenuEntry::item(t!("Edit", "Modifier"), move || edit.run(())).icon(Icon::Pencil).into(),
                            MenuEntry::item(t!("Run now", "Lancer maintenant"), move || run_now.run(())).icon(Icon::Play).into(),
                            MenuEntry::Separator,
                            MenuEntry::item(t!("Delete", "Supprimer"), move || remove.run(()))
                                .icon(Icon::Trash2)
                                .danger()
                                .into(),
                        ]
                    >
                        <Glyph icon=Icon::Ellipsis/>
                    </MenuButton>
                </div>
            </div>
        })
    }
}

/// Everything the dialog edits, as signals.
#[derive(Clone, Copy)]
struct Fields {
    name: RwSignal<String>,
    prompt: RwSignal<String>,
    enabled: RwSignal<bool>,
    when: RwSignal<When>,
    once: RwSignal<String>,
    every_value: RwSignal<String>,
    every_unit: RwSignal<Unit>,
    time: RwSignal<String>,
    weekdays: RwSignal<Vec<u8>>,
    target: RwSignal<Where>,
    project: RwSignal<Option<rustycrew_proto::ProjectId>>,
    config: RwSignal<RunConfig>,
    workspace: RwSignal<WorkspaceKind>,
    thread: RwSignal<Option<rustycrew_proto::ThreadId>>,
    /// Empty is the server's own.
    zone: RwSignal<String>,
}

impl Fields {
    fn new(form: Form) -> Self {
        Self {
            name: RwSignal::new(form.name),
            prompt: RwSignal::new(form.prompt),
            enabled: RwSignal::new(form.enabled),
            when: RwSignal::new(form.when),
            once: RwSignal::new(form.once),
            every_value: RwSignal::new(form.every_value),
            every_unit: RwSignal::new(form.every_unit),
            time: RwSignal::new(form.time),
            weekdays: RwSignal::new(form.weekdays),
            target: RwSignal::new(form.target),
            project: RwSignal::new(form.project),
            config: RwSignal::new(form.config),
            workspace: RwSignal::new(form.workspace),
            thread: RwSignal::new(form.thread),
            zone: RwSignal::new(form.time_zone.unwrap_or_default()),
        }
    }

    fn form(self) -> Form {
        let zone = self.zone.get_untracked();
        Form {
            name: self.name.get_untracked(),
            prompt: self.prompt.get_untracked(),
            enabled: self.enabled.get_untracked(),
            when: self.when.get_untracked(),
            once: self.once.get_untracked(),
            every_value: self.every_value.get_untracked(),
            every_unit: self.every_unit.get_untracked(),
            time: self.time.get_untracked(),
            weekdays: self.weekdays.get_untracked(),
            target: self.target.get_untracked(),
            project: self.project.get_untracked(),
            config: self.config.get_untracked(),
            workspace: self.workspace.get_untracked(),
            thread: self.thread.get_untracked(),
            time_zone: (!zone.is_empty()).then_some(zone),
        }
    }
}

/// The dialog that creates or edits a task.
#[component]
fn Editor(draft: Draft, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let app = use_app();
    let (id, spec, template) = match &draft {
        Draft::Blank => (None, None, None),
        Draft::Template(template) => (None, None, Some(*template)),
        Draft::Edit(schedule) => (Some(schedule.id.clone()), Some(schedule.spec.clone()), None),
    };
    let general = app
        .shell
        .settings
        .with_untracked(|s| (s.default_config.clone(), s.default_workspace));
    let project = untrack(|| app.current_project()).or_else(|| {
        app.shell
            .projects
            .with_untracked(|p| p.first().map(|p| p.id.clone()))
    });
    let browser = browser_zone();
    let defaults = Defaults {
        config: general.0,
        workspace: general.1,
        project,
        zone: browser.clone(),
    };
    let fields = Fields::new(data::initial(
        spec.as_ref(),
        template,
        &defaults,
        local_input,
    ));
    let problem = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);
    let title = if id.is_some() {
        t!("Edit task", "Modifier la tâche")
    } else {
        t!("New task", "Nouvelle tâche")
    };
    let save = move || {
        let spec = match data::build(&fields.form(), now(), local_millis) {
            Ok(spec) => spec,
            Err(text) => return problem.set(Some(text)),
        };
        problem.set(None);
        saving.set(true);
        let reply = app.net.call(ScheduleSave {
            id: id.clone(),
            spec,
        });
        spawn_local(async move {
            match reply.await {
                Ok(_) => on_close.run(()),
                Err(error) => {
                    let _ = problem.try_set(Some(error.message));
                }
            }
            let _ = saving.try_set(false);
        });
    };
    let create = spec.is_none();
    let footer = move || {
        view! {
            <Button on:click=move |_| on_close.run(())>{t!("Cancel", "Annuler")}</Button>
            <Button kind=Kind::Primary busy=saving on:click=move |_| save()>
                {if create { t!("Create task", "Créer la tâche") } else { t!("Save task", "Enregistrer") }}
            </Button>
        }
        .into_any()
    };
    view! {
        <Dialog title=title size="large" on_close=move |()| on_close.run(()) footer=Box::new(footer)>
            <TextField
                label={t!("Name", "Nom")} value=fields.name placeholder={t!("e.g. Check the tests every morning", "ex. Vérifier les tests chaque matin")}
                autofocus=true
            />
            <div class="field">
                <span class="setting-label">{t!("Project", "Projet")}</span>
                <ProjectPick fields/>
            </div>
            <div class="field">
                <label for="schedule-prompt">{t!("Prompt", "Prompt")}</label>
                <textarea
                    id="schedule-prompt" class="input" rows="4" bind:value=fields.prompt
                    placeholder={t!("What should the agent do each time this runs?", "Que doit faire l’agent à chaque exécution ?")}
                ></textarea>
            </div>
            <Destination fields/>
            <Timing fields browser/>
            <label class="schedule-enabled">
                <input
                    type="checkbox" role="switch" class="toggle"
                    prop:checked=fields.enabled
                    on:change=move |event| fields.enabled.set(event_target_checked(&event))
                />
                <span>
                    <strong>{t!("Enabled", "Activée")}</strong>
                    <small>{t!("Disabled tasks stay saved but do not run.", "Une tâche désactivée reste enregistrée mais ne s’exécute pas.")}</small>
                </span>
            </label>
            {move || problem.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
        </Dialog>
    }
}

/// The project a new thread starts in. A task that continues a thread needs none.
#[component]
fn ProjectPick(fields: Fields) -> impl IntoView {
    let app = use_app();
    let projects = Signal::derive(move || {
        app.shell.projects.with(|list| {
            list.iter()
                .map(|p| SelectOption::new(p.id.as_str(), p.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    view! {
        <Select
            options=projects label={t!("Project", "Projet")} placeholder={t!("Select a project", "Choisissez un projet")}
            disabled=Signal::derive(move || fields.target.get() == Where::Thread)
            value=Signal::derive(move || fields.project.get().map(|p| p.to_string()).unwrap_or_default())
            on_change=move |p: String| fields.project.set(Some(p.into()))
        />
    }
}

/// Where a run lands: a new thread each time or one that goes on, and how it works.
#[component]
fn Destination(fields: Fields) -> impl IntoView {
    let app = use_app();
    let threads = Signal::derive(move || {
        let all: Vec<_> = app
            .shell
            .threads
            .with(|t| t.values().map(|t| t.get()).collect());
        let name = |t: &rustycrew_proto::Thread| {
            app.shell
                .project(&t.project_id)
                .map(|p| p.name)
                .unwrap_or_default()
        };
        data::thread_choices(&all, name, fields.thread.get().as_ref())
            .into_iter()
            .map(|(id, label)| SelectOption::new(id.as_str(), label))
            .collect::<Vec<_>>()
    });
    let picked = Memo::new(move |_| {
        let current = fields.thread.get()?;
        threads.with(|all| {
            all.iter()
                .find(|option| option.value == current.as_str())
                .map(|option| option.label.clone())
        })
    });
    view! {
        <fieldset class="schedule-field">
            <legend>{t!("Destination", "Destination")}</legend>
            <Segmented
                label={t!("Destination", "Destination")}
                options=vec![
                    (Where::NewThread, t!("New thread each run", "Un fil par exécution")),
                    (Where::Thread, t!("Same thread each run", "Toujours le même fil")),
                ]
                value=fields.target on_change=move |t| fields.target.set(t)
            />
            {move || match fields.target.get() {
                Where::NewThread => view! {
                    <div class="field">
                        <span class="setting-label">{t!("Workspace", "Espace de travail")}</span>
                        <Segmented
                            label={t!("Workspace", "Espace de travail")}
                            options=vec![
                                (WorkspaceKind::Worktree, t!("Create a new worktree", "Nouveau worktree")),
                                (WorkspaceKind::Local, t!("Use the project checkout", "Copie du projet")),
                            ]
                            value=fields.workspace on_change=move |w| fields.workspace.set(w)
                        />
                    </div>
                    <ConfigPicker value=fields.config on_change=move |next: RunConfig| fields.config.set(next)/>
                }.into_any(),
                Where::Thread => view! {
                    <div class="field">
                        <span class="setting-label">{t!("Thread", "Fil")}</span>
                        <Combobox
                            options=threads value=Signal::derive(move || fields.thread.get().map(|t| t.to_string()).unwrap_or_default())
                            on_change=move |t: String| fields.thread.set(Some(t.into()))
                            label={t!("Thread", "Fil")} search={t!("Search all threads...", "Chercher dans les fils…")} empty={t!("No thread matches", "Aucun fil trouvé")}
                            class=format!("{} select", button_classes(Kind::Outline, Size::Normal))
                        >
                            <span class="select-value truncate" dir="auto">
                                {move || picked.get().unwrap_or_else(|| t!("Choose a thread", "Choisissez un fil").to_owned())}
                            </span>
                            <Glyph icon=Icon::ChevronDown/>
                        </Combobox>
                        <p class="note">{t!("An archived thread refuses messages, so a task cannot continue one.", "Un fil archivé refuse les messages : une tâche ne peut pas le continuer.")}</p>
                    </div>
                }.into_any(),
            }}
        </fieldset>
    }
}

/// When it runs: once, every so often, or at a time of day on some days.
#[component]
fn Timing(fields: Fields, browser: Option<String>) -> impl IntoView {
    let units: Vec<(Unit, &'static str)> = Unit::ALL.iter().map(|u| (*u, u.label())).collect();
    let weekday = move |day: u8| {
        view! {
            <button
                type="button" class="chip"
                aria-pressed=move || fields.weekdays.with(|d| d.contains(&day)).to_string()
                on:click=move |_| fields.weekdays.update(|d| *d = data::toggle_weekday(d, day))
            >
                {data::WEEKDAYS[usize::from(day)].get()}
            </button>
        }
    };
    let zones = Signal::derive(move || {
        data::zone_options(browser.as_deref(), &fields.zone.get())
            .into_iter()
            .map(|(value, label)| SelectOption::new(value, label))
            .collect::<Vec<_>>()
    });
    view! {
        <fieldset class="schedule-field">
            <legend>{t!("Schedule", "Planification")}</legend>
            <Segmented
                label={t!("Schedule", "Planification")}
                options=vec![(When::Daily, t!("On days", "Certains jours")), (When::Every, t!("At intervals", "À intervalles")), (When::Once, t!("Once", "Une fois"))]
                value=fields.when on_change=move |w| fields.when.set(w)
            />
            {move || match fields.when.get() {
                When::Once => view! {
                    <div class="field">
                        <label for="schedule-once">{t!("Run at", "Exécuter à")}</label>
                        <input id="schedule-once" class="input" type="datetime-local" bind:value=fields.once/>
                        <p class="note">{t!(
                            "In this browser's time zone.",
                            "Dans le fuseau horaire de ce navigateur."
                        )}</p>
                    </div>
                }.into_any(),
                When::Every => view! {
                    <div class="schedule-every">
                        <div class="field">
                            <label for="schedule-every">{t!("Run every", "Exécuter toutes les")}</label>
                            <input
                                id="schedule-every" class="input" type="text" inputmode="numeric"
                                autocomplete="off" bind:value=fields.every_value
                            />
                        </div>
                        <Segmented
                            label={t!("Unit", "Unité")} options=units.clone()
                            value=fields.every_unit on_change=move |u| fields.every_unit.set(u)
                        />
                    </div>
                    <p class="note">{t!("Runs must be at least five minutes apart.", "Il faut au moins cinq minutes entre deux exécutions.")}</p>
                }.into_any(),
                When::Daily => view! {
                    <div class="schedule-every">
                        <div class="field">
                            <label for="schedule-time">{t!("Run at", "Exécuter à")}</label>
                            <input id="schedule-time" class="input" type="time" bind:value=fields.time/>
                        </div>
                        <div class="field">
                            <span class="setting-label">{t!("Time zone", "Fuseau horaire")}</span>
                            <Select
                                options=zones label={t!("Time zone", "Fuseau horaire")}
                                value=fields.zone on_change=move |zone: String| fields.zone.set(zone)
                            />
                        </div>
                    </div>
                    <div class="field" role="group" aria-labelledby="schedule-days">
                        <span class="setting-label" id="schedule-days">{t!("Days to run", "Jours d’exécution")}</span>
                        <div class="chips">{(0u8..7).map(weekday).collect_view()}</div>
                        <p class="note">{t!("None selected means every day.", "Aucun jour choisi signifie tous les jours.")}</p>
                    </div>
                }.into_any(),
            }}
        </fieldset>
    }
}
