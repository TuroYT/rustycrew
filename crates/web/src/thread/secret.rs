//! The card of a secret that the agent asks for. What is typed in it goes to a private file of the
//! machine, and never to the conversation. Styles: `styles/thread.css`.

use super::approval::Reply;
use super::chat::Chat;
use crate::ui::{Button, InlineButton, InlineTone, Kind, unique};
use leptos::prelude::*;
use rustycrew_i18n::{plural, t};
use rustycrew_proto::{RequestAnswer, RequestId, SecretText, in_order, visible};

/// What an agent wrote, with nothing hidden in it.
fn plain(text: &str) -> String {
    let parts = visible(text).into_iter();
    parts
        .map(|(text, unseen)| if unseen { text } else { in_order(&text) })
        .collect()
}

/// Lines of a pasted text that a field of one line would join, such as a private key.
fn lines(pasted: &str) -> Option<usize> {
    let count = pasted.trim().lines().count();
    (count > 1).then_some(count)
}

#[component]
pub fn SecretCard(id: RequestId, name: String, reason: String) -> impl IntoView {
    let chat = Chat::expect();
    let reply = Reply::to(chat, id);
    let busy = reply.busy;
    let typed = RwSignal::new(String::new());
    // A text of several lines, which the field cannot hold.
    let pasted = RwSignal::new(None::<String>);
    let shown = RwSignal::new(false);
    let is_empty = Memo::new(move |_| {
        pasted.with(Option::is_none) && typed.with(|typed| typed.trim().is_empty())
    });
    let send = move || {
        if is_empty.get_untracked() {
            return;
        }
        let value = pasted.get_untracked();
        let value = SecretText::new(value.unwrap_or_else(|| typed.get_untracked()));
        reply.send(RequestAnswer::Secret { value });
    };
    let on_paste = move |event: web_sys::ClipboardEvent| {
        let data = event.clipboard_data();
        let text = data.and_then(|data| data.get_data("text/plain").ok());
        if let Some(text) = text.filter(|text| lines(text).is_some()) {
            event.prevent_default();
            typed.set(String::new());
            pasted.set(Some(text));
        }
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.key() == "Enter" && !event.is_composing() {
            event.prevent_default();
            send();
        }
    };
    let field = format!("secret-{}", unique());
    let note = format!("{field}-note");
    let label = t!("Secret asked", "Secret demandé");
    let (for_field, for_note) = (field.clone(), note.clone());
    let whole = move || {
        pasted.with(|pasted| {
            let count = pasted.as_deref().and_then(lines)?;
            Some(plural!(
                count,
                ["{count} line pasted", "{count} lines pasted"],
                ["{count} ligne collée", "{count} lignes collées"]
            ))
        })
    };
    view! {
        <section class="approval" aria-label=label>
            <header><h2 class="cut">{label}</h2></header>
            <p class="approval-reason" dir="auto">{plain(&reason)}</p>
            <Show
                when=move || chat.can_act()
                fallback=|| view! {
                    <p class="approval-refused">{t!("This device is read-only. Answer from a device with full access.", "Cet appareil est en lecture seule. Répondez depuis un appareil avec un accès complet.")}</p>
                }
            >
                    <div class="approval-asked">
                        <div class="field">
                            <div class="secret-label">
                                <label for=for_field.clone() dir="auto">{plain(&name)}</label>
                                <Show when=move || pasted.with(Option::is_none)>
                                    <InlineButton
                                        tone=InlineTone::Muted
                                        attr:aria-label=move || if shown.get() { t!("Hide the secret", "Masquer le secret") } else { t!("Show the secret", "Afficher le secret") }
                                        on:click=move |_| shown.update(|shown| *shown = !*shown)
                                    >
                                        {move || if shown.get() { t!("Hide", "Masquer") } else { t!("Show", "Afficher") }}
                                    </InlineButton>
                                </Show>
                            </div>
                            {
                                let (field, note) = (for_field.clone(), for_note.clone());
                                move || match whole() {
                                    Some(whole) => view! {
                                        <p class="secret-pasted" role="status">
                                            {whole}
                                            <InlineButton
                                                tone=InlineTone::Muted
                                                on:click=move |_| pasted.set(None)
                                            >
                                                {t!("Remove", "Retirer")}
                                            </InlineButton>
                                        </p>
                                    }.into_any(),
                                    None => view! {
                                        <input
                                            id=field.clone() class="input"
                                            type=move || if shown.get() { "text" } else { "password" }
                                            autocomplete="off" autocapitalize="none" spellcheck="false"
                                            disabled=busy aria-describedby=note.clone()
                                            bind:value=typed on:paste=on_paste on:keydown=on_key
                                        />
                                    }.into_any(),
                                }
                            }
                            <p id=for_note.clone() class="note">
                                {t!("Kept for 24 hours in a private file on the machine, not in the conversation. The agent is told where the file is.", "Gardé 24 heures dans un fichier privé de la machine, pas dans la conversation. L’agent reçoit le chemin du fichier.")}
                            </p>
                        </div>
                    </div>
                    <footer>
                        <Button
                            kind=Kind::Primary class:tooth-answer=true busy disabled=is_empty
                            on:click=move |_| send()
                        >
                            {t!("Give secret", "Donner le secret")}
                        </Button>
                        <Button
                            kind=Kind::Ghost disabled=busy
                            on:click=move |_| reply.send(RequestAnswer::Deny { feedback: None })
                        >
                            {t!("Decline", "Refuser")}
                        </Button>
                    </footer>
            </Show>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_text_of_several_lines_is_kept_apart() {
        for one in ["", "\n", "hunter2", "hunter2\n", "\r\nhunter2\r\n"] {
            assert_eq!(lines(one), None, "{one:?}");
        }
        assert_eq!(lines("a\nb"), Some(2));
        assert_eq!(lines("a\r\n\r\nb\n"), Some(3));
    }

    #[test]
    fn a_name_cannot_hide_anything() {
        assert_eq!(plain("KEY\u{202e}x"), "KEYU+202Ex");
    }
}
