//! The machines of the account, kept as the server has them.

use super::api;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::Machine;
use rustycrew_connect_api::link::MachineList;
use std::collections::HashMap;
use std::time::Duration;
use web_sys::AbortController;

/// How long to wait before a list that could not be read is asked for again.
const RETRY: Duration = Duration::from_secs(5);

/// A machine as it is called here: the second one with the same name is "desk (2)".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub machine: Machine,
    pub title: String,
    /// Another one has the same name, so the row says when each was added.
    pub shared: bool,
}

/// Numbers the machines that call themselves the same, the oldest first.
fn named(mut machines: Vec<Machine>) -> Vec<Named> {
    machines.sort_by(|a, b| {
        let key = |m: &Machine| (m.name.to_lowercase(), m.added_at, m.id.clone());
        key(a).cmp(&key(b))
    });
    let mut count: HashMap<String, usize> = HashMap::new();
    for machine in &machines {
        *count.entry(machine.name.to_lowercase()).or_default() += 1;
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    machines
        .into_iter()
        .map(|machine| {
            let name = machine.name.to_lowercase();
            let number = seen.entry(name.clone()).or_default();
            *number += 1;
            let title = match *number {
                1 => machine.name.clone(),
                number => format!("{} ({number})", machine.name),
            };
            Named {
                title,
                shared: count.get(&name).is_some_and(|count| *count > 1),
                machine,
            }
        })
        .collect()
}

/// Keeps the list as the server has it: each answer is followed by the next question, which the
/// server answers when something changed. It rests while the page is hidden.
#[derive(Clone, Copy)]
pub struct Follow {
    /// `None` until the first answer.
    pub machines: RwSignal<Option<Vec<Named>>>,
    /// Why the last question had no answer.
    pub problem: RwSignal<Option<String>>,
    signed_out: Callback<()>,
    tag: StoredValue<String>,
    /// Ends the question that is open.
    cancel: StoredValue<Option<AbortController>, LocalStorage>,
}

impl Follow {
    /// Goes on for the life of the component. `signed_out` hears when the session has ended.
    pub fn begin(signed_out: Callback<()>) -> Self {
        let follow = Self {
            machines: RwSignal::new(None),
            problem: RwSignal::new(None),
            signed_out,
            tag: StoredValue::new(String::new()),
            cancel: StoredValue::new_local(None),
        };
        follow.ask();
        let visible = window_event_listener(leptos::ev::visibilitychange, move |_| {
            if !document().hidden() {
                follow.ask();
            }
        });
        on_cleanup(move || {
            visible.remove();
            follow.stop();
        });
        follow
    }

    pub fn stop(self) {
        let open = self.cancel.try_update_value(Option::take);
        if let Some(open) = open.flatten() {
            open.abort();
        }
    }

    /// Asks at once, in place of a question that is still open.
    pub fn ask(self) {
        self.stop();
        let Ok(controller) = AbortController::new() else {
            return;
        };
        let signal = controller.signal();
        self.cancel.set_value(Some(controller));
        spawn_local(async move {
            while !signal.aborted() {
                let Some(known) = self.tag.try_get_value() else {
                    return;
                };
                let answer = api::machines(&known, &signal).await;
                if signal.aborted() {
                    return;
                }
                match answer {
                    Ok(list) => self.show(list),
                    Err(failed) => {
                        let _ = self.problem.try_set(Some(failed.message));
                        if failed.signed_out {
                            self.signed_out.run(());
                        }
                        gloo_timers::future::sleep(RETRY).await;
                    }
                }
                if document().hidden() {
                    return;
                }
            }
        });
    }

    fn show(self, list: MachineList) {
        self.tag.set_value(list.tag);
        let list = Some(named(list.machines));
        if self.machines.with_untracked(|now| *now != list) {
            self.machines.set(list);
        }
        if self.problem.with_untracked(Option::is_some) {
            self.problem.set(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(id: &str, name: &str, added_at: i64) -> Machine {
        Machine {
            id: id.into(),
            name: name.into(),
            version: "0.1.0".into(),
            key: String::new(),
            online: false,
            added_at,
            last_seen_at: None,
        }
    }

    #[test]
    fn machines_with_one_name_are_numbered_by_age() {
        let list = named(vec![
            machine("c", "desk", 30),
            machine("b", "Desk", 20),
            machine("a", "attic", 40),
            machine("d", "desk", 10),
        ]);
        let shown: Vec<_> = list
            .iter()
            .map(|named| {
                (
                    named.machine.id.as_str(),
                    named.title.as_str(),
                    named.shared,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("a", "attic", false),
                ("d", "desk", true),
                ("b", "Desk (2)", true),
                ("c", "desk (3)", true),
            ]
        );
        assert!(named(Vec::new()).is_empty());
    }
}
