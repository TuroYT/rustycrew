//! Members that wait for the user, before anything else: what they ask, and the answers.

use super::board::Board;
use super::entry::Gear;
use crate::thread::approval::Asking;
use crate::ui::{Button, Size};
use leptos::prelude::*;
use rustycrew_i18n::{one, t};
use rustycrew_proto::*;

/// Shown at once. The next ones come as these are answered.
const SHOWN: usize = 2;

/// Who waits, and for which request.
type Waiting = (CrewId, Option<RequestId>);

fn waiting(crew: &Crew) -> Vec<Waiting> {
    crew.members
        .iter()
        .filter(|member| member.state == CrewState::Waiting)
        .map(|member| (member.id.clone(), member.request.clone()))
        .collect()
}

#[component]
pub fn Asks() -> impl IntoView {
    let board = Board::expect();
    let crew = board.roster.crew;
    let all = Memo::new(move |_| crew.with(waiting));
    let shown = move || all.get().into_iter().take(SHOWN);
    let more = Memo::new(move |_| all.with(Vec::len).saturating_sub(SHOWN));
    view! {
        <For each=shown key=Clone::clone let:waiting><Ask waiting/></For>
        <Show when=move || { more.get() > 0 }>
            <p class="crew-more-asks">{move || {
                let more = more.get();
                t!(
                    format!("{more} more after this"),
                    if one(more) {
                        format!("{more} autre ensuite")
                    } else {
                        format!("{more} autres ensuite")
                    }
                )
            }}</p>
        </Show>
    }
}

#[component]
fn Ask(waiting: Waiting) -> impl IntoView {
    let board = Board::expect();
    let (id, request) = waiting;
    let who = board.roster.crew.with_untracked(|crew| {
        let title = crew.member(&id).map(|member| member.title.clone());
        let run = id.index.and_then(|_| crew.run(&id.row));
        let title = title.unwrap_or_default();
        run.map_or_else(
            || title.clone(),
            |run| {
                t!(
                    format!("{title} of {}", run.name),
                    format!("{title} de {}", run.name)
                )
            },
        )
    });
    let requests = RwSignal::from(board.chat.state().requests);
    let found = Memo::new(move |_| {
        requests.with(|requests| {
            let wanted = request.as_ref()?;
            requests.iter().find(|known| known.id == *wanted).cloned()
        })
    });
    move || {
        let who = who.clone();
        let (what, way) = match found.get() {
            Some(request) if matches!(request.body, RequestBody::Approval { .. }) => {
                return view! {
                    <div class="crew-ask">
                        <Gear state=CrewState::Waiting/>
                        <Asking request who/>
                    </div>
                }
                .into_any();
            }
            Some(Request {
                body: RequestBody::Questions { .. },
                ..
            }) => (
                t!("asks you a question", "vous pose une question"),
                t!("Go to the question", "Voir la question"),
            ),
            Some(Request {
                body: RequestBody::Plan { .. },
                ..
            }) => (
                t!("shows you a plan", "vous montre un plan"),
                t!("Go to the plan", "Voir le plan"),
            ),
            _ => (
                t!(
                    "waits for you in the conversation",
                    "vous attend dans la conversation"
                ),
                t!("Go to the conversation", "Voir la conversation"),
            ),
        };
        view! {
            <div class="crew-ask">
                <Gear state=CrewState::Waiting/>
                <section class="approval" aria-label=what>
                    <p class="crew-asks"><strong dir="auto">{who}</strong>" "{what}</p>
                    <footer>
                        <Button size=Size::Sm on:click=move |_| to_conversation(board)>{way}</Button>
                    </footer>
                </section>
            </div>
        }
        .into_any()
    }
}

/// Questions are answered in the message field, and plans at the end of the conversation.
fn to_conversation(board: Board) {
    let app = board.app;
    let is_over_it = crate::layout::is_covered()
        || app
            .panels
            .current
            .with_untracked(|panel| panel.as_ref().is_some_and(|panel| panel.maximized));
    if is_over_it {
        app.panels.update_current(|panel| {
            panel.open &= !crate::layout::is_covered();
            panel.maximized = false;
        });
    }
    request_animation_frame(move || {
        app.commands.run("composer.focus");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_those_that_wait_for_the_user_ask() {
        let member = |row: &str, state| CrewMember {
            state,
            request: Some("q".into()),
            ..CrewMember::new(
                CrewId {
                    row: row.into(),
                    index: None,
                },
                row,
                1,
            )
        };
        let crew = Crew {
            runs: Vec::new(),
            members: vec![
                member("a", CrewState::Running),
                member("b", CrewState::Waiting),
                member("c", CrewState::Queued),
            ],
        };
        let rows: Vec<_> = waiting(&crew).into_iter().map(|(id, _)| id.row).collect();
        assert_eq!(rows, [ItemId::from("b")]);
    }
}
