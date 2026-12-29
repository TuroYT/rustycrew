//! The rows of a conversation that are neither calls nor messages of the user. Styles:
//! `styles/thread.css`.

use super::ansi;
use super::approval::Reply;
use super::chat::Chat;
use super::export::answered;
use super::markdown::{Linked, Markdown};
use super::message::Said;
use super::plan::PlanCard;
use super::words::flat;
use super::work::Line;
use crate::clock::{Elapsed, Timestamp, short_duration};
use crate::state::thread::Row;
use crate::ui::{Button, Glyph, Icon, Kind, Popover, Size, Spinner, button_classes};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::TurnInterrupt;
use rustycrew_proto::*;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Lines of a setup shown as it goes on.
const TAIL: usize = 4;

/// What a row is never changes, its content does. Rows of a subagent nest their own, hence
/// the erased type.
pub fn row_view(row: Arc<Row>) -> AnyView {
    let body = RwSignal::from(row.body.clone());
    let at = row.created_at;
    match row.body.get_untracked() {
        ItemBody::User { .. } => view! { <Said row/> }.into_any(),
        ItemBody::Assistant { .. } => view! { <Answer row/> }.into_any(),
        ItemBody::Tool(_) | ItemBody::Reasoning { .. } => {
            view! { <Line row live=false/> }.into_any()
        }
        ItemBody::Todo { .. } => view! { <Todo row/> }.into_any(),
        ItemBody::Plan { .. } => view! { <Plan row/> }.into_any(),
        ItemBody::Notice { .. } => (move || match body.get() {
            ItemBody::Notice { level, text } => Some(notice(level, text, at)),
            _ => None,
        })
        .into_any(),
        ItemBody::Answered { .. } => view! { <Answered row/> }.into_any(),
        ItemBody::Setup { .. } => view! { <Setup row/> }.into_any(),
        ItemBody::Compacted { .. } => (move || match body.get() {
            ItemBody::Compacted {
                state,
                before,
                after,
                reason,
            } => Some(compacted(state, before.zip(after), reason, at)),
            _ => None,
        })
        .into_any(),
        ItemBody::Unknown => notice(
            NoticeLevel::Info,
            t!(
                "Update to see this step",
                "Mettez à jour pour voir cette étape"
            )
            .to_owned(),
            at,
        )
        .into_any(),
    }
}

#[component]
fn Answer(row: Arc<Row>) -> impl IntoView {
    let body = RwSignal::from(row.body.clone());
    let text = RwSignal::from(row.text.clone());
    let blank = RwSignal::from(row.blank.clone());
    let streaming = Memo::new(move |_| body.with(ItemBody::is_open));
    view! {
        <article class="answer">
            <Markdown text streaming/>
            <Show when=move || blank.get() && !streaming.get()>
                <p class="muted">{t!("(empty response)", "(réponse vide)")}</p>
            </Show>
        </article>
    }
}

/// `Tasks 3/7 · Write the tests`, or `Tasks 7/7`.
fn progress(steps: &[PlanStep]) -> String {
    let done = steps
        .iter()
        .filter(|s| s.status == StepStatus::Done)
        .count();
    let count = t!(
        format!("Tasks {done}/{}", steps.len()),
        format!("Tâches {done}/{}", steps.len())
    );
    match current(steps) {
        Some(step) => format!("{count} · {}", flat(&step.text)),
        None => count,
    }
}

/// The step the agent is at, or the next one.
pub fn current(steps: &[PlanStep]) -> Option<&PlanStep> {
    let with = |status| steps.iter().find(|step| step.status == status);
    with(StepStatus::Active).or_else(|| with(StepStatus::Pending))
}

/// The mark of a step, and its state in words.
pub fn mark(status: StepStatus) -> (Icon, &'static str) {
    match status {
        StepStatus::Done => (Icon::Check, t!("Done", "Terminé")),
        StepStatus::Active => (Icon::CircleDot, t!("In progress", "En cours")),
        StepStatus::Pending => (Icon::Circle, t!("To do", "À faire")),
    }
}

