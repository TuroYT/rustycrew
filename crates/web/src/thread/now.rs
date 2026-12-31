//! What the thread is doing now, in quiet lines at the end of the conversation. Styles:
//! `styles/thread.css`.

use super::chat::Chat;
use super::words;
use super::work::call_of;
use crate::app::App;
use crate::clock::{Elapsed, ago, ago_long, is_now, now, upcoming};
use crate::router::Route;
use crate::state::thread::Row;
use crate::thread_actions::{unsettle, wake};
use crate::ui::{Glyph, Icon, InlineButton, InlineTone};
use leptos::prelude::*;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::{QueueResume, ResumeCancel, ResumeNow, SessionRestart, TurnInterrupt};
use rustycrew_proto::*;
use std::sync::Arc;
use std::time::Duration;

/// An agent that has not stopped after this long is not going to by itself.
const PATIENCE: i64 = 10_000;

/// Asks the agent of a thread to stop, and remembers it: the conversation says so until it
/// did.
pub fn stop(app: App, id: &ThreadId) {
    app.open.memory(id).stopped_at.set(Some(now()));
    app.run(TurnInterrupt {
        thread_id: id.clone(),
    });
}

#[component]
pub fn ThreadNow() -> impl IntoView {
    view! {
        <Attention/>
        <Stopping/>
        <Background/>
        <Rest/>
        <Limited/>
        <Paused/>
    }
}

/// One line: icon, what it is, a detail, then what can be done.
#[component]
fn Line(
    icon: Icon,
    #[prop(into)] title: Signal<String>,
    #[prop(optional, into)] detail: Option<Signal<String>>,
    #[prop(optional)] class: &'static str,
    /// Read out when it appears.
    #[prop(optional)]
    alert: bool,
    children: Children,
) -> impl IntoView {
    view! {
        <div class=format!("now-line {class}")>
            <Glyph icon/>
            <span class="truncate" dir="auto" role=alert.then_some("alert")>
                {title}
                {detail.map(|detail| view! { <span class="now-detail">{detail}</span> })}
            </span>
            <span class="now-actions">{children()}</span>
        </div>
    }
}

/// A thread started from this one waits for the user.
#[component]
fn Attention() -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let own = chat.id();
    let waiting = Memo::new(move |_| {
        let read = |thread: &Thread| {
            let origin = thread.origin.as_ref()?;
            let is_ours =
                origin.kind == OriginKind::Delegate && origin.thread_id.as_ref() == Some(&own);
            (is_ours && thread.status.needs_user())
                .then(|| (thread.id.clone(), thread.title.clone(), thread.status))
        };
        app.shell
            .threads
            .with(|threads| threads.values().find_map(|thread| thread.with(read)))
    });
    move || {
        waiting.get().map(|(id, title, status)| {
            let (icon, action) = if status == ThreadStatus::NeedsApproval {
                (Icon::ShieldQuestion, t!("Open approval", "Voir l’autorisation"))
            } else {
                (Icon::MessageCircle, t!("Open question", "Voir la question"))
            };
            let open = move |_| app.router.go(Route::Thread(id.clone()));
            view! {
                <Line icon title=tf!("{title} needs you", "Action requise : {title}") class="now-turn" alert=true>
                    <InlineButton on:click=open>{action}</InlineButton>
                </Line>
            }
        })
    }
}

/// Whether the turn that was asked to stop still runs.
fn is_stopping(stopped_at: Option<Millis>, busy: bool, started_at: Option<Millis>) -> bool {
    busy && stopped_at.is_some_and(|at| started_at.is_none_or(|started| started <= at))
}

