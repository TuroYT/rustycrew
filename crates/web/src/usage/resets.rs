//! The rate limit resets of subscriptions, below their limits. Nothing is asked of anybody
//! before a press on "Check for resets", and nothing is used without a yes.

use crate::app::{App, use_app};
use crate::clock::full_date;
use crate::settings::save::change_settings;
use crate::ui::{Button, Choice, Kind, Question, Size, Spinner, Switch};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{UsageReset, UsageResets};
use rustycrew_proto::{AgentId, AgentInfo, Driver, ResetOption, ResetOutcome, Resets};

#[derive(Clone, Debug, PartialEq)]
enum Look {
    Unasked,
    Looking,
    Found(Resets),
    Failed(String),
}

#[derive(Clone, Copy)]
struct Card {
    app: App,
    agent: StoredValue<AgentId>,
    name: StoredValue<String>,
    look: RwSignal<Look>,
    /// What became of the last reset that was asked for.
    said: RwSignal<Option<String>>,
    /// The reset that is being used now.
    using: RwSignal<Option<String>>,
}

impl Card {
    fn check(self) {
        self.said.set(None);
        self.ask();
    }

    fn ask(self) {
        self.look.set(Look::Looking);
        let reply = self.app.net.call(UsageResets {
            agent: self.agent.get_value(),
        });
        spawn_local(async move {
            let _ = self.look.try_set(match reply.await {
                Ok(found) => Look::Found(found),
                Err(error) => Look::Failed(error.message),
            });
        });
    }

    fn spend(self, credit: String) {
        if self.using.with_untracked(Option::is_some) {
            return;
        }
        self.using.set(Some(credit.clone()));
        self.said.set(None);
        let reply = self.app.net.call(UsageReset {
            agent: self.agent.get_value(),
            credit,
        });
        spawn_local(async move {
            match reply.await {
                Ok(outcome) => {
                    let _ = self.said.try_set(Some(told(outcome).to_owned()));
                    // The list is out of date now, and a new one is only asked for on request.
                    let _ = self.look.try_set(Look::Unasked);
                }
                Err(error) => {
                    let _ = self.said.try_set(Some(error.message));
                }
            }
            let _ = self.using.try_set(None);
        });
    }

    fn confirm(self, option: ResetOption) {
        let kind = option.label.clone();
        let left = match option.count {
            1 => "It is the only one of its kind left".to_owned(),
            count => format!("{count} of them are left"),
        };
        // Codex does not always say what a reset does.
        let what = match option.description.trim() {
            "" => String::new(),
            text => format!("{text} "),
        };
        let body = format!(
            "{}: {what}{left}. This spends it and cannot be undone.",
            self.name.get_value(),
        );
        let credit = option.credit;
        self.app.ui.ask(
            Question::new(format!("Use a {}?", lower_first(&kind)), body),
            vec![Choice::danger("Use the reset", move || {
                self.spend(credit.clone())
            })],
        );
    }
}

/// `Weekly reset` in the middle of a sentence. `5-hour reset` and `Fable reset` stay.
fn lower_first(label: &str) -> String {
    let proper = label.starts_with("Fable");
    let mut chars = label.chars();
    match chars.next() {
        Some(first) if !proper => first.to_lowercase().chain(chars).collect(),
        _ => label.to_owned(),
    }
}

fn told(outcome: ResetOutcome) -> &'static str {
    match outcome {
        ResetOutcome::Reset => {
            "The reset was used. The limits above change when the agent reports them again."
        }
        ResetOutcome::NothingToReset => "There is no limit to reset right now. Nothing was used.",
        ResetOutcome::NoCredit => "This account has no reset to use.",
        ResetOutcome::AlreadyRedeemed => "This reset had already been used.",
    }
}

