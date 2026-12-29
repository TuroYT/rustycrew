//! Taking back what was just done to threads. The offer shows in the footer, where it never
//! moves or covers the list.

use crate::app::use_app;
use crate::ui::{Glyph, Icon, InlineButton};
use leptos::prelude::*;
use rustycrew_i18n::{one, t};
use std::time::Duration;

const OFFERED_FOR: Duration = Duration::from_secs(5);
/// As long as the fade in the stylesheet.
const FADE: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    Settled,
    Snoozed,
    Unpinned,
    Archived,
    Discarded,
}

impl Done {
    fn verb(self, count: usize) -> &'static str {
        // French agrees with what was done to.
        let single = one(count);
        match self {
            Self::Settled if single => t!("Settled", "Classé"),
            Self::Settled => t!("Settled", "Classés"),
            Self::Snoozed => t!("Snoozed", "En pause"),
            Self::Unpinned if single => t!("Unpinned", "Désépinglé"),
            Self::Unpinned => t!("Unpinned", "Désépinglés"),
            Self::Archived if single => t!("Archived", "Archivé"),
            Self::Archived => t!("Archived", "Archivés"),
            Self::Discarded if single => t!("Discarded", "Supprimé"),
            Self::Discarded => t!("Discarded", "Supprimés"),
        }
    }
}

/// `Settled,` or `Settled 3,`: the button that follows ends the sentence.
fn summary(done: Done, count: usize) -> String {
    let verb = done.verb(count);
    match count {
        1 => format!("{verb},"),
        count => t!(
            format!("{verb} {count},"),
            format!("{count} {},", verb.to_lowercase())
        ),
    }
}

struct Step {
    done: Done,
    count: usize,
    /// Not a `Callback`: the row that made the change is often gone by then.
    undo: Box<dyn Fn() + Send + Sync>,
}

/// The last changes, newest last. All of them expire together, after the last one.
#[derive(Clone, Copy)]
pub struct Undo {
    steps: RwSignal<Vec<Step>>,
    expiry: StoredValue<Option<TimeoutHandle>>,
}

impl Undo {
    pub fn new() -> Self {
        Self {
            steps: RwSignal::new(Vec::new()),
            expiry: StoredValue::new(None),
        }
    }

    pub fn offer(&self, done: Done, count: usize, undo: impl Fn() + Send + Sync + 'static) {
        let undo = Box::new(undo);
        self.steps
            .update(|steps| steps.push(Step { done, count, undo }));
        self.restart();
    }

    fn restart(&self) {
        let steps = self.steps;
        let expire = move || {
            steps.try_update(Vec::clear);
        };
        let timer = set_timeout_with_handle(expire, OFFERED_FOR).ok();
        let before = self
            .expiry
            .try_update_value(|expiry| std::mem::replace(expiry, timer));
        if let Some(before) = before.flatten() {
            before.clear();
        }
    }

    /// Takes the last change back. False when there is none.
    pub fn run(&self) -> bool {
        let Some(step) = self.steps.try_update(Vec::pop).flatten() else {
            return false;
        };
        self.restart();
        (step.undo)();
        true
    }
}

#[component]
pub fn UndoNotice() -> impl IntoView {
    let app = use_app();
    let undo = app.sidebar.undo;
    let text = Memo::new(move |_| {
        undo.steps
            .with(|steps| steps.last().map(|step| summary(step.done, step.count)))
    });
    // The text stays while it fades out.
    let shown = RwSignal::new(None::<String>);
    Effect::new(move || match text.get() {
        Some(text) => shown.set(Some(text)),
        None => {
            if let Ok(timer) = set_timeout_with_handle(move || shown.set(None), FADE) {
                on_cleanup(move || timer.clear());
            }
        }
    });
    let label = move || match app.commands.shortcut("thread.undo") {
        Some(keys) => t!(format!("Undo ({keys})"), format!("Annuler ({keys})")),
        None => t!("Undo", "Annuler").to_owned(),
    };
    view! {
        // Always there, so that a change of its text is read out.
        <div class="undo" role="status" class:leaving=move || text.with(Option::is_none)>
            {move || shown.get().map(|text| view! {
                <span>{text}</span>
                <InlineButton disabled=Signal::derive(move || shown.with(Option::is_none)) on:click=move |_| {
                    undo.run();
                }>
                    <Glyph icon=Icon::Undo2/>
                    <span>{label}</span>
                </InlineButton>
            })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_thread_is_not_counted() {
        assert_eq!(summary(Done::Settled, 1), "Settled,");
        assert_eq!(summary(Done::Archived, 3), "Archived 3,");
    }
}