#[component]
fn Stopping() -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let stopped_at = RwSignal::from(chat.memory().stopped_at);
    let since = Memo::new(move |_| {
        let started_at = chat
            .turns
            .with(|turns| turns.last().map(|turn| turn.started_at));
        let at = stopped_at.get();
        at.filter(|_| is_stopping(at, chat.status().is_busy(), started_at))
    });
    let late = RwSignal::new(false);
    Effect::new(move || {
        late.set(false);
        let Some(at) = since.get() else { return };
        let left = u64::try_from(PATIENCE - (now() - at)).unwrap_or(0);
        let timer = set_timeout_with_handle(
            move || {
                late.try_set(true);
            },
            Duration::from_millis(left),
        );
        if let Ok(timer) = timer {
            on_cleanup(move || timer.clear());
        }
    });
    let killing = RwSignal::new(false);
    let force = move |_| {
        killing.set(true);
        let reply = app.net.call(SessionRestart {
            thread_id: chat.id(),
        });
        leptos::task::spawn_local(async move {
            if let Err(error) = reply.await {
                app.ui.toasts.error(error.message);
            }
            killing.try_set(false);
        });
    };
    move || {
        let at = since.get()?;
        Some(if late.get() {
            view! {
                <Line
                    icon=Icon::TriangleAlert title=t!("Agent not responding to Stop", "L’agent ne répond pas à l’arrêt").to_owned() class="now-warning"
                    detail=Signal::stored(t!("It may be short on memory. Force stop kills its processes.", "Il manque peut-être de mémoire. L’arrêt forcé tue ses processus.").to_owned())
                    alert=true
                >
                    <Show when=move || chat.can_act()>
                        <InlineButton tone=InlineTone::Destructive disabled=killing on:click=force>
                            {move || if killing.get() { t!("Force stopping...", "Arrêt forcé...") } else { t!("Force stop", "Forcer l’arrêt") }}
                        </InlineButton>
                    </Show>
                </Line>
            }
            .into_any()
        } else {
            view! {
                <Line icon=Icon::CircleStop title=t!("Stopping", "Arrêt en cours").to_owned()><Elapsed start=at/></Line>
            }
            .into_any()
        })
    }
}

/// Work that goes on by itself: its name, and since when.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Job {
    id: ItemId,
    label: String,
    since: Millis,
    is_command: bool,
}

fn jobs(rows: &[Arc<Row>]) -> Vec<Job> {
    let read = |row: &Arc<Row>| {
        let is_open = row.body.with_untracked(ItemBody::is_open);
        if !is_open {
            return None;
        }
        row.body.with(|body| {
            call_of(body, |call| {
                (call.background && call.is_running()).then(|| Job {
                    id: row.id.clone(),
                    label: label(call),
                    since: row.created_at,
                    is_command: call.kind == ToolKind::Command,
                })
            })
            .flatten()
        })
    };
    rows.iter().filter_map(read).collect()
}

/// What the call is, without saying again that it runs.
fn label(call: &ToolCall) -> String {
    let text = words::done(call);
    if text.trim().is_empty() {
        call.name.clone()
    } else {
        text
    }
}

fn heading(jobs: &[Job]) -> String {
    match jobs {
        [only] => tf!("Running · {}", "En cours · {}", only.label),
        many => tf!(
            "{} running in the background",
            "{} en cours en arrière-plan",
            many.len()
        ),
    }
}

/// Commands and agents left running while the conversation goes on.
#[component]
fn Background() -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let rows = RwSignal::from(chat.state().rows);
    let jobs = Memo::new(move |_| rows.with(|rows| jobs(rows)));
    let open = RwSignal::new(false);
    let stopping = RwSignal::new(false);
    // Stopping them ends the agent: not while it works on something else.
    let can_stop = Memo::new(move |_| chat.can_act() && !chat.status().is_busy());
    let stop = move |_| {
        stopping.set(true);
        let reply = app.net.call(TurnInterrupt {
            thread_id: chat.id(),
        });
        leptos::task::spawn_local(async move {
            if let Err(error) = reply.await {
                app.ui.toasts.error(error.message);
            }
            stopping.try_set(false);
        });
    };
    let since = Memo::new(move |_| jobs.with(|jobs| jobs.iter().map(|job| job.since).min()));
    let icon = Memo::new(move |_| {
        if jobs.with(|jobs| jobs.iter().all(|job| job.is_command)) {
            Icon::Terminal
        } else {
            Icon::CircleDashed
        }
    });
    let list = move || {
        let line = |job: Job| {
            view! { <li><span class="truncate">{job.label}</span><Elapsed start=job.since/></li> }
        };
        view! { <ul class="now-list">{jobs.get().into_iter().map(line).collect_view()}</ul> }
    };
    let many = Memo::new(move |_| jobs.with(|jobs| jobs.len() > 1));
    view! {
        {move || since.get().map(|since| view! {
            <Line icon=icon.get() title=Signal::derive(move || jobs.with(|jobs| heading(jobs)))>
                <Elapsed start=since/>
                <Show when=move || many.get()>
                    <InlineButton
                        attr:aria-expanded=move || if open.get() { "true" } else { "false" }
                        on:click=move |_| open.update(|open| *open = !*open)
                    >
                        {move || if open.get() { t!("Hide", "Masquer") } else { t!("Show", "Afficher") }}
                    </InlineButton>
                </Show>
                <Show when=move || can_stop.get()>
                    <InlineButton disabled=stopping on:click=stop>
                        {move || if stopping.get() { t!("Stopping...", "Arrêt...") } else { t!("Stop", "Arrêter") }}
                    </InlineButton>
                </Show>
            </Line>
        })}
        <Show when=move || many.get() && open.get()>{list}</Show>
    }
}

