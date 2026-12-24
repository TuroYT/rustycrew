//! What the agent waits for: approvals, questions and plans. Styles: `styles/thread.css`.
//!
//! The only place, with the thread marks, that uses `--attention`.

use super::answer::{Picked, answers, start_of};
use super::chat::Chat;
use super::groups::Kind as RowKind;
use super::markdown::Markdown;
use super::tool::{Changes, Command, given};
use crate::commands::focus;
use crate::thread::code::CodeBlock;
use crate::ui::{Button, Kind, Select, SelectOption, focused, refocus};
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{RequestRespond, TurnInterrupt};
use rustycrew_proto::*;
use std::time::Duration;
use wasm_bindgen::JsCast;

/// Keys do nothing until then: one pressed as the card appears was meant for something else.
const ARMED_AFTER: Duration = Duration::from_millis(700);

/// The oldest open request of the thread, and how many follow.
#[component]
pub fn Requests() -> impl IntoView {
    let chat = Chat::expect();
    let requests = RwSignal::from(chat.state().requests);
    let first = Memo::new(move |_| requests.with(|requests| requests.first().cloned()));
    let more = Memo::new(move |_| requests.with(|requests| requests.len().saturating_sub(1)));
    // Where the focus was before the first card took it.
    let before = StoredValue::new_local(None::<web_sys::HtmlElement>);
    Effect::new(move || {
        if first.with(Option::is_none)
            && let Some(before) = before.try_update_value(Option::take).flatten()
        {
            request_animation_frame(move || {
                if focus().is_on_page() {
                    refocus(Some(&before));
                }
            });
        }
    });
    view! {
        <For each=move || first.get() key=|request| request.id.clone() let:request>
            <Card request more before/>
        </For>
    }
}

/// What a card does with its answer.
#[derive(Clone, Copy)]
struct Reply {
    chat: Chat,
    request: StoredValue<RequestId>,
    busy: RwSignal<bool>,
}

impl Reply {
    fn send(self, answer: RequestAnswer) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        let reply = self.chat.app.net.call(RequestRespond {
            thread_id: self.chat.id(),
            request_id: self.request.get_value(),
            answer,
        });
        let toasts = self.chat.app.ui.toasts;
        spawn_local(async move {
            // The card goes when the server says that the request is closed.
            if let Err(error) = reply.await {
                toasts.error(error.message);
            }
            self.busy.try_set(false);
        });
    }
}

#[component]
fn Card(
    request: Request,
    more: Memo<usize>,
    before: StoredValue<Option<web_sys::HtmlElement>, LocalStorage>,
) -> impl IntoView {
    let chat = Chat::expect();
    let card = NodeRef::<html::Section>::new();
    let reply = Reply {
        chat,
        request: StoredValue::new(request.id.clone()),
        busy: RwSignal::new(false),
    };
    let keys = Keys::listen(card);
    Effect::new(move || {
        let Some(card) = card.get() else { return };
        // Someone who just sent a message is still in the empty field. The card takes the
        // focus so that its keys work; what they type next goes back to the field.
        let place = focus();
        if place.composer_focus && place.composer_empty {
            let from = focused();
            before.update_value(|before| *before = before.take().or(from));
            let _ = card.focus();
        }
    });
    let title = match &request.body {
        RequestBody::Approval { kind, tool, .. } => approval_title(*kind, tool),
        RequestBody::Questions { questions } if questions.len() == 1 => "has a question",
        RequestBody::Questions { .. } => "has questions",
        RequestBody::Plan { .. } => "has a plan",
    };
    let turn = request.turn_id;
    let body = match request.body {
        RequestBody::Approval {
            kind,
            title,
            reason,
            input,
            changes,
            can_allow_session,
            ..
        } => view! { <Approval reply keys kind title reason input changes can_allow_session/> }
            .into_any(),
        RequestBody::Questions { questions } => {
            view! { <Questions reply keys questions/> }.into_any()
        }
        RequestBody::Plan { markdown } => {
            view! { <PlanChoice reply keys markdown turn/> }.into_any()
        }
    };
    view! {
        <section class="request" tabindex="-1" node_ref=card aria-label="The agent needs you">
            <header class="request-head">
                <svg class="request-flag" viewBox="0 0 10 10" width="12" height="12" aria-hidden="true">
                    <path d="M1.5 1h7.5L7 3.75 9 6.5H3V10H1.5z"/>
                </svg>
                <h2>{move || format!("{} {title}", chat.agent_name())}</h2>
                {move || (more.get() > 0).then(|| view! {
                    <small>{format!("{} more after this", more.get())}</small>
                })}
            </header>
            {body}
            <Show when=move || !chat.can_act()>
                <p class="aside">"This device is read-only. Answer from a device with full access."</p>
            </Show>
        </section>
    }
}

