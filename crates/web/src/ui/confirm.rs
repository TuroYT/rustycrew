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
use super::dialog::Dialog;
use crate::app::use_app;
use leptos::prelude::*;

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
#[derive(Clone, Debug)]
pub struct Choice {
    /// Says what happens: `Delete thread and worktree`.
    label: String,
    kind: Kind,
    run: Callback<()>,
}

impl Choice {
    fn new(kind: Kind, label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            label: label.into(),
            kind,
            run: Callback::new(move |()| run()),
        }
    }
    pub fn primary(label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self::new(Kind::Primary, label, run)
    }
    pub fn secondary(label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self::new(Kind::Secondary, label, run)
    }
    pub fn danger(label: impl Into<String>, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self::new(Kind::Danger, label, run)
    }
}

#[derive(Clone, Debug)]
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
                            choice.run.run(());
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
                <Dialog title=question.title size="small" on_close=move |()| close() footer=Box::new(footer)>
                    <p class="question">{question.body}</p>
                </Dialog>
            }
        })
    }
}
