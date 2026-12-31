//! Dictation in the composer: the button, what shows while it runs, and where the words go.

use super::desk::{After, Desk};
use super::input::Which;
use crate::dictation::{Phase, Sink, text};
use crate::router::{Route, Section};
use crate::ui::{Button, Icon, IconButton, Kind};
use gloo_timers::callback::Timeout;
use leptos::prelude::*;
use rustycrew_i18n::{common, t};
use std::cell::Cell;

/// While an input method composes, a word is not finished: nothing is inserted.
const COMPOSING_MS: u32 = 120;

/// The message before the first dictated words and after the last ones.
type Change = Option<(String, String)>;

/// The dictation of one composer. `Copy`, like the desk that holds it.
#[derive(Clone, Copy)]
pub struct Dictate {
    /// Tells the composers apart.
    pub owner: u64,
    change: StoredValue<Change>,
    /// Words that wait for an input method.
    waiting: StoredValue<Vec<String>>,
    /// How the message that waits for the last words was asked to be sent.
    pub send_as: StoredValue<(Which, After)>,
}

impl Dictate {
    pub fn new() -> Self {
        thread_local! {
            static LAST: Cell<u64> = const { Cell::new(0) };
        }
        Self {
            owner: LAST.with(|last| {
                last.set(last.get() + 1);
                last.get()
            }),
            change: StoredValue::new(None),
            waiting: StoredValue::new(Vec::new()),
            send_as: StoredValue::new((Which::Usual, After::Usual)),
        }
    }
}

/// Puts the waiting words at the caret.
fn insert(desk: Desk) {
    let field = desk.field;
    let Some(composing) = desk.dictate.waiting.try_with_value(|w| !w.is_empty()) else {
        return;
    };
    if !composing {
        return;
    }
    if field.is_composing() {
        Timeout::new(COMPOSING_MS, move || insert(desk)).forget();
        return;
    }
    let words = desk
        .dictate
        .waiting
        .try_update_value(std::mem::take)
        .unwrap_or_default();
    for words in words {
        let written = field.text.get_untracked();
        let mut at = field.selection.get_untracked().end.min(written.len());
        // The caret of a message that was replaced since may be in the middle of a letter.
        while !written.is_char_boundary(at) {
            at -= 1;
        }
        let piece = text::spaced(&written[..at], &words, &written[at..]);
        if piece.is_empty() {
            continue;
        }
        field.edit(at..at, &piece);
        let now = field.text.get_untracked();
        desk.dictate.change.update_value(|change| match change {
            Some((_, after)) => *after = now,
            None => *change = Some((written, now)),
        });
    }
}

/// Takes back what was dictated, unless the person has changed the message since.
fn discard(desk: Desk) {
    desk.dictate.waiting.update_value(Vec::clear);
    let change = desk.dictate.change.try_update_value(Option::take).flatten();
    if let Some((before, after)) = change
        && desk.field.text.get_untracked() == after
    {
        desk.field.set(before);
    }
}

/// Starts it, or stops it and keeps the words.
fn toggle(desk: Desk, sink: Sink) {
    let dictation = desk.app.dictation;
    if !desk.app.shell.full_access() {
        return;
    }
    if dictation.phase.get_untracked() != Phase::Off {
        if dictation.owner.get_untracked() == desk.dictate.owner {
            dictation.stop();
        }
        return;
    }
    desk.dictate.change.set_value(None);
    let has_key = desk.app.shell.dictation_key.get_untracked();
    dictation.start(desk.dictate.owner, has_key, sink);
}

