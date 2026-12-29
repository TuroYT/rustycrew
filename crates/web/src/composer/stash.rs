//! Messages put aside for later, in this browser. Styles: `styles/composer.css`.

use super::draft::Draft;
use super::files::progress;
use crate::app::use_app;
use crate::clock::Ago;
use crate::prefs::storage;
use crate::ui::{Glyph, Icon, IconButton, Kind, Size};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{Attachment, Millis, ReviewComment};
use serde::{Deserialize, Serialize};

const KEY: &str = "rustycrew.stash.v1";
const MOST: usize = 100;
const SNIPPET: usize = 120;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stashed {
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub comments: Vec<ReviewComment>,
    pub at: Millis,
}

impl Stashed {
    /// The first line with something on it.
    fn snippet(&self) -> String {
        let line = self.text.lines().map(str::trim).find(|l| !l.is_empty());
        match line {
            Some(line) => match line.char_indices().nth(SNIPPET) {
                Some((end, _)) => format!("{}…", &line[..end]),
                None => line.to_owned(),
            },
            None => t!("(empty)", "(vide)").to_owned(),
        }
    }

    fn extras(&self) -> Option<String> {
        let count = |n: usize, noun: &str| match n {
            0 => None,
            1 => Some(format!("1 {noun}")),
            n => Some(format!("{n} {noun}s")),
        };
        let parts = [
            count(self.attachments.len(), t!("file", "fichier")),
            count(self.comments.len(), t!("comment", "commentaire")),
        ];
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// Newest first. False when there is no room.
fn push(list: &mut Vec<Stashed>, stashed: Stashed) -> bool {
    let fits = list.len() < MOST;
    if fits {
        list.insert(0, stashed);
    }
    fits
}

/// Shared by every composer of the page.
fn list() -> ArcRwSignal<Vec<Stashed>> {
    thread_local! {
        static LIST: ArcRwSignal<Vec<Stashed>> =
            ArcRwSignal::new(storage::get_json(KEY).unwrap_or_default());
    }
    LIST.with(Clone::clone)
}

/// Reads what another window of the browser may have changed, changes it and saves it.
fn change(edit: impl FnOnce(&mut Vec<Stashed>)) -> bool {
    let mut now: Vec<Stashed> = storage::get_json(KEY).unwrap_or_default();
    edit(&mut now);
    let saved = storage::set(KEY, &now);
    if saved {
        list().set(now);
    }
    saved
}

/// The stash as a composer uses it.
#[derive(Clone, Copy)]
pub struct Stash {
    pub items: RwSignal<Vec<Stashed>>,
    pub open: RwSignal<bool>,
    /// Goes up with each message put aside, to start the pulse again.
    pulse: RwSignal<u32>,
}

impl Stash {
    pub fn new() -> Self {
        let items = RwSignal::from(list());
        let open = RwSignal::new(false);
        Effect::new(move |_| {
            if items.with(Vec::is_empty) && open.get_untracked() {
                open.set(false);
            }
        });
        Self {
            items,
            open,
            pulse: RwSignal::new(0),
        }
    }

    /// Puts a draft aside and empties it. Says why not.
    pub fn put(&self, draft: &Draft) -> Result<(), String> {
        if draft.editing.with_untracked(Option::is_some) {
            return Err(t!(
                "Update the queued message first, or cancel the change.",
                "Modifiez d’abord le message en file d’attente, ou annulez la modification."
            )
            .into());
        }
        let files = draft.files.with_untracked(|files| progress(files));
        if files.uploading > 0 {
            return Err(t!(
                "Wait for the files to upload before stashing this prompt.",
                "Attendez l’envoi des fichiers avant de mettre ce prompt en réserve."
            )
            .into());
        }
        if files.failed > 0 {
            return Err(t!(
                "Try the files that did not upload again, or remove them, before stashing.",
                "Réessayez les fichiers non envoyés, ou retirez-les, avant la mise en réserve."
            )
            .into());
        }
        let saved = draft.snapshot(crate::clock::now());
        let stashed = Stashed {
            text: saved.text,
            attachments: saved.attachments,
            comments: saved.comments,
            at: saved.saved_at,
        };
        let mut fits = true;
        let saved = change(|list| fits = push(list, stashed));
        if !fits {
            return Err(t!(
                format!("The stash holds {MOST} prompts. Restore or delete one to make room."),
                format!(
                    "La réserve contient {MOST} prompts. Restaurez-en ou supprimez-en un pour faire de la place."
                )
            ));
        }
        if !saved {
            return Err(t!(
                "The browser has no room left for it, so the prompt stays here.",
                "Le navigateur n’a plus de place, le prompt reste donc ici."
            )
            .into());
        }
        self.pulse.update(|pulse| *pulse += 1);
        draft.discard();
        Ok(())
    }

    /// Takes one out and puts it in a draft, after what is written there.
    pub fn take(&self, item: &Stashed, draft: &Draft) {
        self.remove(item);
        draft.restore(&item.text, item.attachments.clone(), item.comments.clone());
        self.open.set(false);
    }

    fn remove(&self, item: &Stashed) {
        change(|list| {
            if let Some(at) = list.iter().position(|one| one == item) {
                list.remove(at);
            }
        });
    }
}

/// The tab at the end of the shelf. Absent while nothing is put aside.
#[component]
pub fn StashTab(stash: Stash) -> impl IntoView {
    let count = Memo::new(move |_| stash.items.with(Vec::len));
    let class = move || match stash.pulse.get() {
        0 => "stash-tab shelf-banner",
        // Two names for one animation: changing from one to the other starts it again.
        n if n % 2 == 0 => "stash-tab shelf-banner stash-pulse-again",
        _ => "stash-tab shelf-banner stash-pulse",
    };
    view! {
        <Show when=move || count.with(|count| *count > 0)>
            <button
                type="button" class=class
                aria-label=move || t!(format!("Stashed prompts: {}. Open stash.", count.get()), format!("Prompts en réserve : {}. Ouvrir la réserve.", count.get()))
                aria-expanded=move || if stash.open.get() { "true" } else { "false" }
                on:pointerdown=|event| event.prevent_default()
                on:click=move |_| stash.open.update(|open| *open = !*open)
            >
                <Glyph icon=Icon::Bookmark/>
                <span>{t!("Stash", "Réserve")}</span>
                <span class="stash-count">{move || count.get()}</span>
            </button>
        </Show>
    }
}

/// The messages put aside, in the drawer over the composer.
#[component]
pub fn StashMenu(
    stash: Stash,
    on_take: Callback<Stashed>,
    /// Gives the focus back to the field.
    on_close: Callback<()>,
) -> impl IntoView {
    let app = use_app();
    let on_key = move |event: web_sys::KeyboardEvent| {
        match event.key().as_str() {
            "ArrowDown" => crate::ui::step_focus(".stash-row > button:first-child", 1),
            "ArrowUp" => crate::ui::step_focus(".stash-row > button:first-child", -1),
            "Escape" => {
                stash.open.set(false);
                on_close.run(());
            }
            _ => return,
        }
        event.prevent_default();
        event.stop_propagation();
    };
    set_timeout(
        || super::focus_first(".stash-row > button"),
        std::time::Duration::ZERO,
    );
    crate::phone::layer();
    let outside = window_event_listener(leptos::ev::pointerdown, move |event| {
        use wasm_bindgen::JsCast;
        let inside = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|target| matches!(target.closest(".stash-menu, .stash-tab"), Ok(Some(_))));
        if !inside {
            stash.open.set(false);
        }
    });
    on_cleanup(move || outside.remove());
    let rows = move || stash.items.get();
    view! {
        <div class="shelf-banner stash-menu" data-layer="stash" on:keydown=on_key>
            <div class="stash-head">
                <span>{t!("Stashed prompts", "Prompts en réserve")}</span>
                <IconButton
                    icon=Icon::X label={t!("Close stash", "Fermer la réserve")} kind=Kind::Ghost size=Size::Xs
                    on:click=move |_| {
                        stash.open.set(false);
                        on_close.run(());
                    }
                />
            </div>
            <ul aria-label={t!("Stashed prompts", "Prompts en réserve")}>
                <For each=rows key=|item| (item.at, item.text.clone()) let:item>
                    {
                        let snippet = item.snippet();
                        let taken = item.clone();
                        let gone = item.clone();
                        view! {
                            <li class="stash-row">
                                <button
                                    type="button" aria-label=t!(format!("Restore stashed prompt: {snippet}"), format!("Restaurer le prompt : {snippet}"))
                                    on:click=move |_| on_take.run(taken.clone())
                                >
                                    <span class="stash-text" dir="auto">{snippet.clone()}</span>
                                    {item.extras().map(|extras| view! {
                                        <span class="stash-extras"><Glyph icon=Icon::Paperclip/>{extras}</span>
                                    })}
                                    <small><Ago at=Signal::stored(item.at)/></small>
                                </button>
                                <IconButton
                                    icon=Icon::Trash2 label={t!("Delete stashed prompt", "Supprimer le prompt en réserve")} kind=Kind::GhostMuted size=Size::Xs
                                    on:click=move |_| {
                                        stash.remove(&gone);
                                        app.ui.toasts.info(t!("Stashed prompt deleted", "Prompt en réserve supprimé"));
                                    }
                                />
                            </li>
                        }
                    }
                </For>
            </ul>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stashed(text: &str) -> Stashed {
        Stashed {
            text: text.into(),
            ..Stashed::default()
        }
    }

    #[test]
    fn the_newest_comes_first_and_a_full_stash_takes_no_more() {
        let mut list = Vec::new();
        for n in 1..=MOST {
            assert!(push(&mut list, stashed(&n.to_string())));
        }
        assert!(!push(&mut list, stashed("one too many")));
        assert_eq!(list.len(), MOST);
        assert_eq!(list[0].text, MOST.to_string());
    }

    #[test]
    fn a_row_shows_the_first_line_that_says_something() {
        assert_eq!(stashed("\n  Fix é\nmore").snippet(), "Fix é");
        assert_eq!(stashed(" \n").snippet(), "(empty)");
        let long = "🦀".repeat(SNIPPET + 1);
        assert_eq!(
            stashed(&long).snippet(),
            format!("{}…", "🦀".repeat(SNIPPET))
        );
        let exact = "🦀".repeat(SNIPPET);
        assert_eq!(stashed(&exact).snippet(), exact);
    }

    #[test]
    fn what_goes_with_it_is_counted() {
        assert_eq!(stashed("a").extras(), None);
        let comment = ReviewComment {
            path: "a.rs".into(),
            start_line: 1,
            end_line: 1,
            excerpt: String::new(),
            text: String::new(),
        };
        let with = Stashed {
            comments: vec![comment.clone(), comment],
            ..stashed("a")
        };
        assert_eq!(with.extras().as_deref(), Some("2 comments"));
    }

    #[test]
    fn a_stash_of_another_version_keeps_its_text() {
        let old: Vec<Stashed> = serde_json::from_str("[{\"text\":\"a\",\"x\":1}]").unwrap();
        assert_eq!(old, [stashed("a")]);
    }
}
