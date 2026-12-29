//! The dialog that opens a pull request, with a text drafted from the commits.

use super::plan::Term;
use super::{Repo, work};
use crate::panel::count;
use crate::panel::drafts::{self, Field};
use crate::ui::{Button, Dialog, Icon, Kind, Size, Switch};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{one, t};
use rustycrew_proto::ThreadId;
use rustycrew_proto::rpc::{PrDraft, PrText};

fn kept(id: &ThreadId) -> PrText {
    PrText {
        title: drafts::text(id, &Field::PrTitle),
        body: drafts::text(id, &Field::PrBody),
    }
}

fn keep(id: &ThreadId, text: PrText) {
    drafts::set_text(id, Field::PrTitle, text.title);
    drafts::set_text(id, Field::PrBody, text.body);
}

fn is_blank(text: &PrText) -> bool {
    text.title.trim().is_empty() && text.body.trim().is_empty()
}

#[component]
pub fn RequestDialog(repo: Repo) -> impl IntoView {
    let app = repo.app;
    let text = RwSignal::new(kept(&repo.thread()));
    let as_draft = RwSignal::new(false);
    let drafting = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    let write = move |new: PrText| {
        keep(&repo.thread(), new.clone());
        text.set(new);
    };
    let draft = move || {
        drafting.set(true);
        problem.set(None);
        let thread_id = repo.thread();
        let reply = app.net.call(PrDraft {
            thread_id: thread_id.clone(),
        });
        spawn_local(async move {
            let reply = reply.await;
            // The dialog may be closed: the text waits for the next time.
            drafting.try_set(false);
            match reply {
                Ok(new) => {
                    let before = kept(&thread_id);
                    keep(&thread_id, new.clone());
                    text.try_set(new);
                    if !is_blank(&before) {
                        let undo = move || {
                            keep(&thread_id, before.clone());
                            text.try_set(before.clone());
                        };
                        let toasts = app.ui.toasts;
                        toasts.with_action(
                            t!(
                                "Your text was replaced by the draft",
                                "Le brouillon a remplacé votre texte"
                            ),
                            t!("Undo", "Annuler"),
                            undo,
                        );
                    }
                }
                Err(error) => {
                    problem.try_set(Some(error.message));
                }
            }
        });
    };
    if text.with_untracked(is_blank) {
        draft();
    }
    let term = Memo::new(move |_| repo.read(|status| Term::of(status.host)));
    let term = move || {
        term.get()
            .unwrap_or(Term::of(rustycrew_proto::GitHost::GitHub))
    };
    let into = move || {
        repo.read(|status| {
            let from = status.branch.as_deref()?;
            let base = status.default_branch.as_deref()?;
            Some(t!(
                format!("From {from} into {base}. Commits are pushed first if needed."),
                format!("De {from} vers {base}. Les commits sont d’abord envoyés si besoin.")
            ))
        })
        .flatten()
    };
    let left_out = Memo::new(move |_| repo.read(|status| status.files.len()).unwrap_or(0));
    let unready =
        Signal::derive(move || drafting.get() || text.with(|text| text.title.trim().is_empty()));
    let open = move || {
        if unready.get_untracked() {
            return;
        }
        app.ui.close_overlay();
        let id = repo.thread();
        let written = text.get_untracked();
        let then = {
            let id = id.clone();
            move || keep(&id, PrText::default())
        };
        let as_draft = as_draft.get_untracked();
        work::open_request(app, &id, written, as_draft, untrack(term), then);
    };
    view! {
        <Dialog
            title=Signal::derive(move || t!(
                format!("Create {}", term().long),
                format!("Créer une {}", term().long)
            ))
            description=Signal::derive(into)
            on_close=move |()| app.ui.close_overlay()
            footer=Box::new(move || view! {
                <Button size=Size::Sm on:click=move |_| app.ui.close_overlay()>{t!("Cancel", "Annuler")}</Button>
                <Button kind=Kind::Primary size=Size::Sm disabled=unready on:click=move |_| open()>
                    {move || t!(format!("Create {}", term().short), format!("Créer la {}", term().short))}
                </Button>
            }.into_any())
        >
            <div
                class="request-form"
                on:keydown=move |event| {
                    if event.key() == "Enter" && (event.ctrl_key() || event.meta_key()) {
                        event.prevent_default();
                        open();
                    }
                }
            >
                <label>
                    {t!("Title", "Titre")}
                    <input
                        type="text" class="input" dir="auto" autocomplete="off" autofocus
                        placeholder=move || if drafting.get() { t!("Writing a title...", "Rédaction d’un titre…") } else { "" }
                        prop:value=move || text.with(|text| text.title.clone())
                        on:input=move |event| {
                            write(PrText { title: event_target_value(&event), ..text.get_untracked() });
                        }
                    />
                </label>
                <label>
                    {t!("Description", "Description")}
                    <textarea
                        class="input" rows="8" dir="auto"
                        placeholder=move || if drafting.get() {
                            t!("Writing a description...", "Rédaction d’une description…")
                        } else {
                            t!("In Markdown", "En Markdown")
                        }
                        prop:value=move || text.with(|text| text.body.clone())
                        on:input=move |event| {
                            write(PrText { body: event_target_value(&event), ..text.get_untracked() });
                        }
                    ></textarea>
                </label>
                <div class="request-tools">
                    <Switch label={t!("Open as draft", "Ouvrir en brouillon")} checked=as_draft on_change=move |on| as_draft.set(on)/>
                    <Button
                        kind=Kind::GhostMuted size=Size::Xs icon=Icon::RefreshCw busy=drafting
                        on:click=move |_| draft()
                    >{t!("Write again", "Rédiger à nouveau")}</Button>
                </div>
                {move || problem.get().map(|message| view! {
                    <p class="commit-error" role="alert">{message}</p>
                })}
                <Show when=move || { left_out.get() > 0 }>
                    <p class="note">
                        {move || {
                            let left = left_out.get();
                            let files = count(left, t!("changed file", "fichier modifié"), t!("changed files", "fichiers modifiés"));
                            t!(
                                format!("{files} not committed will not be part of it."),
                                if one(left) {
                                    format!("{files} non commité n’en fera pas partie.")
                                } else {
                                    format!("{files} non commités n’en feront pas partie.")
                                }
                            )
                        }}
                    </p>
                </Show>
            </div>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_kept_until_it_is_used() {
        let id = ThreadId::new("request");
        assert!(is_blank(&kept(&id)));
        let text = PrText {
            title: "é".into(),
            body: "\n".into(),
        };
        keep(&id, text.clone());
        assert_eq!(kept(&id), text);
        assert!(!is_blank(&text));
        keep(&id, PrText::default());
        assert!(is_blank(&kept(&id)));
    }
}