/// The steps of a to-do list, one per line. The mark of one that gets done is drawn.
#[component]
pub fn Steps(#[prop(into)] steps: Signal<Vec<PlanStep>>) -> impl IntoView {
    let all = move || {
        let names = |steps: &Vec<PlanStep>| {
            let texts = steps.iter().map(|step| step.text.clone());
            texts.enumerate().collect::<Vec<_>>()
        };
        steps.with(names)
    };
    let step = move |(at, text): (usize, String)| {
        let status = Memo::new(move |_| {
            steps.with(|steps| {
                steps
                    .get(at)
                    .map_or(StepStatus::Pending, |step| step.status)
            })
        });
        let seen = Memo::new(move |before: Option<&bool>| {
            before.is_some() && status.get() == StepStatus::Done
        });
        let class = move || match status.get() {
            StepStatus::Done => "step step-done",
            StepStatus::Active => "step step-active",
            StepStatus::Pending => "step",
        };
        view! {
            <li class=class class:drawn=seen>
                <Glyph icon=Signal::derive(move || mark(status.get()).0)/>
                <span class="unseen">{move || t!(format!("{}: ", mark(status.get()).1), format!("{} : ", mark(status.get()).1))}</span>
                <span dir="auto">{text}</span>
            </li>
        }
    };
    view! { <ol class="steps"><For each=all key=Clone::clone children=step/></ol> }
}

/// The to-do list of the agent, on one line.
#[component]
fn Todo(row: Arc<Row>) -> impl IntoView {
    let chat = Chat::expect();
    let body = RwSignal::from(row.body.clone());
    let at = row.created_at;
    let fold = chat.fold(&format!("todo {}", row.id), false);
    let steps = Memo::new(move |_| {
        body.with(|body| match body {
            ItemBody::Todo { steps } => steps.clone(),
            _ => Vec::new(),
        })
    });
    view! {
        <Show when=move || steps.with(|steps| !steps.is_empty())>
            <button
                type="button" class="line"
                aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
            >
                <span class="line-icon"><Glyph icon=Icon::ListTodo/></span>
                <span class="line-label" dir="auto">{move || steps.with(|steps| progress(steps))}</span>
                <span class="line-end">
                    <Timestamp at/>
                    <span class="chevron" class:open=move || fold.open.get()>
                        <Glyph icon=Icon::ChevronRight/>
                    </span>
                </span>
            </button>
            <Show when=move || fold.open.get()>
                <div class="line-details"><Steps steps/></div>
            </Show>
        </Show>
    }
}

#[component]
fn Plan(row: Arc<Row>) -> impl IntoView {
    let chat = Chat::expect();
    let body = RwSignal::from(row.body.clone());
    let markdown = Memo::new(move |_| {
        body.with(|body| match body {
            ItemBody::Plan { markdown } => markdown.clone(),
            _ => String::new(),
        })
    });
    let key = StoredValue::new(row.id.to_string());
    let turn = StoredValue::new(row.turn_id.clone());
    let requests = RwSignal::from(chat.state().requests);
    let rows = RwSignal::from(chat.state().rows);
    // The last plan of the turn is the one to approve.
    let asked = Memo::new(move |_| {
        let request = requests.with(|requests| {
            requests
                .iter()
                .find(|request| {
                    matches!(request.body, RequestBody::Plan { .. })
                        && turn.with_value(|turn| turn.as_ref() == Some(&request.turn_id))
                })
                .map(|request| request.id.clone())
        })?;
        let last = rows.with(|rows| {
            rows.iter()
                .rev()
                .filter(|row| turn.with_value(|turn| *turn == row.turn_id))
                .find(|row| {
                    row.body
                        .with_untracked(|b| matches!(b, ItemBody::Plan { .. }))
                })
                .is_some_and(|row| key.with_value(|key| row.id.as_str() == key))
        });
        last.then_some(request)
    });
    let reply = Memo::new_with_compare(
        move |_| asked.get().map(|id| Reply::to(chat, id)),
        |_, _| true,
    );
    move || view! { <PlanCard key=key.get_value() markdown=markdown.get() reply/> }
}