/// `Snoozed, 3h left`, `Snoozed until you wake it`
fn snoozed(now: Millis, until_at: Millis) -> String {
    if until_at >= SNOOZE_FOREVER {
        return t!(
            "Snoozed until you wake it",
            "En pause jusqu’à votre réveil manuel"
        )
        .to_owned();
    }
    let left = ago(until_at, now);
    if is_now(&left) {
        t!("Snoozed, waking now", "En pause, réveil imminent").to_owned()
    } else {
        tf!("Snoozed, {left} left", "En pause, encore {left}")
    }
}

/// The thread is out of the way: settled or snoozed.
#[component]
fn Rest() -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let state = Memo::new(move |_| {
        let now = app.clock.now.get();
        chat.thread.with(|thread| {
            let thread = thread.as_ref()?;
            if let Some(until) = thread.snoozed_until.filter(|until| *until > now) {
                return Some((
                    Icon::AlarmClock,
                    snoozed(now, until),
                    t!("Wake now", "Réveiller"),
                ));
            }
            let at = thread.settled_at?;
            Some((
                Icon::CircleCheck,
                tf!("Settled {}", "Classé {}", ago_long(now, at)),
                t!("Unsettle", "Rouvrir"),
            ))
        })
    });
    move || {
        state.get().map(|(icon, title, action)| {
            let act = move |_| {
                let ids = [chat.id()];
                if icon == Icon::AlarmClock {
                    wake(app, &ids);
                } else {
                    unsettle(app, &ids);
                }
            };
            view! {
                <Line icon title>
                    <Show when=move || chat.can_act()>
                        <span aria-hidden="true">"·"</span>
                        <InlineButton on:click=act>{action}</InlineButton>
                    </Show>
                </Line>
            }
        })
    }
}

/// The plan of a thread that waits to go on, stopped by the usage limit or cut off by a
/// restart, and whether its time is certain.
fn waiting(thread: &Thread) -> Option<(AutoResume, bool)> {
    let plan = thread.auto_resume.clone()?;
    if plan.restart {
        return (thread.status == ThreadStatus::Idle).then_some((plan, true));
    }
    let Some(StatusReason::UsageLimited { resets_at }) = thread.reason else {
        return None;
    };
    (thread.status == ThreadStatus::Failed).then_some((plan, resets_at.is_some()))
}

/// What the line says, with the time already in words.
fn limit_title(at: Option<String>, known: bool, restart: bool) -> String {
    match at {
        Some(at) if restart => tf!(
            "Cut off by a restart, resumes at {at}",
            "Coupé par un redémarrage, reprise : {at}"
        ),
        None if restart => t!("Cut off by a restart", "Coupé par un redémarrage").to_owned(),
        Some(at) if known => tf!("Resumes at {at}", "Reprise : {at}"),
        Some(at) => tf!("Tries again at {at}", "Nouvel essai : {at}"),
        None => t!(
            "Waiting for the usage limit",
            "En attente de la limite d’utilisation"
        )
        .to_owned(),
    }
}

