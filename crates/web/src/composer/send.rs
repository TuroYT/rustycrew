//! The round button at the end of the composer: it sends, queues, steers, stops or resumes,
//! whatever makes sense now. Styles: `styles/composer.css`.

use super::input::Which;
use super::question::Quiz;
use crate::app::use_app;
use crate::ui::{Glyph, Icon, Spinner};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::Delivery;
use std::time::Duration;

/// A stop that nothing answered for this long can be asked for again.
const STOP_WAITS: Duration = Duration::from_secs(10);
/// What takes the place of Stop ignores presses this long, so that a second press on Stop
/// does not start something.
const STOP_LANDS: Duration = Duration::from_millis(500);

/// What the button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Send,
    Queue,
    Steer,
    /// Answers a request with what is written: a refusal and why.
    Feedback,
    /// Writes a changed message back into the queue.
    Update,
    Resume,
    Stop,
}

/// What decides it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Situation {
    pub running: bool,
    pub stopping: bool,
    /// Messages wait for the user to go on.
    pub paused: bool,
    /// Nothing is written or attached.
    pub empty: bool,
    pub editing: bool,
    /// The agent waits for a yes or a no.
    pub asked: bool,
}

/// `delivery` is where a message would go during a turn.
pub fn act(now: Situation, delivery: Delivery) -> Act {
    match now {
        Situation { editing: true, .. } => Act::Update,
        Situation {
            empty: true,
            running,
            stopping,
            paused,
            ..
        } => {
            if running || stopping {
                Act::Stop
            } else if paused {
                Act::Resume
            } else {
                Act::Send
            }
        }
        Situation { asked: true, .. } => Act::Feedback,
        Situation { running: true, .. } => match delivery {
            Delivery::Queue => Act::Queue,
            Delivery::Steer => Act::Steer,
        },
        _ => Act::Send,
    }
}

impl Act {
    pub fn label(self) -> &'static str {
        match self {
            Self::Send => t!("Submit message", "Envoyer le message"),
            Self::Queue => t!("Queue message", "Mettre en file d’attente"),
            Self::Steer => t!("Steer message", "Réorienter"),
            Self::Feedback => t!("Decline and send feedback", "Refuser et envoyer un retour"),
            Self::Update => t!(
                "Update queued message",
                "Modifier le message en file d’attente"
            ),
            Self::Resume => t!("Resume thread", "Reprendre le fil"),
            Self::Stop => t!("Stop generation", "Arrêter la génération"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Queue => Icon::ListPlus,
            Self::Steer | Self::Feedback => Icon::CornerUpRight,
            Self::Update => Icon::Check,
            Self::Resume => Icon::Play,
            Self::Send | Self::Stop => Icon::ArrowUp,
        }
    }
}