/// Questions of the agent, with what the user answered.
#[component]
fn Answered(row: Arc<Row>) -> impl IntoView {
    let chat = Chat::expect();
    let body = RwSignal::from(row.body.clone());
    let fold = chat.fold(&format!("answered {}", row.id), false);
    let at = row.created_at;
    move || {
        let ItemBody::Answered { questions, answers } = body.get() else {
            return None;
        };
        let (question, answer) = short_answer(&questions, &answers);
        let whole = StoredValue::new(answered(&questions, &answers));
        Some(view! {
            <button
                type="button" class="line"
                aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
            >
                <span class="line-icon"><Glyph icon=Icon::MessageCircle/></span>
                <span class="line-label" dir="auto">
                    <span class="answered-question">{question}</span>
                    <span class="answered-answer">{answer}</span>
                </span>
                <span class="line-end">
                    <Timestamp at/>
                    <span class="chevron" class:open=move || fold.open.get()>
                        <Glyph icon=Icon::ChevronRight/>
                    </span>
                </span>
            </button>
            <Show when=move || fold.open.get()>
                <div class="line-details thought">
                    <Markdown text=Signal::stored(whole.get_value()) streaming=false/>
                </div>
            </Show>
        })
    }
}

/// The first question and all the answers, on one line.
fn short_answer(
    questions: &[Question],
    answers: &BTreeMap<String, Vec<String>>,
) -> (String, String) {
    let question = match questions {
        [] => String::new(),
        [only] => flat(&only.text),
        [first, rest @ ..] => t!(
            format!("{} (+{} more)", flat(&first.text), rest.len()),
            format!("{} (+{} autres)", flat(&first.text), rest.len())
        ),
    };
    let given: Vec<String> = questions
        .iter()
        .filter_map(|question| answers.get(&question.id))
        .flatten()
        .map(|answer| flat(answer))
        .collect();
    let answer = if given.is_empty() {
        t!("No answer", "Aucune réponse").to_owned()
    } else {
        given.join(", ")
    };
    (question, answer)
}

pub fn notice(level: NoticeLevel, text: String, at: Millis) -> impl IntoView {
    let (class, icon) = match level {
        NoticeLevel::Info => ("line line-wraps", Icon::Zap),
        NoticeLevel::Warning => ("line line-wraps line-warning", Icon::CircleAlert),
        NoticeLevel::Error => ("line line-wraps line-error", Icon::CircleAlert),
    };
    view! {
        <p class=class>
            <span class="line-icon"><Glyph icon/></span>
            <span class="line-label" dir="auto"><Linked text/></span>
            <span class="line-end"><Timestamp at/></span>
        </p>
    }
}

/// `84k`, `1.2m`
fn tokens(count: u64) -> String {
    crate::composer::meter::compact(count)
}

fn compacted(
    state: CompactState,
    counts: Option<(u64, u64)>,
    reason: Option<String>,
    at: Millis,
) -> impl IntoView {
    let label = match state {
        CompactState::Running => t!("Compacting context", "Compaction du contexte").to_owned(),
        CompactState::Done => t!("Context compacted", "Contexte compacté").to_owned(),
        CompactState::Failed => match reason.filter(|reason| !reason.trim().is_empty()) {
            Some(reason) => t!(
                format!("Context compaction failed · {}", flat(&reason)),
                format!("Échec de la compaction du contexte · {}", flat(&reason))
            ),
            None => t!(
                "Context compaction failed",
                "Échec de la compaction du contexte"
            )
            .to_owned(),
        },
        CompactState::Stopped => t!(
            "Context compaction stopped",
            "Compaction du contexte arrêtée"
        )
        .to_owned(),
        CompactState::Unknown => t!("Context compaction", "Compaction du contexte").to_owned(),
    };
    let failed = state == CompactState::Failed;
    let icon = if failed {
        Icon::CircleAlert
    } else {
        Icon::Minimize2
    };
    let running = state == CompactState::Running;
    view! {
        <p class="line" class:line-error=failed role=running.then_some("status")>
            <span class="line-icon"><Glyph icon/></span>
            <span class="line-label">
                <span class:shine=running data-text=label.clone()>{label.clone()}</span>
                {counts.filter(|_| state == CompactState::Done).map(|(before, after)| view! {
                    <span class="compacted tabular">
                        {tokens(before)}<Glyph icon=Icon::ArrowRight/><span class="unseen">{t!(" to ", " à ")}</span>
                        {tokens(after)}{t!(" tokens", " tokens")}
                    </span>
                })}
            </span>
            <span class="line-end"><Timestamp at/></span>
        </p>
    }
}

