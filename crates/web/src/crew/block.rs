//! The crew in the conversation: where the agent called it, who works and what each does, and a
//! way to the panel.

use super::entry::{Entry, Face, slug};
use super::order;
use super::words;
use crate::state::thread::Row;
use crate::thread::chat::Chat;
use crate::thread::work::{Rows, call_of};
use crate::ui::{Glyph, Icon};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::*;
use std::sync::Arc;

/// Lines of a group before the finished ones are folded, and those of a workflow under it.
const ROOM: usize = 4;

/// A subagent or a workflow, as far as its row tells. For conversations whose crew nobody kept.
fn from_row(row: &Row, body: &ItemBody, output: &str) -> Face {
    let mut body = body.clone();
    if let ItemBody::Tool(call) = &mut body {
        call.output = output.to_owned();
    }
    let item = Item {
        id: row.id.clone(),
        turn_id: row.turn_id.clone(),
        parent_id: row.parent_id.clone(),
        ordinal: row.ordinal,
        created_at: row.created_at,
        ended_at: call_of(&body, |call| call.ended_at).flatten(),
        body,
    };
    let member = CrewMember::of(&item).map(|member| Face::of_member(&member, None));
    member
        .or_else(|| CrewRun::of(&item).map(|run| Face::of_run(&run, &[])))
        .unwrap_or_else(|| Face {
            state: CrewState::Unknown,
            title: call_of(&item.body, |call| call.title.clone()).unwrap_or_default(),
            ..Face::default()
        })
}

/// What a row of the conversation stands for.
fn face_of(chat: Chat, row: &Arc<Row>) -> Memo<Face> {
    let roster = chat.crew;
    let id = order::job_id(&row.id);
    let row = row.clone();
    let has = {
        let id = id.clone();
        Memo::new(move |_| (roster.has(&id), roster.is_run(&id)))
    };
    let known = Memo::new(move |_| match has.get() {
        (true, true) => Some(roster.run_face(&id.row)),
        (true, false) => roster.face(&id),
        _ => None,
    });
    Memo::new(move |_| match known.get() {
        Some(face) => face.get(),
        None => row
            .body
            .with(|body| row.text.with(|output| from_row(&row, body, output))),
    })
}

/// Subagents and workflows started one after the other.
#[component]
pub fn Group(id: String, rows: ArcRwSignal<Vec<Arc<Row>>>) -> impl IntoView {
    let chat = Chat::expect();
    let rows = Rows::from(rows);
    let fold = chat.fold(&id, false);
    // Each row with what it shows, which a new row does not change.
    let faces = StoredValue::new(Vec::<(ItemId, Memo<Face>)>::new());
    let owner = Owner::current();
    let face = move |row: &Arc<Row>| {
        let known = faces.with_value(|faces| {
            let known = faces.iter().find(|(id, _)| *id == row.id);
            known.map(|(_, face)| *face)
        });
        known.unwrap_or_else(|| {
            let make = || face_of(chat, row);
            let face = owner.as_ref().map_or_else(make, |owner| owner.with(make));
            faces.update_value(|faces| faces.push((row.id.clone(), face)));
            face
        })
    };
    let folded = {
        let face = face.clone();
        Memo::new(move |_| {
            let states: Vec<(CrewId, CrewState)> = rows.with(|rows| {
                let state = |row: &Arc<Row>| face(row).with(|face| face.state);
                rows.iter()
                    .map(|row| (order::job_id(&row.id), state(row)))
                    .collect()
            });
            let fold = order::fold(&states, ROOM, None);
            let ended = states.iter().filter(|(id, _)| fold.finished.contains(id));
            let ended = words::ended(ended.map(|(_, state)| *state));
            (fold.finished, ended)
        })
    };
    let shown = move || {
        let hides = !fold.open.get();
        let hidden = folded.with(|(ids, _)| if hides { ids.clone() } else { Vec::new() });
        let is_hidden = |row: &Arc<Row>| hidden.iter().any(|id| id.row == row.id);
        let mut rows = rows.get();
        rows.retain(|row| !is_hidden(row));
        rows
    };
    let ended = Memo::new(move |_| folded.with(|(_, ended)| ended.clone()));
    view! {
        <div class="crew-block">
            <For each=shown key=|row| row.id.clone() let:row>
                <Called id=row.id.clone() face=face(&row)/>
            </For>
            <Show when=move || ended.with(|ended| !ended.is_empty())>
                <button
                    type="button" class="crew-folded" aria-expanded=move || fold.expanded()
                    on:click=move |_| fold.toggle()
                >
                    {ended}
                    <span class="chevron" class:open=move || fold.open.get()><Glyph icon=Icon::ChevronRight/></span>
                </button>
            </Show>
        </div>
    }
}

