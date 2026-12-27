//! The crew as signals: a change touches the members that changed, and nobody else.

use super::entry::Face;
use super::order;
use leptos::prelude::*;
use rustycrew_proto::*;
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub struct Roster {
    pub crew: RwSignal<Crew>,
    /// Those that were shown.
    known: StoredValue<HashMap<CrewId, ArcRwSignal<CrewMember>>>,
}

impl Roster {
    pub fn new(crew: ArcRwSignal<Crew>) -> Self {
        let roster = Self {
            crew: RwSignal::from(crew),
            known: StoredValue::default(),
        };
        Effect::new(move || roster.look());
        roster
    }

    /// Writes what changed into the signals.
    fn look(self) {
        let shown = self.known.get_value();
        self.crew.with(|crew| {
            for member in &crew.members {
                if let Some(signal) = shown.get(&member.id)
                    && signal.with_untracked(|known| known != member)
                {
                    signal.set(member.clone());
                }
            }
        });
    }

    /// Looks a member up without tracking who comes and goes.
    pub fn member(self, id: &CrewId) -> Option<RwSignal<CrewMember>> {
        let known = self.known.with_value(|known| known.get(id).cloned());
        let signal = known.or_else(|| {
            let member = self.crew.with_untracked(|crew| crew.member(id).cloned())?;
            let signal = ArcRwSignal::new(member);
            self.known
                .update_value(|known| drop(known.insert(id.clone(), signal.clone())));
            Some(signal)
        })?;
        Some(RwSignal::from(signal))
    }

    /// Tracked.
    pub fn is_run(self, id: &CrewId) -> bool {
        id.index.is_none() && self.crew.with(|crew| crew.run(&id.row).is_some())
    }

    /// Tracked.
    pub fn has(self, id: &CrewId) -> bool {
        self.crew.with(|crew| {
            crew.member(id).is_some() || (id.index.is_none() && crew.run(&id.row).is_some())
        })
    }

    /// The colour of a member, by its place among all, so that neighbours differ. A workflow
    /// has none. Tracked.
    pub fn tone(self, id: &CrewId) -> Option<usize> {
        self.crew
            .with(|crew| crew.members.iter().position(|member| member.id == *id))
            .map(|at| at % crate::tone::TONES)
    }

    /// What to show of a member. `None` for somebody nobody knows.
    pub fn face(self, id: &CrewId) -> Option<Memo<Face>> {
        let member = self.member(id)?;
        let after = Memo::new(move |_| {
            let (id, waits) =
                member.with(|member| (member.id.clone(), member.state == CrewState::Queued));
            if !waits || id.index.is_none() {
                return None;
            }
            self.crew.with(|crew| {
                let members: Vec<&CrewMember> = crew.members_of(&id.row).collect();
                order::after(crew.member(&id)?, crew.run(&id.row)?, &members)
            })
        });
        Some(Memo::new(move |_| {
            member.with(|member| Face::of_member(member, after.get()))
        }))
    }

    /// What to show of a workflow.
    pub fn run_face(self, row: &ItemId) -> Memo<Face> {
        let row = row.clone();
        Memo::new(move |before: Option<&Face>| {
            let face = self.crew.with(|crew| {
                let members: Vec<&CrewMember> = crew.members_of(&row).collect();
                Some(Face::of_run(crew.run(&row)?, &members))
            });
            // It went with its row: this will not be shown much longer.
            face.or_else(|| before.cloned()).unwrap_or_default()
        })
    }
}