fn approval_title(kind: ToolKind, tool: &str) -> &'static str {
    match kind {
        ToolKind::Command => "wants to run a command",
        ToolKind::Edit if tool == "Write" => "wants to write a file",
        ToolKind::Edit => "wants to change files",
        ToolKind::Read => "wants to read a file",
        ToolKind::Search => "wants to search",
        ToolKind::Web => "wants to reach the web",
        ToolKind::Subagent => "wants to start a subagent",
        ToolKind::Mcp | ToolKind::Other => "wants to use a tool",
    }
}

/// What a key asks of a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    /// The choice with this number, from 0.
    Choice(usize),
    Confirm,
    Back,
}

fn press(key: &str) -> Option<Press> {
    match key {
        "Enter" => Some(Press::Confirm),
        "Escape" => Some(Press::Back),
        _ => match key.as_bytes() {
            [digit @ b'1'..=b'9'] => Some(Press::Choice(usize::from(digit - b'1'))),
            _ => None,
        },
    }
}

/// The keyboard of a card. Works while the card has the focus, or nothing does.
#[derive(Clone, Copy)]
struct Keys {
    handler: StoredValue<Option<Callback<Press>>>,
}

impl Keys {
    fn listen(card: NodeRef<html::Section>) -> Self {
        let chat = Chat::expect();
        let app = chat.app;
        let armed = StoredValue::new(false);
        let handler = StoredValue::new(None::<Callback<Press>>);
        set_timeout(
            move || {
                armed.try_set_value(true);
            },
            ARMED_AFTER,
        );
        let run = move |press: Press| {
            if armed.get_value()
                && untrack(|| chat.can_act())
                && let Some(handler) = handler.get_value()
            {
                handler.run(press);
            }
        };
        let listener = window_event_listener(leptos::ev::keydown, move |event| {
            let held = event.ctrl_key() || event.meta_key() || event.alt_key() || event.repeat();
            if event.default_prevented() || event.is_composing() || held || !focus().is_on_page() {
                return;
            }
            if matches!(document().query_selector("[data-layer]"), Ok(Some(_))) {
                return;
            }
            match press(&event.key()) {
                // A button with the focus answers to Enter by itself.
                Some(Press::Confirm) if on_control() => {}
                // Escape comes through `thread.stop`, which would be first otherwise.
                Some(Press::Back) | None => {
                    if event.key().chars().count() == 1 && event.key() != " " && holds_focus(card) {
                        // The letter lands in the field, which has the focus by then.
                        app.commands.run("composer.focus");
                    }
                }
                Some(press) => {
                    event.prevent_default();
                    run(press);
                }
            }
        });
        on_cleanup(move || listener.remove());
        // In an effect, to come after the composer: the last one registered wins.
        Effect::new(move || {
            app.commands.on("thread.stop", move || {
                if holds_focus(card) {
                    run(Press::Back);
                } else {
                    app.run(TurnInterrupt {
                        thread_id: chat.id(),
                    });
                }
            });
        });
        Self { handler }
    }

    fn on(self, run: impl Fn(Press) + Send + Sync + 'static) {
        self.handler.set_value(Some(Callback::new(run)));
    }
}

fn on_control() -> bool {
    document()
        .active_element()
        .is_some_and(|element| matches!(element.tag_name().as_str(), "BUTTON" | "A" | "SELECT"))
}

/// Whether the focus is on the card or inside it.
fn holds_focus(card: NodeRef<html::Section>) -> bool {
    let active = document().active_element();
    let card = card.try_get_untracked().flatten();
    card.is_some_and(|card| card.contains(active.as_ref().map(AsRef::as_ref)))
}

/// A choice with the key that makes it.
#[component]
fn Numbered(
    number: usize,
    label: &'static str,
    #[prop(optional)] kind: Kind,
    #[prop(into)] busy: Signal<bool>,
    #[prop(into)] on_press: Callback<()>,
) -> impl IntoView {
    view! {
        <Button kind disabled=busy attr:aria-keyshortcuts=number.to_string() on:click=move |_| on_press.run(())>
            <kbd aria-hidden="true">{number}</kbd>
            {label}
        </Button>
    }
}