/// The thread was stopped from outside: when it goes on by itself.
#[component]
fn Limited() -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let plan = Memo::new(move |_| chat.thread.with(|thread| waiting(thread.as_ref()?)));
    let format = app.prefs.memo(|p| p.time_format);
    let at = Memo::new(move |_| {
        plan.get()
            .filter(|(plan, _)| app.shell.settings.with(|settings| settings.resumes(plan)))
            .and_then(|(plan, _)| plan.at)
    });
    let title = Signal::derive(move || {
        let known = plan.with(|plan| plan.as_ref().is_some_and(|(_, known)| *known));
        let time = at
            .get()
            .map(|at| upcoming(app.clock.now.get(), at, format.get()));
        let restart = plan.with(|plan| plan.as_ref().is_some_and(|(plan, _)| plan.restart));
        limit_title(time, known, restart)
    });
    let shown = Memo::new(move |_| plan.with(Option::is_some));
    view! {
        <Show when=move || shown.get()>
            <Line icon=Icon::AlarmClock title>
                <Show when=move || chat.can_act()>
                    <Show when=move || at.get().is_some()>
                        <span aria-hidden="true">"·"</span>
                        <InlineButton on:click=move |_| {
                            app.run(ResumeCancel { thread_id: chat.id() })
                        }>{common::CANCEL.get()}</InlineButton>
                    </Show>
                    <span aria-hidden="true">"·"</span>
                    <InlineButton on:click=move |_| {
                        app.run(ResumeNow { thread_id: chat.id() })
                    }>{t!("Resume now", "Reprendre maintenant")}</InlineButton>
                </Show>
            </Line>
        </Show>
    }
}

/// The queue waits for the user.
#[component]
fn Paused() -> impl IntoView {
    let chat = Chat::expect();
    let queue = RwSignal::from(chat.state().queue);
    let paused = Memo::new(move |_| {
        let settings = chat.app.shell.settings;
        let paused = chat.thread.with(|thread| {
            thread.as_ref().is_some_and(|thread| {
                // The queue goes on by itself with the thread.
                let follows = waiting(thread).is_some_and(|(plan, _)| {
                    let automatic = settings.with(|settings| settings.resumes(&plan));
                    automatic && plan.unpause && plan.at.is_some()
                });
                thread.queue_paused && !follows
            })
        });
        paused && queue.with(|queue| !queue.is_empty())
    });
    let resume = move |_| {
        chat.app.run(QueueResume {
            thread_id: chat.id(),
        });
    };
    view! {
        <Show when=move || paused.get()>
            <Line icon=Icon::Pause title=t!("Queue paused", "File en pause").to_owned()>
                <Show when=move || chat.can_act()>
                    <span aria-hidden="true">"·"</span>
                    <InlineButton on:click=resume>{t!("Resume", "Reprendre")}</InlineButton>
                </Show>
            </Line>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_is_for_the_turn_it_was_asked_in() {
        assert!(!is_stopping(None, true, Some(1)));
        assert!(is_stopping(Some(5), true, Some(5)));
        assert!(is_stopping(Some(5), true, None));
        // The next turn started since.
        assert!(!is_stopping(Some(5), true, Some(6)));
        assert!(!is_stopping(Some(5), false, Some(1)));
    }

    #[test]
    fn a_limited_thread_says_when_it_goes_on() {
        let time = || Some("21:30".to_owned());
        assert_eq!(limit_title(time(), true, false), "Resumes at 21:30");
        assert_eq!(limit_title(time(), false, false), "Tries again at 21:30");
        assert_eq!(
            limit_title(None, true, false),
            "Waiting for the usage limit"
        );
        assert_eq!(
            limit_title(time(), true, true),
            "Cut off by a restart, resumes at 21:30"
        );
        assert_eq!(limit_title(None, true, true), "Cut off by a restart");
    }

    #[test]
    fn snoozing_says_how_long() {
        let hour = 3_600_000;
        assert_eq!(snoozed(0, 3 * hour), "Snoozed, 3h left");
        assert_eq!(snoozed(0, 1), "Snoozed, waking now");
        assert_eq!(snoozed(0, SNOOZE_FOREVER), "Snoozed until you wake it");
    }

    #[test]
    fn one_job_is_named_and_several_counted() {
        let job = |label: &str| Job {
            id: label.into(),
            label: label.into(),
            since: 0,
            is_command: true,
        };
        assert_eq!(heading(&[job("é")]), "Running · é");
        assert_eq!(
            heading(&[job("a"), job("b")]),
            "2 running in the background"
        );
    }
}
