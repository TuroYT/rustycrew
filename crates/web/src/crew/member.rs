//! One member in full: who it is, what it did last and does now, what it was asked and what it
//! answered.

use super::board::Board;
use super::entry::Gear;
use super::order::Place;
use super::words;
use crate::clock::time_of_day;
use crate::thread::markdown::Markdown;
use crate::ui::{Button, Glyph, Icon, Kind, Size};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::CrewStop;
use rustycrew_proto::*;

/// A text behind its title.
#[component]
pub fn Told(
    title: &'static str,
    #[prop(into)] text: String,
    /// Names the fold, which is remembered.
    key: String,
    #[prop(optional)] open: bool,
) -> impl IntoView {
    let fold = Board::expect().chat.fold(&key, open);
    let text = StoredValue::new(text);
    view! {
        <div class="crew-told">
            <button
                type="button" class="crew-folded" aria-expanded=move || fold.expanded()
                on:click=move |_| fold.toggle()
            >
                {title}
                <span class="chevron" class:open=move || fold.open.get()><Glyph icon=Icon::ChevronRight/></span>
            </button>
            <Show when=move || fold.open.get()>
                <div class="crew-text"><Markdown text=text.get_value() streaming=false/></div>
            </Show>
        </div>
    }
}

#[component]
pub fn MemberCard(id: CrewId) -> impl IntoView {
    let board = Board::expect();
    let (Some(member), Some(face)) = (board.roster.member(&id), board.roster.face(&id)) else {
        return None;
    };
    let app = board.app;
    let own = StoredValue::new(id);
    let state = Memo::new(move |_| member.with(|member| member.state));
    let title = Memo::new(move |_| face.with(|face| face.title.clone()));
    let agent = Memo::new(move |_| {
        let thread = board.chat.thread;
        let id = thread.with(|thread| thread.as_ref().map(|t| t.config.agent.clone()))?;
        app.shell.agent(&id)
    });
    let facts = Memo::new(move |_| {
        member.with(|member| {
            let model = member.model.as_deref().map(|id| {
                let listed = agent.with(|agent| Some(agent.as_ref()?.model(id)?.name.clone()));
                // The name of the maker is on the agent already.
                let listed = listed.filter(|_| !id.starts_with("claude-"));
                listed.unwrap_or_else(|| words::model(id))
            });
            words::facts(member, model)
        })
    });
    let caller = Memo::new(move |_| {
        let parent = member.with(|member| member.parent.clone())?;
        let crew = board.roster.crew;
        crew.with(|crew| {
            let caller = crew.members.iter().find(|member| member.id.row == parent)?;
            Some(t!(
                format!("Called by {}", caller.title),
                format!("Appelé par {}", caller.title)
            ))
        })
    });
    let before = Memo::new(move |_| {
        let waits = state.get() == CrewState::Queued;
        waits.then(|| face.with(|face| face.doing.clone()))
    });
    let failure = Memo::new(move |_| {
        let failed = state.get() == CrewState::Failed;
        failed.then(|| {
            face.with(|face| member.with(|m| m.result.clone().unwrap_or(face.doing.clone())))
        })
    });
    let log = Memo::new(move |_| member.with(words::log));
    let format = app.prefs.memo(|prefs| prefs.time_format);
    let can_stop = Memo::new(move |_| member.with(|member| member.can_stop));
    let can_open = Memo::new(move |_| member.with(|member| member.can_open));
    let prompt = Memo::new(move |_| member.with(|member| member.prompt.clone()));
    let result = Memo::new(move |_| {
        let is_done = matches!(state.get(), CrewState::Done | CrewState::Stopped);
        member.with(|member| member.result.clone().filter(|_| is_done))
    });
    let key =
        move |what: &str| own.with_value(|id| format!("crew {} {what}", super::board::name_of(id)));
    let stop = move |_| {
        app.run(CrewStop {
            thread_id: board.chat.id(),
            id: own.get_value(),
        });
    };
    let line = move |line: words::Logged| {
        let at = line.at;
        view! {
            <li class:crew-now=at.is_none() class:crew-went-wrong=line.failed>
                <span class="crew-at tabular">
                    {move || at.map_or_else(|| t!("now", "maintenant").to_owned(), |at| time_of_day(at, format.get()))}
                </span>
                <span dir="auto">
                    {line.text}
                    {(!line.code.is_empty()).then(|| view! { " "<code>{line.code}</code> })}
                    {line.failed.then_some(t!(", which failed", ", en échec"))}
                </span>
            </li>
        }
    };
    let tone = Memo::new(move |_| own.with_value(|id| board.roster.tone(id)));
    Some(view! {
        <article class="crew-card" data-tone=tone aria-label=title>
            <header>
                <Gear state/>
                <h3 dir="auto">{title}</h3>
                <p class="muted">{facts}</p>
                <Show when=move || can_stop.get() && board.chat.can_act()>
                    <Button size=Size::Sm on:click=stop>{t!("Stop", "Arrêter")}</Button>
                </Show>
            </header>
            {move || caller.get().map(|caller| view! { <p class="muted" dir="auto">{caller}</p> })}
            {move || before.get().map(|before| view! { <p>{before}</p> })}
            {move || failure.get().map(|why| view! { <p class="crew-failure" dir="auto">{why}</p> })}
            <Show when=move || log.with(|log| !log.is_empty())>
                <ol class="crew-log">{move || log.get().into_iter().map(line).collect_view()}</ol>
            </Show>
            {move || result.get().map(|text| {
                view! { <Told title={t!("What it answered", "Sa réponse")} text key=key("result")/> }
            })}
            {move || prompt.get().map(|text| {
                view! { <Told title={t!("What it was asked", "Sa consigne")} text key=key("prompt")/> }
            })}
            <Show when=move || can_open.get()>
                <footer>
                    <Button
                        kind=Kind::Ghost size=Size::Sm
                        on:click=move |_| board.go(Place::Work(own.get_value()))
                    >
                        {t!("Show all its work", "Voir tout son travail")}
                    </Button>
                </footer>
            </Show>
        </article>
    })
}