/// One card for each Claude Code and Codex entry. For devices that may change things.
#[component]
pub fn Resets() -> impl IntoView {
    let app = use_app();
    let agents = Memo::new(move |_| {
        app.shell.agents.with(|agents| {
            let with = |a: &&AgentInfo| matches!(a.driver, Driver::Claude | Driver::Codex);
            agents
                .iter()
                .filter(with)
                .map(|a| (a.id.clone(), a.name.clone(), a.driver))
                .collect::<Vec<_>>()
        })
    });
    view! {
        <Show when=move || app.shell.full_access() && !agents.with(Vec::is_empty)>
            <section class="usage-resets" aria-labelledby="usage-resets-title">
                <h2 id="usage-resets-title">"Rate limit resets"</h2>
                <For each=move || agents.get() key=|agent| agent.clone() let:agent>
                    <Account app agent=agent.0 name=agent.1 claude=agent.2 == Driver::Claude/>
                </For>
            </section>
        </Show>
    }
}

#[component]
fn Account(app: App, agent: AgentId, name: String, claude: bool) -> impl IntoView {
    let card = Card {
        app,
        agent: StoredValue::new(agent),
        name: StoredValue::new(name.clone()),
        look: RwSignal::new(Look::Unasked),
        said: RwSignal::new(None),
        using: RwSignal::new(None),
    };
    let allowed = Memo::new(move |_| !claude || app.shell.settings.with(|s| s.claude_resets));
    let allow = move |on: bool| {
        let saved = change_settings(app, |settings| settings.claude_resets = on);
        card.look.set(Look::Unasked);
        card.said.set(None);
        spawn_local(async move {
            match saved.await {
                Ok(settings) => app.shell.settings.set(settings),
                Err(error) => app.ui.toasts.error(error.message),
            }
        });
    };
    view! {
        <div class="usage-reset">
            <h3 dir="auto">{name}</h3>
            {claude.then(|| view! {
                <Switch
                    label="Look for Claude resets" checked=allowed on_change=allow
                    hint="Reads the sign-in of Claude Code on the server and asks api.anthropic.com, when you check for resets or use one."
                />
            })}
            <Show when=move || allowed.get()>
                <Found card/>
            </Show>
            <p class="note" role="status">{move || card.said.get()}</p>
        </div>
    }
}

#[component]
fn Found(card: Card) -> impl IntoView {
    let check = move |label: &'static str| {
        view! {
            <Button
                kind=Kind::Outline size=Size::Sm
                disabled=Signal::derive(move || card.using.with(Option::is_some))
                on:click=move |_| card.check()
            >
                {label}
            </Button>
        }
    };
    move || match card.look.get() {
        Look::Unasked => check("Check for resets").into_any(),
        Look::Looking => view! {
            <p class="note usage-reset-wait" role="status">
                <Spinner label="Looking for resets"/>
                "Looking for resets"
            </p>
        }
        .into_any(),
        Look::Failed(message) => view! {
            <p class="note usage-reset-problem" role="alert">{message}</p>
            {check("Try again")}
        }
        .into_any(),
        Look::Found(found) => {
            let none = found.none.filter(|_| found.options.is_empty());
            view! {
                {none.map(|why| view! { <p class="note">{why}</p> })}
                <ul>
                    {found.options.into_iter().map(|option| view! { <Offer card option/> }).collect_view()}
                </ul>
                {check("Check again")}
            }
            .into_any()
        }
    }
}

#[component]
fn Offer(card: Card, option: ResetOption) -> impl IntoView {
    let format = card.app.prefs.with_untracked(|p| p.time_format);
    let expires = option
        .expires_at
        .map(|at| format!("Runs out {}", full_date(at, format)));
    let title = match option.count {
        1 => option.label.clone(),
        count => format!("{} \u{b7} {count} left", option.label),
    };
    let described = option.description.clone();
    let chosen = StoredValue::new(option);
    let busy = move || {
        card.using
            .with(|using| chosen.with_value(|o| using.as_ref() == Some(&o.credit)))
    };
    view! {
        <li class="usage-reset-offer">
            <div>
                <p>{title}</p>
                {(!described.is_empty()).then(|| view! { <p class="note">{described}</p> })}
                {expires.map(|text| view! { <p class="note">{text}</p> })}
            </div>
            <Button
                size=Size::Sm
                disabled=Signal::derive(move || card.using.with(Option::is_some))
                on:click=move |_| card.confirm(chosen.get_value())
            >
                {move || if busy() { "Using\u{2026}" } else { "Use" }}
            </Button>
        </li>
    }
}
