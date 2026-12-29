//! What is dropped, pasted or picked on its way into the message.

use super::draft::{Draft, Given};
use super::field::Field;
use super::gate::group_digits;
use super::text;
use super::upload::{self, Rules};
use crate::app::use_app;
use crate::net::Net;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{AgentInfo, MAX_MESSAGE_CHARS};
use wasm_bindgen::JsCast;

/// Ctrl+Shift+V announces the paste that follows it at once.
const INLINE_FOR_MS: i64 = 1000;

pub fn files_of(list: Option<web_sys::FileList>) -> Vec<web_sys::File> {
    list.map(|list| (0..list.length()).filter_map(|at| list.item(at)).collect())
        .unwrap_or_default()
}

fn carries_files(event: &web_sys::DragEvent) -> bool {
    event.data_transfer().is_some_and(|transfer| {
        transfer
            .types()
            .iter()
            // not translated
            .any(|kind| kind.as_string().as_deref() == Some("Files"))
    })
}

fn paste_keys(mac: bool) -> &'static str {
    if mac { "Cmd+Shift+V" } else { "Ctrl+Shift+V" }
}

#[derive(Clone, Copy)]
pub struct Intake {
    net: Net,
    draft: StoredValue<Draft, LocalStorage>,
    field: Field,
    agent: Memo<Option<AgentInfo>>,
    read_only: Signal<bool>,
    /// The field holds an answer: text only.
    answering: Signal<bool>,
    /// Why something was not taken as it came.
    pub notes: RwSignal<Vec<String>>,
    inline_until: StoredValue<i64>,
    shrink: Signal<bool>,
    mac: bool,
}

impl Intake {
    pub fn new(
        draft: StoredValue<Draft, LocalStorage>,
        field: Field,
        agent: Memo<Option<AgentInfo>>,
        read_only: Signal<bool>,
        answering: Signal<bool>,
    ) -> Self {
        let app = use_app();
        let this = Self {
            net: app.net,
            draft,
            field,
            agent,
            read_only,
            answering,
            notes: RwSignal::new(Vec::new()),
            inline_until: StoredValue::new(0),
            shrink: Signal::derive(move || app.prefs.with(|prefs| prefs.resize_images)),
            mac: app.commands.is_mac(),
        };
        this.listen();
        Effect::new(move || {
            let given = this.draft.with_value(Draft::take_given);
            given.into_iter().for_each(|given| this.receive(given));
        });
        this
    }

    pub fn add(&self, picked: Vec<web_sys::File>) {
        if picked.is_empty() {
            return;
        }
        if self.read_only.get_untracked() {
            let note = t!(
                "This device is read-only, so it cannot attach files.",
                "Cet appareil est en lecture seule : il ne peut pas joindre de fichiers."
            );
            self.notes.set(vec![note.into()]);
            return;
        }
        if self.answering.get_untracked() {
            let note = t!(
                "Answer the question first, then attach files to a message.",
                "Répondez d’abord à la question, puis joignez des fichiers à un message."
            );
            self.notes.set(vec![note.into()]);
            return;
        }
        self.notes.set(self.upload(picked));
    }

    /// Starts to send files. Returns why some were refused.
    fn upload(&self, picked: Vec<web_sys::File>) -> Vec<String> {
        let rules = self.agent.with_untracked(|agent| Rules {
            images: agent
                .as_ref()
                .is_some_and(|agent| agent.capabilities.images),
            agent: agent.as_ref().map_or_else(
                || t!("The agent", "L’agent").to_owned(),
                |agent| agent.name.clone(),
            ),
            shrink: self.shrink.get_untracked(),
        });
        let refused = self
            .draft
            .with_value(|draft| upload::add(self.net, draft, picked, &rules));
        refused.iter().map(ToString::to_string).collect()
    }

    /// Adds what came from outside the page to the message, also while the field holds an
    /// answer: the message waits behind it.
    fn receive(&self, given: Given) {
        let Given { text, mut files } = given;
        let mut notes = Vec::new();
        if !text.trim().is_empty() {
            let draft = self.draft.get_value();
            let written = draft.text.with_untracked(|text| text.chars().count());
            let long = text::paste_as_file(&text, written, false);
            match long.then(|| self.text_file(&text)).flatten() {
                Some((file, name)) => {
                    notes.push(t!(
                        format!("The shared text is long, so it was attached as {name}."),
                        format!("Le texte partagé est long : il a été joint sous le nom {name}.")
                    ));
                    files.insert(0, file);
                }
                None => draft.restore(&text, Vec::new(), Vec::new()),
            }
        }
        notes.extend(self.upload(files));
        self.notes.set(notes);
    }

