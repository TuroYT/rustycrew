//! Keeps an API key that was pasted in a message out of the conversation: it says so as soon as
//! one is there, and asks before the message goes.

use super::banner::{Banner, Tone};
use super::keys;
use crate::app::App;
use crate::ui::{Button, Choice, Icon, Question, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{t, tf};
use rustycrew_proto::rpc::SecretKeep;
use rustycrew_proto::{RpcError, SecretText, ThreadId};
use std::collections::BTreeMap;

type Answers = BTreeMap<String, Vec<String>>;

#[derive(Clone, Copy)]
pub struct Guard {
    app: App,
    text: RwSignal<String>,
    /// `None` on the start screen.
    thread: StoredValue<Option<ThreadId>>,
    /// Those of the text that the user did not decide about.
    keys: Memo<Vec<String>>,
    /// Those the user wants in the message as they are.
    allowed: RwSignal<Vec<String>>,
    busy: RwSignal<bool>,
}

impl Guard {
    pub fn new(app: App, text: RwSignal<String>, thread: StoredValue<Option<ThreadId>>) -> Self {
        let allowed = RwSignal::new(Vec::new());
        let keys = Memo::new(move |_| {
            let mut keys = text.with(|text| keys::found(text));
            allowed.with(|allowed: &Vec<String>| keys.retain(|key| !allowed.contains(key)));
            keys
        });
        Self {
            app,
            text,
            thread,
            keys,
            allowed,
            busy: RwSignal::new(false),
        }
    }

    fn allow(&self) {
        let keys = self.keys.get_untracked();
        self.allowed.update(|allowed| allowed.extend(keys));
    }

    /// Whether the message has to wait for the user, who is then asked. `again` sends it.
    pub fn stops(&self, again: impl Fn() + Clone + Send + Sync + 'static) -> bool {
        if self.busy.get_untracked() {
            return true;
        }
        let count = self.keys.with_untracked(Vec::len);
        if count == 0 {
            return false;
        }
        let this = *self;
        let as_is = again.clone();
        ask(
            self.app,
            count,
            move || this.secure(Some(again.clone())),
            move || {
                this.allow();
                as_is();
            },
        );
        true
    }

    /// Puts each key in a file and its path in the message. Nothing is sent when that fails.
    fn secure(&self, then: Option<impl Fn() + 'static>) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        let this = *self;
        let thread = self.thread.get_value();
        let keys = longest_first(self.keys.get_untracked());
        spawn_local(async move {
            for key in keys {
                let kept = keep(this.app, thread.clone(), &key).await;
                let place = match kept {
                    Ok(place) => place,
                    Err(error) => {
                        not_kept(this.app, &error);
                        let _ = this.busy.try_set(false);
                        return;
                    }
                };
                // What was written meanwhile stays. `None` when the user went elsewhere.
                let replaced = this
                    .text
                    .try_update(|text| *text = text.replace(&key, &place));
                if replaced.is_none() {
                    return;
                }
            }
            this.busy.set(false);
            if let Some(then) = then {
                then();
            }
        });
    }
}

/// The same for answers to the questions of an agent, which stay in the conversation too.
/// `waiting` is true while the keys are put away.
pub fn answers(
    app: App,
    thread: ThreadId,
    given: Answers,
    waiting: RwSignal<bool>,
    send: impl Fn(Answers) + Clone + Send + Sync + 'static,
) {
    let all = given.values().flatten().map(String::as_str);
    let keys = keys::found(&all.collect::<Vec<_>>().join("\n"));
    if keys.is_empty() {
        send(given);
        return;
    }
    let (as_is, as_given, count) = (send.clone(), given.clone(), keys.len());
    let secure = move || {
        waiting.set(true);
        let (mut given, send) = (given.clone(), send.clone());
        let (thread, keys) = (thread.clone(), longest_first(keys.clone()));
        spawn_local(async move {
            for key in keys {
                match keep(app, Some(thread.clone()), &key).await {
                    Ok(place) => given
                        .values_mut()
                        .flatten()
                        .for_each(|text| *text = text.replace(&key, &place)),
                    Err(error) => {
                        not_kept(app, &error);
                        let _ = waiting.try_set(false);
                        return;
                    }
                }
            }
            if waiting.try_set(false).is_none() {
                send(given);
            }
        });
    };
    ask(app, count, secure, move || as_is(as_given.clone()));
}

/// One key can be a part of another.
fn longest_first(mut keys: Vec<String>) -> Vec<String> {
    keys.sort_by_key(|key| std::cmp::Reverse(key.len()));
    keys
}

async fn keep(app: App, thread_id: Option<ThreadId>, key: &str) -> Result<String, RpcError> {
    let value = SecretText::new(key);
    let path = app.net.call(SecretKeep { thread_id, value }).await?;
    Ok(in_its_place(&path))
}

/// What the message says instead of the key. The agent reads it too.
pub(super) fn in_its_place(path: &str) -> String {
    tf!(
        "(secret kept in the file {path} for 24 hours: read it there, never print it)",
        "(secret gardé 24 heures dans le fichier {path} : lis-le là, ne l’affiche jamais)"
    )
}

fn not_kept(app: App, error: &RpcError) {
    app.ui.toasts.error(tf!(
        "The key could not be secured, so nothing was sent: {}",
        "La clé n’a pas pu être mise à l’abri, donc rien n’a été envoyé : {}",
        error.message
    ));
}

fn title(count: usize) -> &'static str {
    if count == 1 {
        t!(
            "There is a key in your message",
            "Il y a une clé dans votre message"
        )
    } else {
        t!(
            "There are keys in your message",
            "Il y a des clés dans votre message"
        )
    }
}

fn ask(
    app: App,
    count: usize,
    secure: impl Fn() + Send + Sync + 'static,
    as_is: impl Fn() + Send + Sync + 'static,
) {
    app.ui.ask(
        Question::new(
            title(count),
            t!("Sent as it is, it stays in the conversation, for the agent, its provider and all your devices. Secured, it goes to a private file on the machine for 24 hours, and the message gives the agent the path of that file.", "Envoyée telle quelle, elle reste dans la conversation, pour l’agent, son fournisseur et tous vos appareils. Mise à l’abri, elle va pour 24 heures dans un fichier privé de la machine, et le message donne à l’agent le chemin de ce fichier."),
        ),
        vec![
            Choice::secondary(t!("Send as is", "Envoyer telle quelle"), as_is),
            Choice::primary(t!("Secure and send", "Mettre à l’abri et envoyer"), secure),
        ],
    );
}

/// On the shelf while the message has a key nobody decided about.
#[component]
pub fn KeyBanner(guard: Guard) -> impl IntoView {
    let count = Memo::new(move |_| guard.keys.with(Vec::len));
    view! {
        <Show when=move || { count.get() > 0 }>
            <Banner
                tone=Tone::Warning icon=Some(Icon::ShieldAlert)
                title=Signal::derive(move || title(count.get()).to_owned())
                about={t!("Once sent, it stays in the conversation.", "Une fois envoyée, elle reste dans la conversation.")}
                actions=move || view! {
                    <Button size=Size::Xs busy=guard.busy on:click=move |_| guard.secure(None::<fn()>)>
                        {t!("Secure it", "Mettre à l’abri")}
                    </Button>
                }
                dismiss=(t!("Keep as is", "Garder telle quelle"), Callback::new(move |()| guard.allow()))
            />
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_that_holds_another_goes_first() {
        let keys = ["ab", "abcd", "abc"].map(str::to_owned).to_vec();
        assert_eq!(longest_first(keys), ["abcd", "abc", "ab"]);
    }
}