/// One of them, and under a workflow those that work in it now.
#[component]
fn Called(id: ItemId, face: Memo<Face>) -> impl IntoView {
    let chat = Chat::expect();
    let crew = chat.crew.crew;
    let row = StoredValue::new(id.clone());
    let at_work = Memo::new(move |_| {
        let row = row.get_value();
        let states: Vec<(CrewId, CrewState)> = crew.with(|crew| {
            let members = crew.members_of(&row);
            members
                .map(|member| (member.id.clone(), member.state))
                .collect()
        });
        let is_busy = |state| matches!(state, CrewState::Running | CrewState::Waiting);
        let busy = states.iter().filter(|(_, state)| is_busy(*state));
        let mut busy: Vec<CrewId> = busy.map(|(id, _)| id.clone()).collect();
        let more = busy.len().saturating_sub(ROOM);
        busy.truncate(ROOM);
        (busy, more)
    });
    let rest = Memo::new(move |_| {
        let row = row.get_value();
        let states: Vec<CrewState> =
            crew.with(|crew| crew.members_of(&row).map(|member| member.state).collect());
        let (busy, more) = at_work.with(|(busy, more)| (busy.len(), *more));
        // At its end the workflow says it itself.
        if busy == 0 {
            return String::new();
        }
        let waiting = states
            .iter()
            .filter(|state| **state == CrewState::Queued)
            .count();
        let more = words::list(&[(more, t!("more at work", "autres en cours"))]);
        let ended = words::ended(states.iter().copied());
        let waiting = words::list(&[(waiting, t!("waiting", "en attente"))]);
        let parts = [more, ended, waiting];
        parts
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    });
    let line = move |id: CrewId| {
        let face = chat.crew.face(&id)?;
        Some(view! { <Way id face class="crew-line-item crew-inside"/> })
    };
    view! {
        <Way id=order::job_id(&id) face class="crew-line-item"/>
        <For each=move || at_work.with(|(busy, _)| busy.clone()) key=Clone::clone children=line/>
        <Show when=move || rest.with(|rest| !rest.is_empty())>
            <p class="crew-rest">{rest}</p>
        </Show>
    }
}

/// Goes to the panel, at that member.
#[component]
fn Way(id: CrewId, face: Memo<Face>, class: &'static str) -> impl IntoView {
    let chat = Chat::expect();
    let own = id.clone();
    let tone = Memo::new(move |_| chat.crew.tone(&own));
    let id = StoredValue::new(id);
    view! {
        <button
            type="button" class=format!("crew-item {class}") data-tone=tone
            data-state=move || face.with(|face| slug(face.state))
            on:click=move |_| super::open(chat.app, &chat.id(), id.get_value())
        >
            <Entry face/>
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread::chat::tests::rows;

    #[test]
    fn a_row_alone_tells_enough() {
        let row = &rows(1)[0];
        let mut call = ToolCall::new("Task", ToolKind::Subagent, "Look at é");
        call.agent = Some(SubagentInfo {
            title: "Reviewer".into(),
            ..SubagentInfo::default()
        });
        call.status = ToolStatus::Completed;
        call.ended_at = Some(row.created_at + 5);
        let face = from_row(row, &ItemBody::Tool(call.clone()), "\nAll good\nmore");
        assert_eq!(
            (face.title.as_str(), face.doing.as_str()),
            ("Reviewer", "All good")
        );
        assert_eq!(face.span, Some((row.created_at, Some(row.created_at + 5))));
        call.agent = None;
        let face = from_row(row, &ItemBody::Tool(call), "");
        assert_eq!(
            (face.title.as_str(), face.state),
            ("Look at é", CrewState::Unknown)
        );
    }
}