/// How far the worktree of the thread is.
#[component]
fn Setup(row: Arc<Row>) -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let body = RwSignal::from(row.body.clone());
    let output = RwSignal::from(row.text.clone());
    let open = Memo::new(move |_| body.with(ItemBody::is_open));
    let failed = Memo::new(move |_| {
        body.with(|body| match body {
            ItemBody::Setup { steps, .. } => {
                steps.iter().any(|step| step.state == SetupState::Failed)
            }
            _ => false,
        })
    });
    let start = row.created_at;
    let ended = Memo::new(move |_| {
        body.with(|body| match body {
            ItemBody::Setup { steps, .. } if !body.is_open() => Some(
                steps
                    .iter()
                    .filter_map(|step| step.ended_at)
                    .max()
                    .unwrap_or(start),
            ),
            _ => None,
        })
    });
    let steps = move || {
        let steps = body.with(|body| match body {
            ItemBody::Setup { steps, .. } => steps.clone(),
            _ => Vec::new(),
        });
        steps.into_iter().map(setup_step).collect_view()
    };
    let tail = Memo::new(move |_| {
        let shown = open.get() || failed.get();
        shown.then(|| output.with(|text| ansi::tail(text.trim_end(), TAIL).0.to_owned()))
    });
    let terminal = move |_| {
        if let Some(thread) = chat.thread.get_untracked() {
            app.open_terminal(&thread.project_id, None);
        }
    };
    let cancel = move |_| {
        app.run(TurnInterrupt {
            thread_id: chat.id(),
        });
    };
    let title = move || {
        match (open.get(), failed.get()) {
        (true, _) => view! {
            <span class="shine" data-text=t!("Setting up worktree…", "Préparation du worktree…")>{t!("Setting up worktree…", "Préparation du worktree…")}</span>
        }
        .into_any(),
        (false, true) => t!("Worktree setup failed", "La préparation du worktree a échoué").into_any(),
        (false, false) => t!("Worktree ready", "Worktree prêt").into_any(),
    }
    };
    view! {
        <section class="setup" aria-label=t!("Worktree setup", "Préparation du worktree")>
            <p class="setup-head">{title}<Elapsed start end=ended/></p>
            <ol class="steps">{steps}</ol>
            {move || tail.get().filter(|text| !text.is_empty()).map(|text| view! {
                <pre class="setup-output">{ansi::view(&text)}</pre>
            })}
            <footer>
                <Popover
                    label=t!("Worktree details", "Détails du worktree") class=button_classes(Kind::GhostMuted, Size::Xs)
                    content=move |_| view! { <Place/> }.into_any()
                >
                    {t!("Details", "Détails")}
                </Popover>
                <Show when=move || chat.can_act()>
                    <Button kind=Kind::GhostMuted size=Size::Xs on:click=terminal>{t!("Open terminal", "Ouvrir le terminal")}</Button>
                    <Show when=move || open.get()>
                        <Button kind=Kind::GhostMuted size=Size::Xs on:click=cancel>{t!("Cancel", "Annuler")}</Button>
                    </Show>
                </Show>
            </footer>
        </section>
    }
}