/// Tells the agent why not, or what else to do.
#[component]
fn Feedback(
    placeholder: &'static str,
    send_label: &'static str,
    /// Whether it can go without a word.
    optional: bool,
    #[prop(into)] busy: Signal<bool>,
    #[prop(into)] on_send: Callback<String>,
    #[prop(into)] on_cancel: Callback<()>,
) -> impl IntoView {
    let value = RwSignal::new(String::new());
    let field = NodeRef::<html::Textarea>::new();
    Effect::new(move || {
        if let Some(field) = field.get() {
            let _ = field.focus();
        }
    });
    let blank = Memo::new(move |_| !optional && value.with(|text| text.trim().is_empty()));
    let send = move || {
        if !blank.get_untracked() {
            on_send.run(value.get_untracked().trim().to_owned());
        }
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        match event.key().as_str() {
            "Escape" => {
                event.prevent_default();
                on_cancel.run(());
            }
            "Enter" if !event.shift_key() => {
                event.prevent_default();
                send();
            }
            _ => {}
        }
    };
    view! {
        <textarea
            class="input request-field" rows="2" placeholder=placeholder aria-label=placeholder dir="auto"
            maxlength=MAX_MESSAGE_CHARS.to_string()
            node_ref=field bind:value=value on:keydown=on_key
        ></textarea>
        <div class="request-choices">
            <Button kind=Kind::Primary disabled=blank busy on:click=move |_| send()>{send_label}</Button>
            <Button on:click=move |_| on_cancel.run(())>"Back"</Button>
        </div>
    }
}

#[component]
fn Approval(
    reply: Reply,
    keys: Keys,
    kind: ToolKind,
    title: String,
    reason: Option<String>,
    input: serde_json::Value,
    changes: Vec<FileChange>,
    can_allow_session: bool,
) -> impl IntoView {
    let chat = reply.chat;
    let explaining = RwSignal::new(false);
    let allow = move |scope| reply.send(RequestAnswer::Allow { scope });
    let deny = move || reply.send(RequestAnswer::Deny { feedback: None });
    // Numbers follow the buttons on screen.
    let after = if can_allow_session { 2 } else { 1 };
    keys.on(move |press| match press {
        // The numbered buttons are not there.
        _ if explaining.get_untracked() => {}
        Press::Confirm | Press::Choice(0) => allow(AllowScope::Once),
        Press::Choice(1) if can_allow_session => allow(AllowScope::Session),
        Press::Choice(at) if at == after => deny(),
        Press::Choice(at) if at == after + 1 => explaining.set(true),
        Press::Choice(_) => {}
        Press::Back => deny(),
    });
    let command = input
        .get("command")
        .and_then(|command| command.as_str())
        .unwrap_or(&title)
        .to_owned();
    let shown = match kind {
        ToolKind::Command => view! { <Command command/> }.into_any(),
        ToolKind::Edit if !changes.is_empty() => view! { <Changes changes/> }.into_any(),
        ToolKind::Mcp | ToolKind::Other | ToolKind::Edit => view! {
            <p class="request-title mono">{title}</p>
            {given(&input).map(|input| view! { <CodeBlock language="json" text=input/> })}
        }
        .into_any(),
        _ => view! { <p class="request-title mono">{title}</p> }.into_any(),
    };
    let busy = reply.busy;
    view! {
        <div class="request-body">
            {reason.map(|reason| view! { <p dir="auto">{reason}</p> })}
            {shown}
        </div>
        <Show when=move || chat.can_act()>
            <Show
                when=move || explaining.get()
                fallback=move || view! {
                    <div class="request-choices">
                        <Numbered number=1 label="Allow once" kind=Kind::Primary busy on_press=move |()| allow(AllowScope::Once)/>
                        <Show when=move || can_allow_session>
                            <Numbered number=2 label="Allow for this session" busy on_press=move |()| allow(AllowScope::Session)/>
                        </Show>
                        <Numbered number=after + 1 label="Deny" busy on_press=move |()| deny()/>
                        <Numbered
                            number=after + 2 label="Deny and explain" busy
                            on_press=move |()| explaining.set(true)
                        />
                    </div>
                }
            >
                <Feedback
                    placeholder="What should it do instead?" send_label="Deny and send" optional=true busy
                    on_send=move |text: String| {
                        let feedback = (!text.is_empty()).then_some(text);
                        reply.send(RequestAnswer::Deny { feedback });
                    }
                    on_cancel=move |()| explaining.set(false)
                />
            </Show>
        </Show>
    }
}

