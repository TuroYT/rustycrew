//! The scheduled tasks, a page of the settings. Styles: `styles/schedules.css`.

mod data;

use crate::app::{App, use_app};
use crate::clock::{Ago, full_date, now, until};
use crate::router::Route;
use crate::settings::config::ConfigPicker;
use crate::ui::{
    Button, Choice, Dialog, Icon, Kind, Question, Segmented, Select, SelectOption, Size, Switch,
    TextField,
};
use data::{Form, Unit, When, Where};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{ScheduleDelete, ScheduleRunNow, ScheduleSave};
use rustycrew_proto::{
    Millis, Recurrence, RunConfig, Schedule, ScheduleId, ScheduleTarget, WorkspaceKind,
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

/// Prompts that run on their own. Data: `Shell::schedules`, `ScheduleSave`.
#[component]
pub fn Schedules() -> impl IntoView {
    let app = use_app();
    let editing = RwSignal::new(None::<Option<Schedule>>);
    let ids = Memo::new(move |_| {
        let mut all = app.shell.schedules.get();
        data::order(&mut all);
        all.into_iter().map(|s| s.id).collect::<Vec<_>>()
    });
    let full = move || app.shell.full_access();
    view! {
        <div class="schedules">
            <Show when=move || full() && !ids.with(Vec::is_empty)>
                <Button icon=Icon::Plus size=Size::Sm on:click=move |_| editing.set(Some(None))>"New schedule"</Button>
            </Show>
            <Show
                when=move || !ids.with(Vec::is_empty)
                fallback=move || view! {
                    <div class="empty">
                        <p>"No schedule yet."</p>
                        <p class="note">
                            "A schedule sends a prompt to an agent on its own: every morning, every hour, or once at a time you pick."
                        </p>
                        <Show when=full>
                            <Button kind=Kind::Primary on:click=move |_| editing.set(Some(None))>"Create a schedule"</Button>
                        </Show>
                    </div>
                }
            >
                <ul class="schedule-list">
                    <For each=move || ids.get() key=|id| id.clone() let:id>
                        <Item id editing/>
                    </For>
                </ul>
            </Show>
        </div>
        {move || editing.get().map(|existing| view! {
            <Editor existing on_close=move || editing.set(None)/>
        })}
    }
}

fn target_text(app: App, target: &ScheduleTarget) -> String {
    match target {
        ScheduleTarget::NewThread { project_id, .. } => {
            let name = app
                .shell
                .project(project_id)
                .map_or_else(|| "a removed project".to_owned(), |p| p.name);
            format!("Starts a new thread in {name}")
        }
        ScheduleTarget::Thread { thread_id } => {
            let title = app
                .shell
                .thread(thread_id)
                .map_or_else(|| "a thread that no longer exists".to_owned(), |t| t.title);
            format!("Sends to the thread {title}")
        }
    }
}

#[component]
fn Item(id: ScheduleId, editing: RwSignal<Option<Option<Schedule>>>) -> impl IntoView {
    let app = use_app();
    let schedule = {
        let id = id.clone();
        Memo::new(move |_| {
            app.shell
                .schedules
                .with(|all| all.iter().find(|s| s.id == id).cloned())
        })
    };
    let bump = RwSignal::new(0u32);
    let running = RwSignal::new(false);
    let full = move || app.shell.full_access();
    let toggle = {
        let id = id.clone();
        move |enabled: bool| {
            // The newest copy, since it may have changed since the row was drawn.
            let Some(mut spec) = schedule.get_untracked().map(|s| s.spec) else {
                return;
            };
            spec.enabled = enabled;
            let reply = app.net.call(ScheduleSave {
                id: Some(id.clone()),
                spec,
            });
            spawn_local(async move {
                if let Err(error) = reply.await {
                    app.ui.toasts.error(error.message);
                    // Puts the switch back where the server has it.
                    let _ = bump.try_update(|n| *n += 1);
                }
            });
        }
    };
    let run_now = {
        let id = id.clone();
        move |_| {
            running.set(true);
            let reply = app.net.call(ScheduleRunNow { id: id.clone() });
            spawn_local(async move {
                match reply.await {
                    Ok(()) => app.ui.toasts.info("Run started"),
                    Err(error) => app.ui.toasts.error(error.message),
                }
                let _ = running.try_set(false);
            });
        }
    };
    let remove = {
        let id = id.clone();
        move |_| {
            let id = id.clone();
            let name = schedule
                .get_untracked()
                .map(|s| s.spec.name)
                .unwrap_or_default();
            app.ui.ask(
                Question::new(
                    format!("Delete \"{name}\"?"),
                    "It stops running. Threads it already started are kept.",
                ),
                vec![Choice::danger("Delete schedule", move || {
                    app.run(ScheduleDelete { id: id.clone() })
                })],
            );
        }
    };
    let edit = move |_| editing.set(Some(schedule.get_untracked()));
    move || {
        let current = schedule.get()?;
        let spec = current.spec.clone();
        let enabled = spec.enabled;
        let clock = app.clock.now;
        let when = data::recurrence_text(&spec.recurrence, |at| {
            full_date(at, app.prefs.with(|p| p.time_format))
        });
        let next = move || match (enabled, current.next_run_at) {
            (false, _) => "Paused".to_owned(),
            (true, Some(at)) => format!(
                "Next run {} ({})",
                full_date(at, app.prefs.with(|p| p.time_format)),
                until(clock.get(), at)
            ),
            (true, None) => "No run is planned".to_owned(),
        };
        let last = current.last_run_at.map(|at| {
            let thread = current.last_thread_id.clone();
            view! {
                <p class="note">
                    "Last run " <Ago at/>
                    {thread.map(|id| view! {
                        ". " <a href=app.router.href(Route::Thread(id))>"Open its thread"</a>
                    })}
                </p>
            }
        });
        let failed = current.last_error.clone().map(|error| view! {
            <p class="note-error" role="status" dir="auto">{format!("The last run failed: {error}")}</p>
        });
        let target = target_text(app, &spec.target);
        let name = spec.name.clone();
        let toggle = toggle.clone();
        Some(view! {
            <li class="schedule" class:schedule-paused=!enabled>
                <div class="schedule-main">
                    <h2 dir="auto">{spec.name}</h2>
                    <p>{when}</p>
                    <p class="note" dir="auto">{target}</p>
                    <p class="schedule-next">{next}</p>
                    {last}
                    {failed}
                </div>
                <div class="schedule-actions">
                    {move || {
                        bump.track();
                        view! {
                            <Switch
                                label=format!("Run {name} automatically") checked=enabled
                                on_change=toggle.clone() disabled=Signal::derive(move || !full())
                            />
                        }
                    }}
                    <Button icon=Icon::Play busy=running disabled=Signal::derive(move || !full()) on:click=run_now.clone()>"Run now"</Button>
                    <Button icon=Icon::Pencil disabled=Signal::derive(move || !full()) on:click=edit>"Edit"</Button>
                    <Button icon=Icon::Trash2 kind=Kind::DestructiveOutline disabled=Signal::derive(move || !full()) on:click=remove.clone()>
                        "Delete"
                    </Button>
                </div>
            </li>
        })
    }
}

/// The dialog that creates or edits a schedule.
#[component]
fn Editor(existing: Option<Schedule>, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let app = use_app();
    let id = existing.as_ref().map(|s| s.id.clone());
    let general = app
        .shell
        .settings
        .with_untracked(|s| (s.default_config.clone(), s.default_workspace));
    let spec = existing.map(|s| s.spec);
    let (every_value, every_unit) = match spec.as_ref().map(|s| &s.recurrence) {
        Some(Recurrence::Every { minutes }) => {
            let (n, unit) = data::split_minutes(*minutes);
            (n.to_string(), unit)
        }
        _ => ("1".to_owned(), Unit::Hours),
    };
    let (when, once, time, weekdays) = match spec.as_ref().map(|s| &s.recurrence) {
        Some(Recurrence::Once { at }) => (When::Once, local_input(*at), "09:00".to_owned(), vec![]),
        Some(Recurrence::Every { .. }) => (When::Every, String::new(), "09:00".to_owned(), vec![]),
        Some(Recurrence::Daily {
            hour,
            minute,
            weekdays,
        }) => (
            When::Daily,
            String::new(),
            data::clock_text(*hour, *minute),
            weekdays.clone(),
        ),
        None => (When::Daily, String::new(), "09:00".to_owned(), vec![]),
    };
    let (target, project, config, workspace, thread) = match spec.as_ref().map(|s| &s.target) {
        Some(ScheduleTarget::NewThread {
            project_id,
            config,
            workspace,
        }) => (
            Where::NewThread,
            Some(project_id.clone()),
            config.clone(),
            *workspace,
            None,
        ),
        Some(ScheduleTarget::Thread { thread_id }) => (
            Where::Thread,
            None,
            general.0.clone(),
            general.1,
            Some(thread_id.clone()),
        ),
        None => {
            let project = untrack(|| app.current_project()).or_else(|| {
                app.shell
                    .projects
                    .with_untracked(|p| p.first().map(|p| p.id.clone()))
            });
            (
                Where::NewThread,
                project,
                general.0.clone(),
                general.1,
                None,
            )
        }
    };
    let time_zone = StoredValue::new(spec.as_ref().and_then(|s| s.time_zone.clone()));
    let name = RwSignal::new(spec.as_ref().map(|s| s.name.clone()).unwrap_or_default());
    let prompt = RwSignal::new(spec.as_ref().map(|s| s.prompt.clone()).unwrap_or_default());
    let enabled = RwSignal::new(spec.as_ref().is_none_or(|s| s.enabled));
    let when = RwSignal::new(when);
    let once = RwSignal::new(once);
    let every_value = RwSignal::new(every_value);
    let every_unit = RwSignal::new(every_unit);
    let time = RwSignal::new(time);
    let weekdays = RwSignal::new(weekdays);
    let target = RwSignal::new(target);
    let project = RwSignal::new(project);
    let config = RwSignal::new(config);
    let workspace = RwSignal::new(workspace);
    let thread = RwSignal::new(thread);
    let problem = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);
    let title = if id.is_some() {
        "Edit schedule"
    } else {
        "New schedule"
    };
    let save = move || {
        let form = Form {
            name: name.get_untracked(),
            prompt: prompt.get_untracked(),
            enabled: enabled.get_untracked(),
            when: when.get_untracked(),
            once: once.get_untracked(),
            every_value: every_value.get_untracked(),
            every_unit: every_unit.get_untracked(),
            time: time.get_untracked(),
            weekdays: weekdays.get_untracked(),
            target: target.get_untracked(),
            project: project.get_untracked(),
            config: config.get_untracked(),
            workspace: workspace.get_untracked(),
            thread: thread.get_untracked(),
            time_zone: time_zone.get_value(),
        };
        let spec = match data::build(&form, now(), local_millis) {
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
    let footer = move || {
        view! {
            <Button on:click=move |_| on_close.run(())>"Cancel"</Button>
            <Button kind=Kind::Primary busy=saving on:click=move |_| save()>"Save schedule"</Button>
        }
        .into_any()
    };
    let projects = Signal::derive(move || {
        app.shell.projects.with(|list| {
            list.iter()
                .map(|p| SelectOption::new(p.id.as_str(), p.name.clone()))
                .collect::<Vec<_>>()
        })
    });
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
        data::thread_choices(&all, name, thread.get().as_ref())
            .into_iter()
            .map(|(id, label)| SelectOption::new(id.as_str(), label))
            .collect::<Vec<_>>()
    });
    let units: Vec<(Unit, &'static str)> = Unit::ALL.iter().map(|u| (*u, u.label())).collect();
    let weekday_buttons = (0u8..7)
        .map(|day| {
            view! {
                <button
                    type="button" class="chip" aria-pressed=move || weekdays.with(|d| d.contains(&day)).to_string()
                    on:click=move |_| weekdays.update(|d| *d = data::toggle_weekday(d, day))
                >
                    {data::WEEKDAYS[usize::from(day)]}
                </button>
            }
        })
        .collect_view();
    view! {
        <Dialog title=title size="large" on_close=move |()| on_close.run(()) footer=Box::new(footer)>
            <TextField label="Name" value=name placeholder="Morning check" autofocus=true/>
            <div class="field">
                <label for="schedule-prompt">"Prompt"</label>
                <textarea id="schedule-prompt" class="input" rows="4" bind:value=prompt placeholder="Run the tests and tell me what broke."></textarea>
                <p class="note">"Sent as a message each time the schedule runs."</p>
            </div>
            <fieldset class="schedule-field">
                <legend>"When"</legend>
                <Segmented
                    label="When" options=vec![(When::Daily, "Every day"), (When::Every, "Every so often"), (When::Once, "Once")]
                    value=when on_change=move |w| when.set(w)
                />
                {move || match when.get() {
                    When::Once => view! {
                        <div class="field">
                            <label for="schedule-once">"Date and time"</label>
                            <input id="schedule-once" class="input" type="datetime-local" bind:value=once/>
                            <p class="note">"In this browser's time zone."</p>
                        </div>
                    }.into_any(),
                    When::Every => view! {
                        <div class="schedule-every">
                            <div class="field">
                                <label for="schedule-every">"Run every"</label>
                                <input id="schedule-every" class="input" type="text" inputmode="numeric" autocomplete="off" bind:value=every_value/>
                            </div>
                            <Segmented
                                label="Unit" options=units.clone()
                                value=every_unit on_change=move |u| every_unit.set(u)
                            />
                        </div>
                    }.into_any(),
                    When::Daily => view! {
                        <div class="field">
                            <label for="schedule-time">"Time of day"</label>
                            <input id="schedule-time" class="input" type="time" bind:value=time/>
                            <p class="note">"On the server's clock, not this browser's."</p>
                        </div>
                        <div class="field" role="group" aria-labelledby="schedule-days">
                            <span class="setting-label" id="schedule-days">"On these days"</span>
                            <div class="chips">{weekday_buttons.clone()}</div>
                            <p class="note">"None selected means every day."</p>
                        </div>
                    }.into_any(),
                }}
            </fieldset>
            <fieldset class="schedule-field">
                <legend>"Where it runs"</legend>
                <Segmented
                    label="Where it runs" options=vec![(Where::NewThread, "A new thread each time"), (Where::Thread, "An existing thread")]
                    value=target on_change=move |t| target.set(t)
                />
                {move || match target.get() {
                    Where::NewThread => view! {
                        <div class="field">
                            <span class="setting-label">"Project"</span>
                            <Select
                                options=projects label="Project" placeholder="Choose a project"
                                value=Signal::derive(move || project.get().map(|p| p.to_string()).unwrap_or_default())
                                on_change=move |p: String| project.set(Some(p.into()))
                            />
                        </div>
                        <ConfigPicker value=config on_change=move |next: RunConfig| config.set(next)/>
                        <div class="field">
                            <span class="setting-label">"Where it works"</span>
                            <Segmented
                                label="Where it works"
                                options=vec![(WorkspaceKind::Local, "Project folder"), (WorkspaceKind::Worktree, "Worktree")]
                                value=workspace on_change=move |w| workspace.set(w)
                            />
                        </div>
                    }.into_any(),
                    Where::Thread => view! {
                        <div class="field">
                            <span class="setting-label">"Thread"</span>
                            <Select
                                options=threads label="Thread" placeholder="Choose a thread"
                                value=Signal::derive(move || thread.get().map(|t| t.to_string()).unwrap_or_default())
                                on_change=move |t: String| thread.set(Some(t.into()))
                            />
                            <p class="note">"An archived thread refuses messages, so schedules cannot send to one."</p>
                        </div>
                    }.into_any(),
                }}
            </fieldset>
            <Switch label="Run automatically" checked=enabled on_change=move |on| enabled.set(on) hint="Turn it off to keep the schedule without running it."/>
            {move || problem.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
        </Dialog>
    }
}