    /// Remembers that the paste about to come is to stay text.
    pub fn on_key(&self, event: &web_sys::KeyboardEvent) {
        let primary = if self.mac {
            event.meta_key()
        } else {
            event.ctrl_key()
        };
        if primary && event.shift_key() && event.key().eq_ignore_ascii_case("v") {
            self.inline_until
                .set_value(crate::clock::now() + INLINE_FOR_MS);
        }
    }

    pub fn paste(&self, event: &web_sys::ClipboardEvent) {
        let Some(data) = event.clipboard_data() else {
            return;
        };
        event.prevent_default();
        let inline = crate::clock::now() < self.inline_until.get_value();
        self.inline_until.set_value(0);
        let pasted = data.get_data("text/plain").unwrap_or_default();
        if pasted.is_empty() {
            self.add(files_of(data.files()));
            return;
        }
        let current = self.field.text.with_untracked(|text| text.chars().count());
        let as_file = !self.answering.get_untracked()
            && !self.read_only.get_untracked()
            && text::paste_as_file(&pasted, current, inline);
        match as_file.then(|| self.attach_text(&pasted)) {
            Some(true) => {}
            _ => self.field.paste(&pasted),
        }
    }

    /// A text as a file, with a name that no other file has.
    fn text_file(&self, text: &str) -> Option<(web_sys::File, String)> {
        let taken: Vec<String> = self.draft.with_value(|draft| {
            draft
                .files
                .with_untracked(|files| files.iter().map(|file| file.name.clone()).collect())
        });
        let name = text::pasted_name(&taken);
        Some((upload::text_file(&name, text)?, name))
    }

    /// Attaches a long text as a file, and says so. False when the browser cannot make one.
    fn attach_text(&self, pasted: &str) -> bool {
        let Some((file, name)) = self.text_file(pasted) else {
            return false;
        };
        let reason = if pasted.len() >= text::LONG_PASTE_BYTES {
            t!(
                format!(
                    "The pasted text is over {} KB, so it was attached as {name}. {} pastes it as text.",
                    text::LONG_PASTE_BYTES / 1024,
                    paste_keys(self.mac),
                ),
                format!(
                    "Le texte collé dépasse {} Ko : il a été joint sous le nom {name}. {} le colle en texte.",
                    text::LONG_PASTE_BYTES / 1024,
                    paste_keys(self.mac),
                )
            )
        } else {
            t!(
                format!(
                    "The pasted text would pass the limit of {} characters, so it was attached as {name}.",
                    group_digits(MAX_MESSAGE_CHARS),
                ),
                format!(
                    "Avec le texte collé, le message dépasserait {} caractères : il a été joint sous le nom {name}.",
                    group_digits(MAX_MESSAGE_CHARS),
                )
            )
        };
        self.add(vec![file]);
        self.notes.update(|notes| notes.insert(0, reason));
        true
    }

    fn listen(&self) {
        let this = *self;
        let dropping = RwSignal::from(super::dropping());
        // Anything dropped on the page is taken, which also keeps the browser from leaving
        // the page to open a file and losing the draft.
        let over = window_event_listener(leptos::ev::dragover, move |event| {
            if carries_files(&event) {
                event.prevent_default();
                if let Some(transfer) = event.data_transfer() {
                    transfer.set_drop_effect("copy");
                }
                if !dropping.get_untracked() {
                    dropping.set(true);
                }
            }
        });
        let left = window_event_listener(leptos::ev::dragleave, move |event| {
            if event.related_target().is_none() {
                dropping.set(false);
            }
        });
        let dropped = window_event_listener(leptos::ev::drop, move |event| {
            if carries_files(&event) {
                event.prevent_default();
                dropping.set(false);
                this.add(files_of(event.data_transfer().and_then(|t| t.files())));
            }
        });
        let pasted = window_event_listener(leptos::ev::paste, move |event| {
            if !event.default_prevented() && takes_stray_paste(&event) {
                let end = this.field.text.with_untracked(String::len);
                this.field.selection.set(end..end);
                this.field.focus();
                this.paste(&event);
            }
        });
        let keys = window_event_listener(leptos::ev::keydown, move |event| this.on_key(&event));
        on_cleanup(move || {
            dropping.set(false);
            over.remove();
            left.remove();
            dropped.remove();
            pasted.remove();
            keys.remove();
        });
    }
}

/// A paste with nowhere to go, after a press on the conversation for instance.
fn takes_stray_paste(event: &web_sys::ClipboardEvent) -> bool {
    let place = crate::commands::focus();
    let covered = matches!(
        document().query_selector("[data-layer], dialog[open]"),
        Ok(Some(_))
    );
    let in_terminal = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
        .is_some_and(|target| matches!(target.closest("[data-keys=terminal]"), Ok(Some(_))));
    place.is_on_page() && !covered && !in_terminal && !crate::layout::is_covered()
}