/// The questions, one at a time.
#[component]
fn Questions(reply: Reply, keys: Keys, questions: Vec<Question>) -> impl IntoView {
    let chat = reply.chat;
    let count = questions.len();
    let picked = RwSignal::new(vec![Picked::default(); count]);
    let questions = StoredValue::new(questions);
    let at = RwSignal::new(0_usize);
    let other = NodeRef::<html::Input>::new();
    let complete = Memo::new(move |_| {
        questions.with_value(|questions| {
            let question = questions.get(at.get());
            question.is_none_or(|question| {
                picked.with(|picked| {
                    picked
                        .get(at.get())
                        .is_some_and(|picked| picked.is_answer(question))
                })
            })
        })
    });
    let next = move || {
        if !complete.get_untracked() {
            return;
        }
        if at.get_untracked() + 1 < count {
            at.update(|at| *at += 1);
            return;
        }
        let answers = questions
            .with_value(|questions| picked.with_untracked(|picked| answers(questions, picked)));
        reply.send(RequestAnswer::Answers { answers });
    };
    let choose = move |option: usize| {
        let now = at.get_untracked();
        questions.with_value(|questions| {
            let Some(question) = questions.get(now) else {
                return;
            };
            if option < question.options.len() {
                picked.update(|picked| {
                    if let Some(picked) = picked.get_mut(now) {
                        picked.toggle(option, question.multiple);
                    }
                });
            } else if option == question.options.len()
                && let Some(other) = other.get_untracked()
            {
                let _ = other.focus();
            }
        });
    };
    let skip = move || reply.send(RequestAnswer::Deny { feedback: None });
    keys.on(move |press| match press {
        Press::Choice(option) => choose(option),
        Press::Confirm => next(),
        Press::Back => skip(),
    });
    let question = move || {
        let now = at.get();
        questions.with_value(|questions| questions.get(now).cloned()).map(|question| {
            view! { <Ask question at=now picked other on_choose=choose on_next=move |()| next()/> }
        })
    };
    let last = Memo::new(move |_| at.get() + 1 >= count);
    let busy = reply.busy;
    view! {
        <div class="request-body">{question}</div>
        <Show when=move || chat.can_act()>
            <div class="request-choices">
                <Button
                    kind=Kind::Primary busy disabled=Signal::derive(move || !complete.get())
                    on:click=move |_| next()
                >
                    {move || match (last.get(), count) {
                        (false, _) => "Next question",
                        (true, 0 | 1) => "Send answer",
                        (true, _) => "Send answers",
                    }}
                </Button>
                <Show when=move || { at.get() > 0 }>
                    <Button on:click=move |_| at.update(|at| *at -= 1)>"Previous"</Button>
                </Show>
                <Button disabled=busy on:click=move |_| skip()>"Skip"</Button>
                <Show when=move || { count > 1 }>
                    <small class="request-count">{move || format!("{} of {count}", at.get() + 1)}</small>
                </Show>
            </div>
        </Show>
    }
}

/// One question and its options.
#[component]
fn Ask(
    question: Question,
    at: usize,
    picked: RwSignal<Vec<Picked>>,
    other: NodeRef<html::Input>,
    #[prop(into)] on_choose: Callback<usize>,
    #[prop(into)] on_next: Callback<()>,
) -> impl IntoView {
    let name = format!("question-{}", crate::ui::unique());
    let multiple = question.multiple;
    let free_only = question.options.is_empty();
    let options = question
        .options
        .into_iter()
        .enumerate()
        .map(|(option, shown)| {
            let chosen = move || {
                picked.with(|picked| picked.get(at).is_some_and(|picked| picked.chosen.contains(&option)))
            };
            view! {
                <label class="option">
                    <input
                        type=if multiple { "checkbox" } else { "radio" } name=name.clone()
                        prop:checked=chosen on:change=move |_| on_choose.run(option)
                    />
                    {(option < 9).then(|| view! { <kbd aria-hidden="true">{option + 1}</kbd> })}
                    <span class="option-text" dir="auto">
                        {shown.label}
                        {(!shown.description.is_empty()).then(|| view! { <small>{shown.description}</small> })}
                    </span>
                </label>
            }
        })
        .collect_view();
    let start = picked.with_untracked(|picked| start_of(picked, at));
    let on_input = move |event| {
        let text = event_target_value(&event);
        picked.update(|picked| {
            if let Some(picked) = picked.get_mut(at) {
                picked.write(text, multiple);
            }
        });
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        match event.key().as_str() {
            "Enter" => {
                event.prevent_default();
                on_next.run(());
            }
            "Escape" => {
                event.prevent_default();
                let card = event
                    .target()
                    .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
                    .and_then(|field| field.closest(".request").ok().flatten());
                refocus(card.and_then(|card| card.dyn_into().ok()).as_ref());
            }
            _ => {}
        }
    };
    view! {
        <fieldset class="question-set">
            <legend dir="auto">
                {(!question.header.is_empty()).then(|| view! { <small>{question.header}</small> })}
                <span>{question.text}</span>
            </legend>
            {options}
            {(question.allow_other || free_only).then(|| view! {
                <input
                    type="text" class="input" dir="auto" autocomplete="off"
                    placeholder=if free_only { "Your answer" } else { "Something else" }
                    aria-label=if free_only { "Your answer" } else { "Something else" }
                    node_ref=other prop:value=start on:input=on_input on:keydown=on_key
                />
            })}
        </fieldset>
    }
}