fn setup_step(step: SetupStep) -> impl IntoView {
    let (mark, class, state) = match step.state {
        SetupState::Pending => (Some(Icon::Circle), "step", t!("To do", "À faire")),
        SetupState::Running => (None, "step step-active", t!("In progress", "En cours")),
        SetupState::Done => (Some(Icon::Check), "step step-done", t!("Done", "Terminé")),
        SetupState::Failed => (Some(Icon::X), "step step-failed", t!("Failed", "Échec")),
        SetupState::Skipped => (Some(Icon::Minus), "step", t!("Skipped", "Ignoré")),
        SetupState::Unknown => (
            Some(Icon::CircleHelp),
            "step",
            t!("Unknown state", "État inconnu"),
        ),
    };
    let took = step
        .started_at
        .zip(step.ended_at)
        .map(|(start, end)| short_duration(end - start));
    view! {
        <li class=class>
            {match mark {
                Some(icon) => view! { <Glyph icon/> }.into_any(),
                None => view! { <Spinner/> }.into_any(),
            }}
            <span class="unseen">{t!(format!("{state}: "), format!("{state} : "))}</span>
            <span dir="auto">{step.label}</span>
            {(step.state == SetupState::Skipped).then(|| view! { <span class="muted">{t!("skipped", "ignoré")}</span> })}
            {took.map(|took| view! { <span class="step-time tabular">{took}</span> })}
        </li>
    }
}

/// Where the worktree is.
#[component]
fn Place() -> impl IntoView {
    let chat = Chat::expect();
    let facts = chat.thread.get_untracked().map(|thread| {
        let project = chat.app.shell.project(&thread.project_id).map(|p| p.name);
        [
            (t!("Project", "Projet"), project),
            (t!("Branch", "Branche"), thread.workspace.branch),
            (t!("Path", "Chemin"), Some(thread.workspace.path)),
        ]
    });
    let line = |(name, value): (&'static str, Option<String>)| {
        value.map(|value| view! { <dt>{name}</dt><dd>{value}</dd> })
    };
    view! { <dl class="fields">{facts.map(|facts| facts.map(line).collect_view())}</dl> }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(status: StepStatus, text: &str) -> PlanStep {
        PlanStep {
            text: text.into(),
            status,
        }
    }

    #[test]
    fn steps_are_counted_and_the_current_one_named() {
        use StepStatus::*;
        assert_eq!(progress(&[]), "Tasks 0/0");
        assert_eq!(progress(&[step(Done, "a")]), "Tasks 1/1");
        assert_eq!(progress(&[step(Pending, "é")]), "Tasks 0/1 · é");
        let some = [step(Done, "a"), step(Pending, "b"), step(Active, "c\nd")];
        assert_eq!(progress(&some), "Tasks 1/3 · c d");
    }

    #[test]
    fn answers_fit_on_a_line() {
        let question = |id: &str| Question {
            id: id.into(),
            header: String::new(),
            text: format!("Which\n{id}?"),
            options: Vec::new(),
            multiple: false,
            allow_other: true,
        };
        let given = |pairs: &[(&str, &[&str])]| -> BTreeMap<String, Vec<String>> {
            pairs
                .iter()
                .map(|(id, all)| {
                    let all = all.iter().map(|&a| a.to_owned()).collect();
                    ((*id).to_owned(), all)
                })
                .collect()
        };
        let one = [question("a")];
        let short = |questions: &[Question], answers| {
            let (question, answer) = short_answer(questions, &answers);
            format!("{question} {answer}")
        };
        assert_eq!(short(&one, given(&[])), "Which a? No answer");
        assert_eq!(short(&one, given(&[("a", &["x", "é"])])), "Which a? x, é");
        let two = [question("a"), question("b")];
        let answers = given(&[("a", &["x"]), ("b", &["y"])]);
        assert_eq!(short(&two, answers), "Which a? (+1 more) x, y");
        assert_eq!(short(&[], given(&[])), " No answer");
    }
}
