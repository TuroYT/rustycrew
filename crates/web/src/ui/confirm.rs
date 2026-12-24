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
use leptos::prelude::*;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Question {
    pub title: String,
    /// What will happen, and what will not.
    pub body: String,
}

impl Question {
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
        }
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
    question: Question,
    choices: Vec<Choice>,
}

impl Ui {
    /// Asks, and runs the choice made. Nothing runs when the user cancels.
    pub fn ask(&self, question: Question, choices: Vec<Choice>) {
        self.question.set(Some(Asked { question, choices }));
    }
}

#[component]
pub fn QuestionHost() -> impl IntoView {
    let asked = use_app().ui.question;
    let close = move || asked.set(None);
    move || {
        asked.get().map(|Asked { question, choices }| {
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
                    <Button attr:autofocus=true on:click=move |_| close()>"Cancel"</Button>
                    {choices}
                }
                .into_any()
            };
            view! {
                <AlertDialog title=question.title on_close=move |()| close() footer=Box::new(footer)>
                    {question.body}
                </AlertDialog>
            }
        })
    }
}
