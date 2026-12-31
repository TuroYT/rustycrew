//! Questions asked before something that cannot be taken back.
//!
//! ```ignore
//! app.ui.ask(
//!     Question::new("Delete this thread?", "The conversation is deleted for good."),
//!     vec![Choice::danger("Delete thread", move || app.run(…))],
//! );
//! ```

use super::Ui;
use super::button::{Button, Kind};
use super::dialog::AlertDialog;
use crate::app::use_app;
use crate::router::Route;
use leptos::prelude::*;
use rustycrew_i18n::common;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Question {
    pub title: String,
    /// What will happen, and what will not.
    pub body: String,
    /// Paths it is about, shown in full above the text.
    paths: Vec<String>,
    /// The button that changes nothing. `None` says Cancel.
    refuse: Option<String>,
}

impl Question {
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            paths: Vec::new(),
            refuse: None,
        }
    }

    #[must_use]
    pub fn about(mut self, paths: impl IntoIterator<Item = String>) -> Self {
        self.paths = paths.into_iter().collect();
        self
    }

    #[must_use]
    pub fn refuse(mut self, label: impl Into<String>) -> Self {
        self.refuse = Some(label.into());
        self
    }
}

/// One way to go ahead. Cancelling is always offered besides.
#[derive(Clone)]
pub struct Choice {
    /// Says what happens: `Delete thread and worktree`.
    label: String,
    kind: Kind,
    /// Not a `Callback`: the menu that asks is often gone before the answer.
    run: Arc<dyn Fn() + Send + Sync>,
}

impl Choice {
    fn new(kind: Kind, label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            label: label.into(),
            kind,
            run: Arc::new(run),
        }
    }
    pub fn primary(label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self::new(Kind::Primary, label, run)
    }
    pub fn secondary(label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self::new(Kind::Outline, label, run)
    }
    pub fn danger(label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self::new(Kind::Destructive, label, run)
    }
    /// Destroys something too, beside a milder choice that is the usual one.
    pub fn quiet_danger(label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self::new(Kind::DestructiveOutline, label, run)
    }
}

#[derive(Clone)]
pub struct Asked {
    id: u64,
    question: Question,
    choices: Vec<Choice>,
}

impl Ui {
    /// Asks, and runs the choice made. Nothing runs when the user cancels.
    pub fn ask(&self, question: Question, choices: Vec<Choice>) {
        self.question.set(Some(Asked {
            id: super::unique(),
            question,
            choices,
        }));
    }
}

#[component]
pub fn QuestionHost() -> impl IntoView {
    let app = use_app();
    let asked = app.ui.question;
    // What a question is about can go away with the screen that asked it.
    Effect::new(move |before: Option<Route>| {
        let now = app.router.route.get();
        if before.is_some_and(|before| before != now) {
            asked.set(None);
        }
        now
    });
    // Each question is drawn anew: over the one before, its buttons would answer both.
    view! {
        <For each=move || asked.get() key=|asked| asked.id let:one>
            {question(one, asked)}
        </For>
    }
}

fn question(
    Asked {
        question, choices, ..
    }: Asked,
    asked: RwSignal<Option<Asked>>,
) -> impl IntoView {
    let close = move || asked.set(None);
    let Question {
        title,
        body,
        paths,
        refuse,
    } = question;
    let refuse = refuse.unwrap_or_else(|| common::CANCEL.get().to_owned());
    let footer = move || {
        let choices = choices
            .into_iter()
            .map(|choice| {
                let run = move |_| {
                    close();
                    (choice.run)();
                };
                view! { <Button kind=choice.kind on:click=run>{choice.label}</Button> }
            })
            .collect_view();
        view! {
            // First in line for the focus: Enter alone must not destroy anything.
            <Button attr:autofocus=true on:click=move |_| close()>{refuse}</Button>
            {choices}
        }
        .into_any()
    };
    view! {
        <AlertDialog title on_close=move |()| close() footer=Box::new(footer)>
            {(!paths.is_empty()).then(|| view! {
                <ul class="question-paths" dir="ltr">
                    {paths.into_iter().map(|path| view! { <li>{path}</li> }).collect_view()}
                </ul>
            })}
            {body}
        </AlertDialog>
    }
}
