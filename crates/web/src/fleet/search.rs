//! Searching the other machines: titles at once, messages when each of them answers.

use super::rows::{self, Found, Standing};
use super::{Fleet, Machine};
use crate::sidebar::search::{Hits, LEAST, MOST_HITS, TYPING_PAUSE};
use leptos::prelude::*;
use rustycrew_i18n::tf;
use rustycrew_proto::rpc::{SearchHit, ThreadsSearch};
use std::collections::BTreeMap;

/// A search over some machines. `Copy`.
#[derive(Clone, Copy)]
pub struct Elsewhere {
    pub found: Memo<Vec<Found>>,
    /// Some machine has not answered yet.
    pub is_asking: Memo<bool>,
    /// What the results lack, in words.
    pub missing: Memo<Option<String>>,
}

/// What each machine found in its messages, by its id.
type Answers = BTreeMap<String, Hits>;

/// Searches the threads of `machines` for a text.
pub fn search(
    machines: impl Fn() -> Vec<Machine> + Copy + Send + Sync + 'static,
    text: impl Fn() -> String + Copy + Send + Sync + 'static,
) -> Elsewhere {
    let text = Memo::new(move |_| text());
    let answers = ask(machines, text);
    let on = move || text.with(|text| !text.trim().is_empty());
    let found = Memo::new(move |_| {
        if !on() {
            return Vec::new();
        }
        let threads: Vec<_> = machines().iter().map(Machine::threads).collect();
        text.with(|text| rows::search(text, &threads, &answers.with(hits)))
    });
    let is_asking = Memo::new(move |_| {
        answers.with(|answers| answers.values().any(|hits| *hits == Hits::Asked))
    });
    let missing = Memo::new(move |_| {
        if !on() {
            return None;
        }
        let searched = |machine: &Machine| {
            let is_live = machine
                .standing
                .with(|standing| *standing == Standing::Live);
            is_live && answers.with(|answers| answers.get(&machine.id()) != Some(&Hits::Failed))
        };
        let machines = machines().into_iter();
        let names = machines.filter(|machine| !searched(machine));
        unsearched(&names.map(|machine| machine.name.get()).collect::<Vec<_>>())
    });
    Elsewhere {
        found,
        is_asking,
        missing,
    }
}

impl Fleet {
    /// Searches every machine but the one on screen.
    pub fn search(self, text: impl Fn() -> String + Copy + Send + Sync + 'static) -> Elsewhere {
        search(move || self.others.get(), text)
    }
}

fn hits(answers: &Answers) -> BTreeMap<String, Vec<SearchHit>> {
    let found = answers.iter().filter_map(|(machine, hits)| match hits {
        Hits::Found(found) => Some((machine.clone(), found.clone())),
        _ => None,
    });
    found.collect()
}

/// Names the machines whose messages were not searched.
fn unsearched(names: &[String]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let names = names.join(", ");
    Some(tf!(
        "Messages not searched on {names}. Titles come from the last visit.",
        "Messages non cherchés sur {names}. Les titres datent de la dernière visite."
    ))
}

/// Asks the machines that are connected once the text stops changing.
fn ask(
    machines: impl Fn() -> Vec<Machine> + Copy + Send + Sync + 'static,
    text: Memo<String>,
) -> RwSignal<Answers> {
    let answers = RwSignal::new(Answers::new());
    let live = Memo::new(move |_| {
        let live = machines().into_iter();
        let live = live.filter(|machine| machine.standing.with(|s| *s == Standing::Live));
        live.map(|machine| machine.id()).collect::<Vec<_>>()
    });
    Effect::new(move || {
        let asked = text.get();
        let live = live.get();
        let query = asked.trim().to_owned();
        if query.chars().count() < LEAST {
            answers.update(Answers::clear);
            return;
        }
        answers.set(live.iter().map(|id| (id.clone(), Hits::Asked)).collect());
        let send = move || {
            let machines = untrack(machines).into_iter();
            for machine in machines.filter(|machine| live.contains(&machine.id())) {
                let asked = asked.clone();
                let call = ThreadsSearch {
                    query: query.clone(),
                    limit: MOST_HITS,
                };
                let id = machine.id();
                machine.net.call_then(call, move |reply| {
                    // The answer to a text that changed since is of no use.
                    if text.try_with_untracked(|text| *text == asked) == Some(true) {
                        answers.try_update(|answers| {
                            answers.insert(id, reply.map_or(Hits::Failed, Hits::Found))
                        });
                    }
                });
            }
        };
        if let Ok(timer) = set_timeout_with_handle(send, TYPING_PAUSE) {
            on_cleanup(move || timer.clear());
        }
    });
    answers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_machines_that_were_not_searched_are_named() {
        assert_eq!(unsearched(&[]), None);
        let one = unsearched(&["attic".into()]).unwrap();
        assert!(one.starts_with("Messages not searched on attic."), "{one}");
        let two = unsearched(&["attic".into(), "lab".into()]).unwrap();
        assert!(two.contains("attic, lab"), "{two}");
    }

    #[test]
    fn only_answers_count_as_found() {
        let answers = Answers::from([
            ("a".to_owned(), Hits::Asked),
            ("b".to_owned(), Hits::Failed),
            ("c".to_owned(), Hits::Found(Vec::new())),
        ]);
        assert_eq!(hits(&answers).into_keys().collect::<Vec<_>>(), ["c"]);
    }
}