/// Leaving plan mode: with which permissions, or not yet.
#[component]
fn PlanChoice(reply: Reply, keys: Keys, markdown: String, turn: TurnId) -> impl IntoView {
    let chat = reply.chat;
    let explaining = RwSignal::new(false);
    let mode = RwSignal::new(chat.thread.with_untracked(|thread| {
        thread
            .as_ref()
            .map(|thread| thread.config.mode)
            .unwrap_or_default()
    }));
    let modes = move || {
        let agent = chat
            .thread
            .get()
            .and_then(|thread| chat.app.shell.agent(&thread.config.agent));
        let known = agent
            .map(|agent| agent.capabilities.modes)
            .filter(|modes| !modes.is_empty());
        known.unwrap_or_else(|| PermissionMode::ALL.to_vec())
    };
    let options = Signal::derive(move || {
        modes()
            .into_iter()
            .map(|mode| SelectOption {
                hint: mode.hint().to_owned(),
                ..SelectOption::new(slug(mode), mode.label())
            })
            .collect::<Vec<_>>()
    });
    let approve = move || {
        reply.send(RequestAnswer::ApprovePlan {
            mode: mode.get_untracked(),
        });
    };
    keys.on(move |press| match press {
        _ if explaining.get_untracked() => {}
        Press::Confirm | Press::Choice(0) => approve(),
        Press::Choice(1) | Press::Back => explaining.set(true),
        Press::Choice(_) => {}
    });
    // Most agents also show the plan as a row of the conversation.
    let above = chat.state().rows.with_untracked(|rows| {
        rows.iter().rev().any(|row| {
            row.turn_id.as_ref() == Some(&turn)
                && row.body.with_untracked(RowKind::of) == RowKind::Plan
        })
    });
    let busy = reply.busy;
    view! {
        <div class="request-body">
            {if above || markdown.trim().is_empty() {
                view! { <p>"It is the last thing in the conversation above. Work starts when you approve it."</p> }.into_any()
            } else {
                view! { <Markdown text=markdown streaming=false/> }.into_any()
            }}
        </div>
        <Show when=move || chat.can_act()>
            <Show
                when=move || explaining.get()
                fallback=move || view! {
                    <div class="request-choices">
                        <Numbered number=1 label="Start working" kind=Kind::Primary busy on_press=move |()| approve()/>
                        <Numbered number=2 label="Ask for changes" busy on_press=move |()| explaining.set(true)/>
                        <Select
                            label="Permissions while it works" options
                            value=Signal::derive(move || slug(mode.get()).to_owned())
                            on_change=move |chosen: String| {
                                if let Some(found) = PermissionMode::ALL.into_iter().find(|mode| slug(*mode) == chosen) {
                                    mode.set(found);
                                }
                            }
                        />
                    </div>
                }
            >
                <Feedback
                    placeholder="What should change in the plan?" send_label="Send" optional=false busy
                    on_send=move |feedback: String| reply.send(RequestAnswer::RejectPlan { feedback })
                    on_cancel=move |()| explaining.set(false)
                />
            </Show>
        </Show>
    }
}

fn slug(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::Supervised => "supervised",
        PermissionMode::AcceptEdits => "accept_edits",
        PermissionMode::Auto => "auto",
        PermissionMode::FullAccess => "full_access",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_digits_enter_and_escape() {
        assert_eq!(press("1"), Some(Press::Choice(0)));
        assert_eq!(press("9"), Some(Press::Choice(8)));
        assert_eq!(press("Enter"), Some(Press::Confirm));
        assert_eq!(press("Escape"), Some(Press::Back));
        for key in ["0", "", "é", "12", "a", "F1", "１"] {
            assert_eq!(press(key), None, "{key}");
        }
    }

    #[test]
    fn modes_have_names_of_their_own() {
        let slugs: std::collections::HashSet<_> = PermissionMode::ALL.map(slug).into();
        assert_eq!(slugs.len(), PermissionMode::ALL.len());
    }
}
