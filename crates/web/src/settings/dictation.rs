//! Settings: the key of OpenRouter and the models that write what is said.

use super::controls::{Block, Row, Server, TextRow, locked};
use super::index;
use crate::app::use_app;
use crate::ui::{Button, Kind, Select, SelectOption, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{DictationKeySave, DictationModelsList};
use rustycrew_proto::{
    DictationModel, DictationModels, DictationSettings, OPENROUTER_KEYS_PAGE, Settings,
};

/// The choices of a model: what OpenRouter listed, and the one that is set if it is not there.
fn choices(listed: &[DictationModel], chosen: &str, none: Option<&str>) -> Vec<(String, String)> {
    let mut choices: Vec<(String, String)> = none
        .map(|words| (String::new(), words.to_owned()))
        .into_iter()
        .chain(listed.iter().map(|m| (m.id.clone(), m.name.clone())))
        .collect();
    if !choices.iter().any(|(id, _)| id == chosen) {
        choices.push((chosen.to_owned(), chosen.to_owned()));
    }
    choices
}

/// Empty, or two or three letters.
fn language(text: &str) -> Result<String, String> {
    let code = text.trim().to_ascii_lowercase();
    let fits = matches!(code.len(), 0 | 2 | 3) && code.bytes().all(|b| b.is_ascii_lowercase());
    fits.then_some(code).ok_or_else(|| {
        t!(
            "Enter a code of two or three letters, such as fr, or nothing.",
            "Saisissez un code de deux ou trois lettres, comme fr, ou rien."
        )
        .into()
    })
}

#[component]
pub fn Dictation() -> impl IntoView {
    let listed = RwSignal::new(DictationModels::default());
    view! {
        <Block
            title={t!("Dictation", "Dictée")}
            description={t!("Speak a message instead of typing it. The sound goes from the machine of RustyCrew to OpenRouter, only while you dictate, and OpenRouter charges the owner of the key.", "Dictez un message au lieu de le taper. Le son part de la machine de RustyCrew vers OpenRouter, uniquement pendant que vous dictez, et OpenRouter facture le propriétaire de la clé.")}
        >
            <KeyRow/>
            <ModelsRow listed/>
            <ModelRow
                entry=&index::DICTATION_LIVE listed live=true
                get=|d| d.live.clone() set=|d, id| d.live = id
            />
            <ModelRow
                entry=&index::DICTATION_PIECES listed live=false
                get=|d| d.pieces.clone() set=|d, id| d.pieces = id
            />
            <TextRow
                words=&index::DICTATION_LANGUAGE
                binding=Server::new(
                    |s: &Settings| s.dictation.language.clone(),
                    |s: &mut Settings, v| s.dictation.language = v,
                )
                check=language mono=true placeholder={t!("auto", "auto")}
            />
        </Block>
    }
}

/// The key is typed here and never comes back: only whether there is one.
#[component]
fn KeyRow() -> impl IntoView {
    let app = use_app();
    let locked = locked();
    let typed = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    let set = app.shell.dictation_key;
    let save = move |key: String| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        problem.set(None);
        let reply = app.net.call(DictationKeySave { key });
        spawn_local(async move {
            let saved = reply.await;
            let _ = busy.try_set(false);
            match saved {
                Ok(()) => {
                    let _ = typed.try_set(String::new());
                }
                Err(error) => {
                    let _ = problem.try_set(Some(error.message));
                }
            }
        });
    };
    let submit = move || {
        let key = typed.get_untracked();
        if !key.trim().is_empty() {
            save(key);
        }
    };
    let note = move || {
        view! {
            {move || set.get().then(|| view! { <span role="status">{t!("A key is saved.", "Une clé est enregistrée.")}</span> })}
            {move || problem.get().map(|words| view! { <span role="alert">{words}</span> })}
            <a href=OPENROUTER_KEYS_PAGE target="_blank" rel="noreferrer noopener">
                {t!("Make a key on openrouter.ai", "Créer une clé sur openrouter.ai")}
            </a>
        }
    };
    view! {
        <Row words=&index::DICTATION_KEY note=note wide=true>
            <form
                class="dictation-key"
                on:submit=move |event| {
                    event.prevent_default();
                    submit();
                }
            >
                <input
                    type="password" class="input input-sm mono"
                    autocomplete="off" autocapitalize="none" spellcheck="false"
                    aria-label=index::DICTATION_KEY.title.get()
                    placeholder=move || if set.get() { t!("Paste a new key to replace it", "Collez une nouvelle clé pour la remplacer") } else { t!("Paste the key", "Collez la clé") }
                    disabled=move || locked.get()
                    prop:value=move || typed.get()
                    on:input=move |event| typed.set(event_target_value(&event))
                />
                <Button
                    size=Size::Sm kind=Kind::Secondary
                    disabled=Signal::derive(move || {
                        locked.get() || busy.get() || typed.with(|key| key.trim().is_empty())
                    })
                    on:click=move |_| submit()
                >
                    {t!("Save key", "Enregistrer la clé")}
                </Button>
                <Show when=move || set.get()>
                    <Button
                        size=Size::Sm kind=Kind::Ghost
                        disabled=Signal::derive(move || locked.get() || busy.get())
                        on:click=move |_| save(String::new())
                    >
                        {t!("Remove key", "Supprimer la clé")}
                    </Button>
                </Show>
            </form>
        </Row>
    }
}

