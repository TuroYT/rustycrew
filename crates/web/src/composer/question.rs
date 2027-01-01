//! The questions of the agent, in a drawer on top of the composer. The composer itself is
//! where an answer of one's own is written. Styles: `styles/composer.css`.

use crate::app::use_app;
use crate::thread::markdown::Markdown;
use crate::ui::{Glyph, Icon, IconButton, Kbd, Kind, Size};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{Question, RequestId};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use wasm_bindgen::JsCast;

/// A choice shows for this long before the next question takes its place.
const ADVANCE_AFTER: Duration = Duration::from_millis(200);

/// The answer to one question so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    chosen: BTreeSet<usize>,
    /// Written instead of the options, or besides them.
    pub own: String,
}

impl Answer {
    /// Presses an option. A single choice replaces what was written.
    fn toggle(&mut self, option: usize, multiple: bool) {
        if !multiple {
            self.chosen = BTreeSet::from([option]);
            self.own.clear();
        } else if !self.chosen.remove(&option) {
            self.chosen.insert(option);
        }
    }

    /// Whether an option counts: words of one's own win over a single choice.
    fn holds(&self, option: usize, multiple: bool) -> bool {
        self.chosen.contains(&option) && (multiple || self.own.trim().is_empty())
    }

    fn values(&self, question: &Question) -> Vec<String> {
        let options = question.options.iter().enumerate();
        let mut values: Vec<String> = options
            .filter(|(at, _)| self.holds(*at, question.multiple))
            .map(|(_, option)| option.label.clone())
            .collect();
        let own = self.own.trim();
        if !own.is_empty() {
            values.push(own.to_owned());
        }
        values
    }
}

/// Every answer, by question.
fn collect(questions: &[Question], answers: &[Answer]) -> BTreeMap<String, Vec<String>> {
    questions
        .iter()
        .zip(answers)
        .map(|(question, answer)| (question.id.clone(), answer.values(question)))
        .collect()
}