/// The microphone of the bar under the message.
#[component]
pub fn MicButton(desk: Desk) -> impl IntoView {
    let app = desk.app;
    let owner = desk.dictate.owner;
    let on = Signal::derive(move || app.dictation.is_for(owner));
    on_cleanup(move || app.dictation.leave(owner));
    // Made here, so that they go when the composer does.
    let sink = Sink {
        written: Callback::new(move |words| {
            desk.dictate.waiting.update_value(|w| w.push(words));
            insert(desk);
        }),
        discarded: Callback::new(move |()| discard(desk)),
        send: Callback::new(move |()| {
            let (which, after) = desk.dictate.send_as.get_value();
            desk.submit(which, after);
        }),
    };
    app.commands
        .on("composer.dictate", move || toggle(desk, sink));
    let label = Signal::derive(move || {
        if on.get() {
            t!("Stop dictating", "Arrêter la dictée").to_owned()
        } else {
            t!("Dictate", "Dicter").to_owned()
        }
    });
    view! {
        <Show when=move || app.shell.full_access()>
            // Kept on a phone, where an empty message hides the rest of the bar.
            <span class="composer-mic">
                <IconButton
                    icon=Signal::derive(move || if on.get() { Icon::Square } else { Icon::Mic })
                    label command="composer.dictate" pressed=on
                    on:click=move |_| toggle(desk, sink)
                />
            </span>
        </Show>
    }
}

/// Above the bar: the level and the words while it listens, or why it did not work.
#[component]
pub fn Listening(desk: Desk) -> impl IntoView {
    let app = desk.app;
    let dictation = app.dictation;
    let owner = desk.dictate.owner;
    let on = Memo::new(move |_| dictation.is_for(owner));
    let problem = Memo::new(move |_| dictation.problem.get().filter(|p| p.owner == owner));
    let words = move || {
        let heard = dictation.heard.get();
        match dictation.phase.get() {
            Phase::Asking => t!("Waiting for the microphone", "En attente du micro").to_owned(),
            Phase::Finishing if heard.is_empty() => {
                t!("Writing the last words", "Écriture des derniers mots").to_owned()
            }
            _ if heard.is_empty() => t!("Listening", "À l’écoute").to_owned(),
            _ => heard,
        }
    };
    view! {
        <Show when=move || on.get()>
            <div class="dictation" on:mousedown=|event| event.prevent_default()>
                <span
                    class="dictation-level" aria-hidden="true"
                    style:--level=move || format!("{:.2}", dictation.level.get())
                >
                    <i></i><i></i><i></i><i></i><i></i>
                </span>
                <div class="dictation-words">
                    <p class="dictation-heard">
                        // Its end stays in sight.
                        <bdi>{words}</bdi>
                    </p>
                    {move || dictation.reason.get().map(|reason| view! {
                        <p class="dictation-note" role="status">
                            {reason} {t!(" The words come after each pause.", " Les mots arrivent après chaque pause.")}
                        </p>
                    })}
                </div>
                <span class="unseen" role="status">
                    {move || match dictation.phase.get() {
                        Phase::Listening => t!("Dictation is on. Escape cancels it.", "La dictée est en cours. Échap l’annule."),
                        Phase::Finishing => t!("Writing the last words.", "Écriture des derniers mots."),
                        Phase::Asking | Phase::Off => "",
                    }}
                </span>
                <Button kind=Kind::Ghost on:click=move |_| dictation.cancel()>{common::CANCEL.get()}</Button>
                <Button
                    kind=Kind::Secondary
                    disabled=Signal::derive(move || dictation.phase.get() != Phase::Listening)
                    on:click=move |_| dictation.stop()
                >
                    {t!("Done", "Terminer")}
                </Button>
            </div>
        </Show>
        {move || problem.get().map(|problem| view! {
            <div class="dictation dictation-problem">
                <p role="alert">{problem.words}</p>
                {problem.needs_key.then(|| view! {
                    <Button
                        kind=Kind::Secondary
                        on:click=move |_| app.router.go(Route::Settings(Section::General))
                    >
                        {t!("Add a key", "Ajouter une clé")}
                    </Button>
                })}
                <IconButton
                    icon=Icon::X label={t!("Dismiss", "Fermer")}
                    on:click=move |_| dictation.problem.set(None)
                />
            </div>
        })}
    }
}