/// `Click to steer, Ctrl-click or Ctrl+Enter to queue`.
fn both_ways(usual: Delivery, mac: bool, shortcut: Option<&str>) -> String {
    let (first, second) = match usual {
        Delivery::Steer => t!(
            ("steer", "queue"),
            ("réorienter", "mettre en file d’attente")
        ),
        Delivery::Queue => t!(
            ("queue", "steer"),
            ("mettre en file d’attente", "réorienter")
        ),
    };
    // not translated
    let key = if mac { "Cmd" } else { "Ctrl" };
    let or = shortcut.map_or_else(String::new, |keys| {
        t!(format!(" or {keys}"), format!(" ou {keys}"))
    });
    t!(
        format!("Click to {first}, {key}-click{or} to {second}"),
        format!("Cliquez pour {first}, {key}-clic{or} pour {second}")
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Ready,
    /// The agent was told and has not stopped yet.
    Pending,
    /// It still has not.
    Late,
    /// It has, a moment ago.
    Landed,
}

/// The state of Stop, shared by the button and the shortcut.
#[derive(Clone, Copy)]
pub struct Stopper {
    phase: RwSignal<Phase>,
    running: Signal<bool>,
    stop: Callback<()>,
    timer: StoredValue<Option<TimeoutHandle>>,
}

impl Stopper {
    pub fn new(running: Signal<bool>, stop: Callback<()>) -> Self {
        let this = Self {
            phase: RwSignal::new(Phase::Ready),
            running,
            stop,
            timer: StoredValue::new(None),
        };
        Effect::new(move |_| {
            if !running.get() && this.is_stopping_untracked() {
                this.enter(Phase::Landed, STOP_LANDS, Phase::Ready);
            }
        });
        on_cleanup(move || this.cancel());
        this
    }

    fn cancel(&self) {
        if let Some(timer) = self.timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    }

    fn enter(&self, phase: Phase, lasts: Duration, then: Phase) {
        self.cancel();
        self.phase.set(phase);
        let next = self.phase;
        let timer = set_timeout_with_handle(
            move || {
                next.try_set(then);
            },
            lasts,
        );
        self.timer.set_value(timer.ok());
    }

    pub fn ask(&self) {
        if self.running.get_untracked() && self.phase.get_untracked() != Phase::Pending {
            self.enter(Phase::Pending, STOP_WAITS, Phase::Late);
            self.stop.run(());
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.get()
    }

    pub fn is_pending(&self) -> bool {
        self.phase.get() == Phase::Pending
    }

    fn is_stopping_untracked(&self) -> bool {
        matches!(self.phase.get_untracked(), Phase::Pending | Phase::Late)
    }

    fn just_landed(&self) -> bool {
        self.phase.get_untracked() == Phase::Landed
    }
}

/// Whether the primary key is held, to show what a press would do with it.
fn primary_held(mac: bool) -> Signal<bool> {
    let held = RwSignal::new(false);
    let put = move |now: bool| {
        if held.get_untracked() != now {
            held.set(now);
        }
    };
    let look = move |event: &web_sys::KeyboardEvent| {
        put(if mac {
            event.meta_key()
        } else {
            event.ctrl_key()
        });
    };
    let down = window_event_listener(leptos::ev::keydown, move |event| look(&event));
    let up = window_event_listener(leptos::ev::keyup, move |event| look(&event));
    // The key can be let go in another window.
    let away = window_event_listener(leptos::ev::blur, move |_| put(false));
    on_cleanup(move || {
        down.remove();
        up.remove();
        away.remove();
    });
    held.into()
}

/// Keeps the focus where one writes when a button is pressed with the pointer.
fn keep_focus(event: web_sys::PointerEvent) {
    event.prevent_default();
}

#[component]
pub fn SendButton(
    now: Memo<Situation>,
    /// Where a message goes during a turn when nothing special is asked.
    usual: Memo<Delivery>,
    /// The agent can take the message either way now.
    both: Memo<bool>,
    /// The message is on its way.
    sending: Memo<bool>,
    /// It waits for its files.
    held: Signal<bool>,
    can_send: Memo<bool>,
    read_only: Signal<bool>,
    /// Why it cannot be sent, when that is not obvious.
    why: Memo<Option<String>>,
    on_send: Callback<Which>,
    #[prop(optional_no_strip)] on_resume: Option<Callback<()>>,
    #[prop(optional_no_strip)] stopper: Option<Stopper>,
) -> impl IntoView {
    let commands = use_app().commands;
    let mac = commands.is_mac();
    let primary = primary_held(mac);
    let shown = Memo::new(move |_| {
        let delivery = match (both.get() && primary.get(), usual.get()) {
            (true, Delivery::Queue) => Delivery::Steer,
            (true, Delivery::Steer) => Delivery::Queue,
            (false, usual) => usual,
        };
        act(now.get(), delivery)
    });
    let waits = move || sending.get() || held.get();
    let off = move || match shown.get() {
        _ if read_only.get() => true,
        Act::Stop => stopper.is_some_and(|stopper| stopper.is_pending()),
        Act::Resume => sending.get(),
        _ => waits() || !can_send.get(),
    };
    let label = move || match shown.get() {
        Act::Stop if stopper.is_some_and(|stopper| stopper.is_pending()) => {
            t!("Stopping", "Arrêt en cours")
        }
        act => act.label(),
    };
    let tip = move || match shown.get() {
        act if read_only.get() => t!(
            format!("{}: this device can only read", act.label()),
            format!("{} : cet appareil peut seulement lire", act.label())
        ),
        Act::Stop if stopper.is_some_and(|stopper| stopper.is_pending()) => {
            t!("Stopping…", "Arrêt en cours…").to_owned()
        }
        Act::Stop => commands.shortcut("thread.stop").map_or_else(
            || t!("Interrupt", "Interrompre").to_owned(),
            |keys| {
                t!(
                    format!("Interrupt ({keys})"),
                    format!("Interrompre ({keys})")
                )
            },
        ),
        _ if held.get() => t!("Sending when ready", "Envoi dès que possible").to_owned(),
        Act::Update if sending.get() => t!(
            "Updating queued message",
            "Modification du message en file d’attente"
        )
        .to_owned(),
        _ if sending.get() => t!("Submitting message", "Envoi du message").to_owned(),
        act => why.get().unwrap_or_else(|| match act {
            Act::Queue | Act::Steer if both.get() => {
                let keys = commands.shortcut("composer.send_other");
                both_ways(usual.get(), mac, keys.as_deref())
            }
            act => act.label().to_owned(),
        }),
    };
    let press = move |event: web_sys::MouseEvent| {
        if stopper.is_some_and(|stopper| stopper.just_landed()) || untrack(off) {
            return;
        }
        match shown.get_untracked() {
            Act::Stop => {
                if let Some(stopper) = stopper {
                    stopper.ask();
                }
            }
            Act::Resume => {
                if let Some(resume) = on_resume {
                    resume.run(());
                }
            }
            _ => {
                let primary = if mac {
                    event.meta_key()
                } else {
                    event.ctrl_key()
                };
                on_send.run(if primary && both.get_untracked() {
                    Which::Other
                } else {
                    Which::Usual
                });
            }
        }
    };
    view! {
        <button
            type="button" class="send" class:stop=move || shown.get() == Act::Stop
            class:resume=move || shown.get() == Act::Resume
            aria-label=label data-tip=tip
            // Not `disabled`, which would hide the reason.
            aria-disabled=move || off().then_some("true")
            aria-busy=move || waits().then_some("true")
            on:pointerdown=keep_focus
            on:click=press
        >
            {move || match shown.get() {
                Act::Stop => view! {
                    <svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
                        <rect x="2" y="2" width="8" height="8" rx="1.5"/>
                    </svg>
                }.into_any(),
                _ if waits() => view! { <Spinner/> }.into_any(),
                act => view! { <Glyph icon=act.icon()/> }.into_any(),
            }}
        </button>
    }
}

/// `Next question`, `Submit answer`...
fn answer_label(busy: bool, last: bool, at: usize) -> &'static str {
    match (busy, last, at) {
        (true, ..) => t!("Submitting...", "Envoi…"),
        (_, false, _) => t!("Next question", "Question suivante"),
        (_, true, 0) => t!("Submit answer", "Envoyer la réponse"),
        (_, true, _) => t!("Submit answers", "Envoyer les réponses"),
    }
}

/// What takes the place of the round button while the agent waits for answers.
#[component]
pub fn AnswerButtons(
    quiz: Quiz,
    #[prop(into)] can_answer: Signal<bool>,
    on_advance: Callback<()>,
) -> impl IntoView {
    let off = Memo::new(move |_| quiz.busy.get() || !can_answer.get());
    view! {
        <Show when=move || quiz.at.with(|at| *at > 0)>
            <button
                type="button" class="pill pill-outline" disabled=off
                on:pointerdown=keep_focus on:click=move |_| quiz.previous()
            >
                {t!("Previous", "Précédent")}
            </button>
        </Show>
        <button
            type="button" class="pill"
            disabled=move || off.get() || !quiz.is_answered()
            on:pointerdown=keep_focus on:click=move |_| on_advance.run(())
        >
            {move || answer_label(quiz.busy.get(), quiz.is_last(), quiz.at.get())}
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Situation = Situation {
        running: false,
        stopping: false,
        paused: false,
        empty: false,
        editing: false,
        asked: false,
    };

    #[test]
    fn a_written_message_is_sent_queued_or_steered() {
        let running = Situation {
            running: true,
            ..IDLE
        };
        assert_eq!(act(IDLE, Delivery::Steer), Act::Send);
        assert_eq!(act(running, Delivery::Steer), Act::Steer);
        assert_eq!(act(running, Delivery::Queue), Act::Queue);
        let asked = Situation {
            asked: true,
            ..running
        };
        assert_eq!(act(asked, Delivery::Queue), Act::Feedback);
    }

    #[test]
    fn with_nothing_written_it_stops_or_resumes() {
        let empty = Situation {
            empty: true,
            ..IDLE
        };
        let when = |change: fn(&mut Situation)| {
            let mut now = empty;
            change(&mut now);
            act(now, Delivery::Queue)
        };
        assert_eq!(act(empty, Delivery::Queue), Act::Send);
        assert_eq!(when(|now| now.running = true), Act::Stop);
        assert_eq!(when(|now| now.stopping = true), Act::Stop);
        assert_eq!(when(|now| now.paused = true), Act::Resume);
        let all = when(|now| {
            now.running = true;
            now.paused = true;
            now.asked = true;
        });
        assert_eq!(all, Act::Stop);
    }

    #[test]
    fn a_queued_message_being_changed_comes_first() {
        let editing = Situation {
            editing: true,
            empty: true,
            running: true,
            ..IDLE
        };
        assert_eq!(act(editing, Delivery::Steer), Act::Update);
    }

    #[test]
    fn the_tip_tells_both_ways() {
        assert_eq!(
            both_ways(Delivery::Steer, false, Some("Ctrl+Enter")),
            "Click to steer, Ctrl-click or Ctrl+Enter to queue"
        );
        assert_eq!(
            both_ways(Delivery::Queue, true, None),
            "Click to queue, Cmd-click to steer"
        );
    }

    #[test]
    fn the_pill_says_what_comes_next() {
        assert_eq!(answer_label(false, false, 0), "Next question");
        assert_eq!(answer_label(false, true, 0), "Submit answer");
        assert_eq!(answer_label(false, true, 1), "Submit answers");
        assert_eq!(answer_label(true, true, 1), "Submitting...");
    }
}