/// The digit a key stands for as an option, from 0. In the field a digit is typed, so there
/// it takes Alt, or Ctrl on a Mac.
fn digit(key: &str, code: &str, held: Held, in_field: bool, mac: bool) -> Option<usize> {
    let digit = if in_field {
        let option = held.alt && !held.ctrl;
        let control = held.ctrl && !held.alt && mac;
        // On some Mac keyboards Option and a digit write a sign: it stays a sign.
        let writes = option && mac && key.len() == 1 && key.as_bytes()[0].is_ascii_punctuation();
        if held.meta || held.shift || writes || !(option || control) {
            return None;
        }
        // not translated
        code.strip_prefix("Digit")?
    } else {
        if held.meta || held.ctrl || held.alt {
            return None;
        }
        key
    };
    match digit.as_bytes() {
        [digit @ b'1'..=b'9'] => Some(usize::from(digit - b'1')),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Held {
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
}

/// The request being answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub id: RequestId,
    pub questions: Vec<Question>,
}

/// Where the answers stand. Shared by the drawer, the field and the button that sends.
#[derive(Clone, Copy)]
pub struct Quiz {
    pub asked: Memo<Option<Asked>>,
    pub at: RwSignal<usize>,
    pub answers: RwSignal<Vec<Answer>>,
    /// The answers are on their way.
    pub busy: RwSignal<bool>,
    timer: StoredValue<Option<TimeoutHandle>>,
}

impl Quiz {
    pub fn new(asked: Memo<Option<Asked>>) -> Self {
        let this = Self {
            asked,
            at: RwSignal::new(0),
            answers: RwSignal::new(Vec::new()),
            busy: RwSignal::new(false),
            timer: StoredValue::new(None),
        };
        // Each request starts from nothing.
        Effect::new(move |before: Option<Option<RequestId>>| {
            let (id, count) = asked.with(|asked| {
                let id = asked.as_ref().map(|asked| asked.id.clone());
                (id, asked.as_ref().map_or(0, |asked| asked.questions.len()))
            });
            if before.as_ref() != Some(&id) {
                this.cancel();
                this.at.set(0);
                this.answers.set(vec![Answer::default(); count]);
                this.busy.set(false);
            }
            id
        });
        on_cleanup(move || this.cancel());
        this
    }

    fn cancel(&self) {
        if let Some(timer) = self.timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    }

    pub fn question(&self) -> Option<Question> {
        let at = self.at.get();
        self.asked
            .with(|asked| asked.as_ref()?.questions.get(at).cloned())
    }

    pub fn is_open(&self) -> bool {
        self.asked.with(Option::is_some)
    }

    pub fn count(&self) -> usize {
        self.asked
            .with(|asked| asked.as_ref().map_or(0, |asked| asked.questions.len()))
    }

    pub fn is_last(&self) -> bool {
        self.at.get() + 1 >= self.count()
    }

    /// Whether the question on screen has an answer.
    pub fn is_answered(&self) -> bool {
        let at = self.at.get();
        self.question().is_some_and(|question| {
            self.answers.with(|answers| {
                answers
                    .get(at)
                    .is_some_and(|answer| !answer.values(&question).is_empty())
            })
        })
    }

    pub fn has_choice(&self) -> bool {
        let at = self.at.get();
        self.answers.with(|answers| {
            answers
                .get(at)
                .is_some_and(|answer| !answer.chosen.is_empty())
        })
    }

    /// What was written for the question on screen.
    pub fn own(&self) -> String {
        let at = self.at.get();
        self.answers.with(|answers| {
            answers
                .get(at)
                .map(|answer| answer.own.clone())
                .unwrap_or_default()
        })
    }

    pub fn write(&self, text: &str) {
        let at = self.at.get_untracked();
        let same = self
            .answers
            .with_untracked(|answers| answers.get(at).is_none_or(|answer| answer.own == text));
        if !same {
            self.cancel();
            self.answers.update(|answers| {
                if let Some(answer) = answers.get_mut(at) {
                    text.clone_into(&mut answer.own);
                }
            });
        }
    }

    pub fn all(&self) -> BTreeMap<String, Vec<String>> {
        self.asked.with_untracked(|asked| {
            self.answers.with_untracked(|answers| {
                asked
                    .as_ref()
                    .map(|asked| collect(&asked.questions, answers))
                    .unwrap_or_default()
            })
        })
    }

    pub fn previous(&self) {
        self.cancel();
        self.at.update(|at| *at = at.saturating_sub(1));
    }
}

/// The drawer. Folding it shows the conversation behind.
#[component]
pub fn QuestionDrawer(
    quiz: Quiz,
    /// The field of the composer has the focus.
    in_field: Signal<bool>,
    #[prop(into)] can_answer: Signal<bool>,
    /// Goes on to the next question, or sends the answers.
    on_advance: Callback<()>,
    on_dismiss: Callback<()>,
) -> impl IntoView {
    let app = use_app();
    let folded = RwSignal::new(false);
    let options = NodeRef::<html::Div>::new();
    let id = crate::ui::unique();
    let mac = app.commands.is_mac();
    Effect::new(move |_| {
        quiz.at.track();
        quiz.asked.track();
        folded.set(false);
    });
    let locked = Signal::derive(move || quiz.busy.get() || !can_answer.get());

    let advance = move || {
        let had_focus = options
            .try_get_untracked()
            .flatten()
            .is_some_and(|options| {
                let active = document().active_element();
                options.contains(active.as_ref().map(AsRef::as_ref))
            });
        on_advance.run(());
        // The next options take the place of the one that had the focus.
        if had_focus {
            request_animation_frame(|| {
                super::focus_first(
                    ".question-options [aria-pressed=true], .question-options button",
                );
            });
        }
    };
    let press = move |option: usize| {
        let question = untrack(|| quiz.question());
        let Some(question) = question.filter(|question| option < question.options.len()) else {
            return;
        };
        if locked.get_untracked() {
            return;
        }
        let at = quiz.at.get_untracked();
        quiz.cancel();
        quiz.answers.update(|answers| {
            if let Some(answer) = answers.get_mut(at) {
                answer.toggle(option, question.multiple);
            }
        });
        if !question.multiple {
            let timer = set_timeout_with_handle(advance, ADVANCE_AFTER).ok();
            quiz.timer.set_value(timer);
        }
    };
    let commands = crate::app::use_app().commands;
    let keys = window_event_listener(leptos::ev::keydown, move |event| {
        if event.default_prevented() || event.is_composing() || folded.get_untracked() {
            return;
        }
        // A side conversation may be asking too.
        if !commands.take(&event) {
            return;
        }
        let place = crate::commands::focus();
        let field = place.composer_focus && in_field.get_untracked();
        let elsewhere = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .and_then(|target| {
                target
                    // not translated
                    .closest("[data-layer], dialog, input, textarea, select, [data-keys=terminal]")
                    .ok()
                    .flatten()
            });
        if !field && (elsewhere.is_some() || place.editable_focus) {
            return;
        }
        let held = Held {
            ctrl: event.ctrl_key(),
            alt: event.alt_key(),
            shift: event.shift_key(),
            meta: event.meta_key(),
        };
        if let Some(option) = digit(&event.key(), &event.code(), held, field, mac) {
            event.prevent_default();
            if !event.repeat() {
                press(option);
            }
        }
    });
    on_cleanup(move || keys.remove());
    let prefix = move || match (in_field.get(), mac) {
        (false, _) => "",
        (true, true) => "⌥",
        (true, false) => "Alt+",
    };

    let shown = Memo::new(move |_| quiz.question());
    move || {
        let question = shown.get()?;
        let multiple = question.multiple;
        let text = question.text.clone();
        Some(view! {
            <section
                class="shelf-banner question" aria-label=t!("The agent has a question", "L’agent a une question")
                data-takes-digits=move || (!folded.get()).then_some("")
            >
                <div class="question-head">
                    <h2 class="question-heading"><button
                        type="button" class="question-fold" aria-expanded=move || if folded.get() { "false" } else { "true" }
                        aria-controls=format!("question-{id}")
                        data-tip=move || if folded.get() {
                            t!("Show the question and its options", "Afficher la question et ses options")
                        } else {
                            t!("Hide the question and its options", "Masquer la question et ses options")
                        }
                        on:click=move |_| folded.update(|folded| *folded = !*folded)
                    >
                        <span class="question-title cut" class:truncate=move || folded.get() dir="auto">{question.header.clone()}</span>
                        {move || folded.get().then(|| view! {
                            <span class="question-folded" dir="auto">{text.clone()}</span>
                        })}
                        <span class="question-end">
                            {move || (quiz.count() > 1).then(|| view! {
                                <span class="question-count">{format!("{}/{}", quiz.at.get() + 1, quiz.count())}</span>
                            })}
                            <span class="question-chevron" class:folded=move || folded.get()>
                                <Glyph icon=Icon::ChevronDown/>
                            </span>
                        </span>
                    </button></h2>
                    <IconButton
                        icon=Icon::X label={t!("Dismiss question without answering", "Fermer la question sans répondre")} kind=Kind::Ghost size=Size::Xs
                        disabled=locked on:click=move |_| on_dismiss.run(())
                    />
                </div>
                <Show when=move || !folded.get()>
                    <div class="question-body" id=format!("question-{id}")>
                        <div id=format!("question-text-{id}") class="question-text">
                            <Markdown text=question.text.clone() streaming=false/>
                        </div>
                        <div
                            class="question-options" role="group" node_ref=options
                            aria-labelledby=format!("question-text-{id}")
                        >
                            {question.options.iter().cloned().enumerate().map(|(at, option)| {
                                let is_on = Memo::new(move |_| quiz.answers.with(|answers| {
                                    let answer = answers.get(quiz.at.get());
                                    answer.is_some_and(|answer| answer.holds(at, multiple))
                                }));
                                let about = Some(option.description)
                                    .filter(|about| !about.is_empty() && *about != option.label);
                                view! {
                                    <button
                                        type="button" class="question-option" disabled=locked
                                        aria-pressed=move || if is_on.get() { "true" } else { "false" }
                                        on:click=move |_| press(at)
                                    >
                                        <span class="question-mark" class:question-check=multiple aria-hidden="true">
                                            {multiple.then(|| view! { <Glyph icon=Icon::Check/> })}
                                        </span>
                                        <span class="question-label">
                                            <strong dir="auto">{option.label}</strong>
                                            {about.map(|about| view! { <small dir="auto">{about}</small> })}
                                        </span>
                                        {(at < 9).then(|| view! {
                                            <Kbd keys=Signal::derive(move || format!("{}{}", prefix(), at + 1))/>
                                        })}
                                    </button>
                                }
                            }).collect_view()}
                        </div>
                    </div>
                </Show>
            </section>
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::QuestionOption;

    fn question(id: &str, multiple: bool) -> Question {
        let option = |label: &str| QuestionOption {
            label: label.into(),
            description: String::new(),
        };
        Question {
            id: id.into(),
            header: "H".into(),
            text: "T".into(),
            options: vec![option("a"), option("b")],
            multiple,
            allow_other: true,
        }
    }

    #[test]
    fn one_choice_is_replaced_and_several_add_up() {
        let mut one = Answer::default();
        one.toggle(0, false);
        one.toggle(1, false);
        assert_eq!(one.values(&question("q", false)), ["b"]);
        // Pressing it again keeps it: there is always one.
        one.toggle(1, false);
        assert_eq!(one.values(&question("q", false)), ["b"]);
        let mut many = Answer::default();
        many.toggle(1, true);
        many.toggle(0, true);
        assert_eq!(many.values(&question("q", true)), ["a", "b"]);
        many.toggle(1, true);
        assert_eq!(many.values(&question("q", true)), ["a"]);
    }

    #[test]
    fn words_win_over_one_choice_and_join_several() {
        let mut answer = Answer::default();
        answer.toggle(0, false);
        answer.own = " mine ".into();
        assert_eq!(answer.values(&question("q", false)), ["mine"]);
        assert_eq!(answer.values(&question("q", true)), ["a", "mine"]);
        // Without them the choice is back.
        answer.own = " ".into();
        assert_eq!(answer.values(&question("q", false)), ["a"]);
        answer.own = "x".into();
        answer.toggle(1, false);
        assert_eq!(answer.values(&question("q", false)), ["b"]);
    }

    #[test]
    fn answers_go_by_question_and_blank_ones_are_empty() {
        let questions = [question("x", false), question("y", false)];
        let mut first = Answer::default();
        first.toggle(1, false);
        let all = collect(&questions, &[first, Answer::default()]);
        assert_eq!(all["x"], ["b"]);
        assert!(all["y"].is_empty());
        assert!(collect(&[], &[]).is_empty());
    }

    #[test]
    fn digits_pick_outside_the_field_and_need_alt_inside() {
        let none = Held::default();
        let alt = Held { alt: true, ..none };
        let ctrl = Held { ctrl: true, ..none };
        assert_eq!(digit("1", "Digit1", none, false, false), Some(0));
        assert_eq!(digit("9", "Digit9", none, false, false), Some(8));
        for key in ["0", "a", "12", ""] {
            assert_eq!(digit(key, "", none, false, false), None, "{key}");
        }
        assert_eq!(digit("1", "Digit1", alt, false, false), None);
        assert_eq!(digit("1", "Digit1", none, true, false), None);
        assert_eq!(digit("&", "Digit1", alt, true, false), Some(0));
        assert_eq!(digit("1", "Numpad1", alt, true, false), None);
        assert_eq!(digit("1", "Digit1", ctrl, true, false), None);
        assert_eq!(digit("1", "Digit1", ctrl, true, true), Some(0));
        // Option writes a sign on this Mac keyboard, and a letter on that one.
        assert_eq!(digit("#", "Digit3", alt, true, true), None);
        assert_eq!(digit("¡", "Digit1", alt, true, true), Some(0));
    }
}