/// The lists are read when asked for: nothing is sent to OpenRouter by opening this page.
#[component]
fn ModelsRow(listed: RwSignal<DictationModels>) -> impl IntoView {
    let app = use_app();
    let locked = locked();
    let busy = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    let read = move || {
        busy.set(true);
        problem.set(None);
        let reply = app.net.call(DictationModelsList {});
        spawn_local(async move {
            let answer = reply.await;
            let _ = busy.try_set(false);
            match answer {
                Ok(models) => {
                    let _ = listed.try_set(models);
                }
                Err(error) => {
                    let _ = problem.try_set(Some(error.message));
                }
            }
        });
    };
    let note = move || {
        view! {
            {move || problem.get().map(|words| view! { <span role="alert">{words}</span> })}
        }
    };
    view! {
        <Row words=&index::DICTATION_MODELS note=note>
            <Button
                size=Size::Sm kind=Kind::Secondary busy
                disabled=Signal::derive(move || locked.get() || !app.shell.dictation_key.get())
                on:click=move |_| read()
            >
                {t!("Get the list", "Obtenir la liste")}
            </Button>
        </Row>
    }
}

#[component]
fn ModelRow(
    entry: &'static index::Entry,
    listed: RwSignal<DictationModels>,
    /// Those that write while the person speaks.
    live: bool,
    get: fn(&DictationSettings) -> String,
    set: fn(&mut DictationSettings, String),
) -> impl IntoView {
    let app = use_app();
    let saver = super::save::use_saver();
    let status = RwSignal::new(super::save::Status::Idle);
    let locked = locked();
    let chosen = Memo::new(move |_| app.shell.settings.with(|s| get(&s.dictation)));
    let usual = get(&DictationSettings::default());
    let write = move |id: String| {
        saver.apply(status, move |settings: &mut Settings| {
            set(&mut settings.dictation, id.clone());
        });
    };
    let changed = {
        let usual = usual.clone();
        Signal::derive(move || chosen.get() != usual)
    };
    view! {
        <Row
            words=entry changed status
            on_reset=move |()| write(usual.clone())
        >
            {move || {
                let none = live.then_some(t!("None: write after each pause", "Aucun : écrire après chaque pause"));
                let choices = listed.with(|listed| {
                    let listed = if live { &listed.live } else { &listed.pieces };
                    choices(listed, &chosen.get(), none)
                });
                let options = choices
                    .into_iter()
                    .map(|(id, name)| SelectOption::new(id, name))
                    .collect::<Vec<_>>();
                view! {
                    <Select
                        options value=chosen on_change=write label=entry.title.get()
                        size=Size::Sm disabled=locked
                    />
                }
            }}
        </Row>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_that_is_set_is_always_a_choice() {
        let listed = [DictationModel {
            id: "a/b".into(),
            name: "B".into(),
        }];
        let ids = |choices: Vec<(String, String)>| -> Vec<String> {
            choices.into_iter().map(|(id, _)| id).collect()
        };
        assert_eq!(ids(choices(&[], "x/y", None)), ["x/y"]);
        assert_eq!(ids(choices(&listed, "a/b", None)), ["a/b"]);
        assert_eq!(ids(choices(&listed, "", Some("None"))), ["", "a/b"]);
        assert_eq!(ids(choices(&[], "x/y", Some("None"))), ["", "x/y"]);
    }

    #[test]
    fn a_language_is_a_short_code_or_nothing() {
        for (typed, code) in [("", Some("")), (" FR ", Some("fr")), ("yue", Some("yue"))] {
            assert_eq!(language(typed).ok().as_deref(), code);
        }
        for bad in ["f", "french", "f1", "é", "fr-CA"] {
            assert!(language(bad).is_err(), "{bad}");
        }
    }
}
