//! The message field, shared by the thread and the start screen. Styles:
//! `styles/composer.css`.

use super::attachments::{Attachments, ReviewChips};
use super::blocker::{self, Blocker, Link, Notice};
use super::draft::{Draft, Pending, SendState};
use super::files;
use super::gate::{self, State};
use super::input::{self, Action, AppCommand, Press, Which};
use super::mentions::{self, Entry, Files, Pick, Suggest};
use super::meter::Meter;
use super::pickers::{Pickers, effective_model};
use super::recall::Recall;
use super::text::{self, Token, Trigger};
use super::upload::{self, Rules};
use crate::app::use_app;
use crate::ui::{Button, Glyph, Icon, IconButton, Kind};
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::{ContextUsage, ProjectId, RunConfig, ThreadId};
use wasm_bindgen::JsCast;

/// Fits the field to its text, up to the height the stylesheet allows.
fn autosize(field: &web_sys::HtmlTextAreaElement) {
    let element: &web_sys::HtmlElement = field.as_ref();
    let style = element.style();
    let _ = style.set_property("height", "auto");
    let _ = style.set_property("height", &format!("{}px", field.scroll_height()));
}

fn selection_of(field: &web_sys::HtmlTextAreaElement) -> (usize, usize) {
    let at = |value: Result<Option<u32>, _>| value.ok().flatten().unwrap_or(0) as usize;
    (at(field.selection_start()), at(field.selection_end()))
}

/// Puts the caret, given in bytes of `text`.
fn place_caret(field: &web_sys::HtmlTextAreaElement, text: &str, byte: usize) {
    let units = text::byte_to_utf16(text, byte) as u32;
    let _ = field.set_selection_range(units, units);
}

/// Replaces `start..end` (bytes) with `with`, the way typing would, so that the browser's
/// undo still works. Falls back to setting the value where the browser refuses.
fn replace(
    field: &web_sys::HtmlTextAreaElement,
    text: RwSignal<String>,
    start: usize,
    end: usize,
    with: &str,
) {
    let before = text.get_untracked();
    let expected = format!("{}{with}{}", &before[..start], &before[end..]);
    let _ = field.focus();
    let _ = field.set_selection_range(
        text::byte_to_utf16(&before, start) as u32,
        text::byte_to_utf16(&before, end) as u32,
    );
    let typed = document()
        .dyn_into::<web_sys::HtmlDocument>()
        .ok()
        .and_then(|document| {
            document
                .exec_command_with_show_ui_and_value("insertText", false, with)
                .ok()
        })
        .unwrap_or(false);
    if !(typed && field.value() == expected) {
        field.set_value(&expected);
        text.set(expected.clone());
        place_caret(field, &expected, start + with.len());
    }
}

fn files_of(list: Option<web_sys::FileList>) -> Vec<web_sys::File> {
    list.map(|list| (0..list.length()).filter_map(|at| list.item(at)).collect())
        .unwrap_or_default()
}

fn carries_files(event: &web_sys::DragEvent) -> bool {
    event.data_transfer().is_some_and(|transfer| {
        transfer
            .types()
            .iter()
            .any(|kind| kind.as_string().as_deref() == Some("Files"))
    })
}

/// How the message field is told what to do.
#[component]
pub fn Editor(
    draft: Draft,
    /// Where `@` looks for files. `None` before a project is chosen.
    #[prop(into)]
    project_id: Signal<Option<ProjectId>>,
    /// `None` on the start screen.
    thread_id: Option<ThreadId>,
    /// What the next turn will use.
    #[prop(into)]
    config: Signal<RunConfig>,
    #[prop(into)] on_config: Callback<RunConfig>,
    /// What stops a message from going, if anything.
    #[prop(into)]
    blocker: Signal<Option<Blocker>>,
    /// A turn is running.
    #[prop(into)]
    running: Signal<bool>,
    /// Earlier messages, oldest first, for the arrow keys. Read when a key is pressed.
    history: Callback<(), Vec<String>>,
    #[prop(into)] context: Signal<Option<ContextUsage>>,
    /// Sends the message. Answer through `Draft::succeed` or `Draft::fail`.
    on_submit: Callback<Pending>,
    #[prop(optional)] on_stop: Option<Callback<()>>,
    on_command: Callback<AppCommand>,
    /// The name of the button when nothing runs.
    send_label: &'static str,
    /// Sending again after a lost reply could do the work twice, as with a new thread that
    /// has no key to deduplicate it. Nothing is then sent again without being asked.
    #[prop(optional)]
    duplicates: bool,
) -> impl IntoView {
    let app = use_app();
    let handle = StoredValue::new_local(draft.clone());
    draft.mount();
    on_cleanup(move || handle.with_value(Draft::unmount));

    let text = RwSignal::from(draft.text.clone());
    let files = RwSignal::from(draft.files.clone());
    let comments = RwSignal::from(draft.comments.clone());
    let send_state = RwSignal::from(draft.send.clone());
    let field = NodeRef::<html::Textarea>::new();
    let picker = NodeRef::<html::Input>::new();
    let selection = RwSignal::new((0usize, 0usize));
    let focused = RwSignal::new(false);
    let dismissed = RwSignal::new(None::<usize>);
    let notes = RwSignal::new(Vec::<String>::new());
    let dropping = RwSignal::from(super::dropping());
    let inline_paste = StoredValue::new(false);
    let recall = StoredValue::new(Recall::default());
    let found = Files::new();
    let current = RwSignal::new(0usize);
    let menu_id = crate::ui::unique();

    Effect::new(move |ran: Option<()>| {
        text.track();
        files.track();
        comments.track();
        if ran.is_some() {
            handle.with_value(Draft::save_soon);
        }
    });

    // What the agent of the message accepts.
    let agent = Memo::new(move |_| app.shell.agent(&config.with(|config| config.agent.clone())));
    let can_steer = Memo::new(move |_| agent.get().is_some_and(|a| a.capabilities.steer));
    let images_ok = Memo::new(move |_| agent.get().is_some_and(|a| a.capabilities.images));
    let can_plan = Memo::new(move |_| agent.get().is_some_and(|a| a.capabilities.plan));
    let agent_name = Memo::new(move |_| {
        agent
            .get()
            .map_or_else(|| "the agent".to_owned(), |agent| agent.name)
    });
    let window = Signal::derive(move || {
        let agent = agent.get()?;
        let model = config.with(|config| config.model.clone());
        effective_model(&agent, model.as_deref())?.context_window
    });

    // Whether and why Send works.
    let connection = app.net.status;
    let link = Memo::new(move |_| connection.with(blocker::link));
    let link_note = Memo::new(move |_| connection.with(|status| link.get().explain(status)));
    let progress = Memo::new(move |_| files.with(|files| files::progress(files)));
    let over = Memo::new(move |_| text.with(|text| text::chars_over(text)));
    let empty = Memo::new(move |_| {
        text.with(|text| text.trim().is_empty())
            && files.with(|files| files.iter().all(|file| file.attachment().is_none()))
            && comments.with(Vec::is_empty)
    });
    let sending = Memo::new(move |_| send_state.with(|state| *state == SendState::Sending));
    let gate = Memo::new(move |_| {
        let progress = progress.get();
        let state = State {
            blocked: blocker.with(Option::is_some),
            sending: sending.get(),
            empty: empty.get(),
            over: over.get(),
            uploading: progress.uploading,
            failed: progress.failed,
            link: link.get(),
        };
        gate::gate(state, link_note.get())
    });
    let read_only = Memo::new(move |_| blocker.with(|b| *b == Some(Blocker::ReadOnly)));
    let in_thread = thread_id.is_some();
    let notice_thread = thread_id.clone();

    // Sending.
    let go = move |which: Which| {
        let typed = text.get_untracked();
        let alone = files.with_untracked(Vec::is_empty) && comments.with_untracked(Vec::is_empty);
        if let Some(command) = alone.then(|| AppCommand::parse(&typed)).flatten() {
            text.set(String::new());
            recall.update_value(Recall::reset);
            on_command.run(command);
            return;
        }
        if !gate.get_untracked().can_send {
            return;
        }
        let preferred = app.prefs.with_untracked(|prefs| prefs.follow_up);
        let delivery = input::delivery(
            which,
            running.get_untracked(),
            preferred,
            can_steer.get_untracked(),
            input::is_command(&typed),
        );
        let pending = handle.with_value(|draft| draft.begin(delivery, false, super::client_key));
        if let Some(pending) = pending {
            recall.update_value(Recall::reset);
            notes.set(Vec::new());
            on_submit.run(pending);
        }
    };
    // The reply of a message may have been lost: once the connection is back, send it
    // again by itself. The key is the same, so the server sends it only once.
    Effect::new(move |_| {
        send_state.track();
        if duplicates || link.get() != Link::Up {
            return;
        }
        let again = handle.with_value(|draft| {
            let pending = draft.auto_retry()?;
            draft.begin(pending.delivery, true, super::client_key)
        });
        if let Some(pending) = again {
            on_submit.run(pending);
        }
    });

    // Files.
    let add_files = move |picked: Vec<web_sys::File>| {
        if picked.is_empty() {
            return;
        }
        if read_only.get_untracked() {
            notes.set(vec![
                "This device is read-only, so it cannot attach files.".into(),
            ]);
            return;
        }
        let rules = Rules {
            images: images_ok.get_untracked(),
            agent: agent_name.get_untracked(),
        };
        let refused = handle.with_value(|draft| upload::add(draft, picked, &rules));
        notes.set(refused.iter().map(ToString::to_string).collect());
    };
    let retry = move |id: u64| handle.with_value(|draft| upload::retry(draft, id));
    let remove = move |id: u64| handle.with_value(|draft| upload::remove(draft, id));
    let forget_comment = move |at: usize| {
        comments.update(|list| {
            if at < list.len() {
                list.remove(at);
            }
        });
    };
    app.commands.on("composer.attach", move || {
        if let Some(input) = picker.get_untracked() {
            input.click();
        }
    });
    app.commands.on("composer.focus", move || {
        crate::ui::refocus(field.get_untracked().as_deref());
    });
    if let Some(stop) = on_stop {
        app.commands.on("thread.stop", move || stop.run(()));
    }

    // Anything dropped on the page is taken, which also keeps the browser from leaving the
    // page to open a file and losing the draft.
    let over_drop = window_event_listener(leptos::ev::dragover, move |event| {
        if carries_files(&event) {
            event.prevent_default();
            if let Some(transfer) = event.data_transfer() {
                transfer.set_drop_effect("copy");
            }
            dropping.set(true);
        }
    });
    let left_drop = window_event_listener(leptos::ev::dragleave, move |event| {
        if event.related_target().is_none() {
            dropping.set(false);
        }
    });
    let on_drop = window_event_listener(leptos::ev::drop, move |event| {
        if carries_files(&event) {
            event.prevent_default();
            dropping.set(false);
            add_files(files_of(event.data_transfer().and_then(|t| t.files())));
        }
    });
    on_cleanup(move || {
        over_drop.remove();
        left_drop.remove();
        on_drop.remove();
    });

    let on_paste = move |event: web_sys::ClipboardEvent| {
        let Some(data) = event.clipboard_data() else {
            return;
        };
        let inline = inline_paste.get_value();
        inline_paste.set_value(false);
        let pasted = data.get_data("text/plain").unwrap_or_default();
        if pasted.is_empty() {
            let picked = files_of(data.files());
            if !picked.is_empty() {
                event.prevent_default();
                add_files(picked);
            }
            return;
        }
        let current = text.with_untracked(|text| text.chars().count());
        if !text::paste_as_file(&pasted, current, inline) {
            return;
        }
        event.prevent_default();
        let taken: Vec<String> =
            files.with_untracked(|files| files.iter().map(|file| file.name.clone()).collect());
        let name = text::pasted_name(&taken);
        let reason = if pasted.len() >= text::LONG_PASTE_BYTES {
            format!(
                "The pasted text is over {} KB, so it was attached as {name}. {} pastes it as text.",
                text::LONG_PASTE_BYTES / 1024,
                paste_keys(app.commands.is_mac()),
            )
        } else {
            format!(
                "The pasted text would pass the limit of {} characters, so it was attached as {name}.",
                gate::group_digits(rustycrew_proto::MAX_MESSAGE_CHARS),
            )
        };
        if let Some(file) = upload::text_file(&name, &pasted) {
            add_files(vec![file]);
            notes.update(|notes| notes.insert(0, reason));
        }
    };

    // `@` and `/`.
    let raw = Memo::new(move |_| {
        if !focused.get() || read_only.get() {
            return None;
        }
        let (start, end) = selection.get();
        if start != end {
            return None;
        }
        text.with(|text| text::token_at(text, text::utf16_to_byte(text, start)))
    });
    Effect::new(move |_| {
        if raw.get().is_none() {
            dismissed.set(None);
        }
    });
    let active = Memo::new(move |_| {
        let dismissed = dismissed.get();
        raw.get().filter(|token| dismissed != Some(token.start))
    });
    let entries = Memo::new(move |_| {
        let Some(Token { trigger, query, .. }) = active.get() else {
            return Vec::<Entry>::new();
        };
        match trigger {
            Trigger::Slash => {
                mentions::slash_entries(&query, agent.get().as_ref(), in_thread, can_plan.get())
            }
            Trigger::At => found.found.with(|paths| {
                paths
                    .iter()
                    .map(|path| mentions::file_entry(path, &query))
                    .collect()
            }),
        }
    });
    let menu_open = Memo::new(move |_| match active.get() {
        None => false,
        Some(token) if token.trigger == Trigger::Slash => entries.with(|e| !e.is_empty()),
        Some(_) => project_id.with(Option::is_some),
    });
    Effect::new(move |_| {
        let at_token = active.get().filter(|token| token.trigger == Trigger::At);
        match (at_token, project_id.get_untracked()) {
            (Some(token), Some(project)) => {
                found.search(app, project, thread_id.clone(), token.query);
            }
            _ => found.clear(),
        }
    });
    Effect::new(move |_| {
        let enabled: Vec<bool> =
            entries.with(|e| e.iter().map(|entry| entry.off.is_none()).collect());
        current.set(mentions::first_enabled(&enabled));
    });
    let pick = move |at: usize| {
        let entry = entries.with_untracked(|entries| entries.get(at).cloned());
        let (Some(entry), Some(token), Some(area)) = (
            entry.filter(|entry| entry.off.is_none()),
            active.get_untracked(),
            field.get_untracked(),
        ) else {
            return;
        };
        let after = text.with_untracked(|text| text[token.end..].to_owned());
        match entry.pick {
            Pick::File(path) => {
                let with = text::insertion(&after, &text::mention(&path));
                replace(&area, text, token.start, token.end, &with);
            }
            Pick::Agent(name) => {
                let with = text::insertion(&after, &format!("/{name}"));
                replace(&area, text, token.start, token.end, &with);
            }
            Pick::App(command) => {
                replace(&area, text, token.start, token.end, "");
                on_command.run(command);
            }
        }
        selection.set(selection_of(&area));
        autosize(&area);
    };
    let menu_key = move |event: &web_sys::KeyboardEvent| -> bool {
        let enabled: Vec<bool> =
            entries.with_untracked(|e| e.iter().map(|x| x.off.is_none()).collect());
        let at = current.get_untracked();
        match event.key().as_str() {
            "ArrowDown" => current.set(mentions::step(at, &enabled, 1)),
            "ArrowUp" => current.set(mentions::step(at, &enabled, -1)),
            "Enter" | "Tab" if !event.is_composing() && !event.shift_key() => pick(at),
            "Escape" => dismissed.set(raw.get_untracked().map(|token| token.start)),
            _ => return false,
        }
        event.prevent_default();
        event.stop_propagation();
        true
    };

    // The keyboard of the field.
    let set_text = move |area: &web_sys::HtmlTextAreaElement, next: String| {
        area.set_value(&next);
        place_caret(area, &next, next.len());
        text.set(next);
        selection.set(selection_of(area));
    };
    let on_keydown = move |event: web_sys::KeyboardEvent| {
        if menu_open.get_untracked() && menu_key(&event) {
            return;
        }
        let press = Press::from_event(&event);
        let send_key = app.prefs.with_untracked(|prefs| prefs.send_key);
        if let Action::Send(which) = input::classify(&press, send_key, app.commands.is_mac()) {
            event.prevent_default();
            go(which);
            return;
        }
        let primary = if app.commands.is_mac() {
            press.meta
        } else {
            press.ctrl
        };
        if primary && press.shift && press.key.eq_ignore_ascii_case("v") {
            inline_paste.set_value(true);
        }
        let plain = !(press.ctrl || press.meta || press.alt || press.shift || press.composing);
        let Some(area) = field.get_untracked().filter(|_| plain) else {
            return;
        };
        let typed = text.get_untracked();
        let caret = text::utf16_to_byte(&typed, selection_of(&area).0);
        let moved = match press.key.as_str() {
            "ArrowUp" if typed.trim().is_empty() || text::on_first_line(&typed, caret) => {
                let earlier = history.run(());
                recall
                    .try_update_value(|recall| recall.older(&earlier, &typed))
                    .flatten()
            }
            "ArrowDown" if text::on_last_line(&typed, caret) => {
                let earlier = history.run(());
                recall
                    .try_update_value(|recall| recall.newer(&earlier, &typed))
                    .flatten()
            }
            _ => None,
        };
        if let Some(next) = moved {
            event.prevent_default();
            set_text(&area, next);
            autosize(&area);
        }
    };
    let on_input = move |event: web_sys::Event| {
        let area = event_target::<web_sys::HtmlTextAreaElement>(&event);
        text.set(area.value());
        selection.set(selection_of(&area));
        autosize(&area);
    };
    let sync = move || {
        if let Some(area) = field.get_untracked() {
            selection.set(selection_of(&area));
        }
    };
    // Text set from outside, by a recall or the draft being filled, needs a fresh size.
    Effect::new(move |_| {
        text.track();
        request_animation_frame(move || {
            if let Some(area) = field.get_untracked() {
                autosize(&area);
            }
        });
    });
    let resized = window_event_listener(leptos::ev::resize, move |_| {
        if let Some(area) = field.get_untracked() {
            autosize(&area);
        }
    });
    on_cleanup(move || resized.remove());

    let mention_here = move |_| {
        let Some(area) = field.get_untracked() else {
            return;
        };
        let typed = text.get_untracked();
        let caret = text::utf16_to_byte(&typed, selection_of(&area).0);
        let spaced = typed[..caret]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace());
        replace(&area, text, caret, caret, if spaced { " @" } else { "@" });
        selection.set(selection_of(&area));
    };

    // What is said about the keys and the state, under the field.
    let status = Memo::new(move |_| {
        let gate = gate.get();
        if let Some(why) = gate.why {
            return (why, true);
        }
        if let Some(note) = link_note.get() {
            return (note.to_owned(), false);
        }
        let (send_key, preferred) = app.prefs.with(|prefs| (prefs.send_key, prefs.follow_up));
        let hint = gate::hint(
            send_key,
            app.commands.is_mac(),
            running.get(),
            can_steer.get(),
            preferred,
        );
        (hint, false)
    });
    let placeholder = move || match blocker.get() {
        Some(Blocker::ReadOnly) => "This device can only read".to_owned(),
        Some(Blocker::Archived) => "Restore the thread to write in it".to_owned(),
        _ => format!("Write to {}", agent_name.get()),
    };
    let count = Memo::new(move |_| text.with(|text| gate::count_label(text.chars().count())));
    let send_text = move || {
        if !running.get() {
            return send_label;
        }
        let preferred = app.prefs.with(|prefs| prefs.follow_up);
        match (can_steer.get(), preferred) {
            (true, rustycrew_proto::rpc::Delivery::Steer) => "Send now",
            _ => "Queue",
        }
    };
    let send_tip = move || {
        let (hint, _) = status.get();
        let sending = sending.get();
        (!sending).then_some(hint)
    };
    let failure = move || match send_state.get() {
        SendState::Failed { message, unsure } => Some((message, unsure)),
        _ => None,
    };
    let status_id = format!("composer-status-{menu_id}");
    let alternative = Callback::new(move |id: rustycrew_proto::AgentId| {
        let found = app.shell.agent_untracked(&id);
        if let Some(found) = found {
            on_config.run(super::pickers::with_agent(&config.get_untracked(), &found));
        }
    });

    let is_over = move || over.get() > 0;
    let numbered_notes = move || notes.get().into_iter().enumerate().collect::<Vec<_>>();

    view! {
        <form class="composer lane" data-keys="composer" on:submit=|event| event.prevent_default()>
            {move || blocker.get().map(|blocker| {
                let notice_agents = app.shell.agents;
                let current = config.with(|config| config.agent.clone());
                view! {
                    <Notice
                        blocker agents=Signal::derive(move || notice_agents.get())
                        current thread_id=notice_thread.clone() on_use=alternative
                    />
                }
            })}
            {move || failure().map(|(message, unsure)| {
                let headline = if unsure && duplicates {
                    "The connection dropped before the server answered. The thread may have been started: look in the thread list before starting it again.".to_owned()
                } else if unsure {
                    "The connection dropped before the server answered, so the message may or may not have arrived. Sending it again is safe: it goes out once.".to_owned()
                } else {
                    format!("The message was not sent: {message} It is still here.")
                };
                view! {
                    <div class="composer-notice composer-notice-bad" role="alert">
                        <Glyph icon=Icon::TriangleAlert/>
                        <div class="composer-notice-text"><p>{headline}</p></div>
                        <div class="composer-notice-actions">
                            {unsure.then(|| view! {
                                <Button kind=Kind::Primary on:click=move |_| go(Which::Usual)>
                                    {if duplicates { "Start anyway" } else { "Send again" }}
                                </Button>
                            })}
                            <Button kind=Kind::Ghost on:click=move |_| handle.with_value(Draft::dismiss_failure)>
                                "Dismiss"
                            </Button>
                        </div>
                    </div>
                }
            })}
            <div class="composer-box" class:composer-dropping=move || dropping.get()>
                <For each=numbered_notes key=|(at, note)| (*at, note.clone()) let:item>
                    <p class="composer-note" role="status">
                        <Glyph icon=Icon::Info/>
                        <span>{item.1}</span>
                        <IconButton
                            icon=Icon::X label="Dismiss the note"
                            on:click=move |_| notes.update(|notes| {
                                if item.0 < notes.len() {
                                    notes.remove(item.0);
                                }
                            })
                        />
                    </p>
                </For>
                <ReviewChips comments on_remove=forget_comment/>
                <Attachments files on_retry=retry on_remove=remove/>
                {move || menu_open.get().then(|| view! {
                    <Suggest
                        label=if active.with(|t| t.as_ref().is_some_and(|t| t.trigger == Trigger::Slash)) { "Commands" } else { "Files" }
                        id=menu_id entries
                        empty=Signal::derive(move || match found.failed.get() {
                            Some(why) => format!("Files could not be searched: {why}"),
                            None => "No file matches".to_owned(),
                        })
                        loading=found.loading current on_pick=pick
                    />
                })}
                <textarea
                    class="composer-input" rows="1" dir="auto"
                    node_ref=field
                    role="combobox" aria-autocomplete="list" aria-haspopup="listbox"
                    aria-label="Message"
                    aria-expanded=move || if menu_open.get() { "true" } else { "false" }
                    aria-controls=format!("suggest-{menu_id}")
                    aria-activedescendant=move || menu_open.get().then(|| format!("suggest-{menu_id}-{}", current.get()))
                    aria-describedby=status_id.clone()
                    enterkeyhint=move || if app.prefs.with(|p| p.send_key) == crate::prefs::SendKey::Enter { "send" } else { "enter" }
                    placeholder=placeholder
                    prop:value=move || text.get()
                    readonly=move || sending.get()
                    disabled=move || read_only.get()
                    on:input=on_input
                    on:keydown=on_keydown
                    on:keyup=move |_| sync()
                    on:click=move |_| sync()
                    on:select=move |_| sync()
                    on:paste=on_paste
                    on:focus=move |_| {
                        focused.set(true);
                        sync();
                    }
                    on:blur=move |_| focused.set(false)
                ></textarea>
                <Show when=move || dropping.get()>
                    <div class="composer-drop" aria-hidden="true">"Drop files to attach them"</div>
                </Show>
                <div class="composer-bar">
                    <input
                        type="file" multiple hidden node_ref=picker
                        on:change=move |event| {
                            let input = event_target::<web_sys::HtmlInputElement>(&event);
                            add_files(files_of(input.files()));
                            input.set_value("");
                        }
                    />
                    <IconButton
                        icon=Icon::Paperclip label="Attach files" command="composer.attach"
                        disabled=Signal::derive(move || read_only.get())
                        on:click=move |_| { app.commands.run("composer.attach"); }
                    />
                    <IconButton
                        icon=Icon::AtSign label="Mention a file"
                        disabled=Signal::derive(move || read_only.get() || project_id.with(Option::is_none))
                        on:click=mention_here
                    />
                    <Pickers config on_change=on_config/>
                    <span class="composer-gap"></span>
                    {move || count.get().map(|label| view! {
                        <span class="composer-count" class:composer-count-over=is_over>{label}</span>
                    })}
                    <Meter usage=context fallback_window=window/>
                    <span class="composer-actions">
                        {on_stop.map(|stop| view! {
                            <Show when=move || running.get()>
                                <Button icon=Icon::Square on:click=move |_| stop.run(())>"Stop"</Button>
                            </Show>
                        })}
                        <Button
                            kind=Kind::Primary icon=Icon::ArrowUp
                            busy=sending
                            disabled=Signal::derive(move || !gate.with(|gate| gate.can_send))
                            attr:data-tip=send_tip
                            attr:aria-describedby=status_id.clone()
                            on:click=move |_| go(Which::Usual)
                        >{send_text}</Button>
                    </span>
                </div>
            </div>
            <p class="composer-status" class:composer-status-bad=move || status.get().1 id=status_id role="status">
                {move || status.get().0}
            </p>
        </form>
    }
}

fn paste_keys(mac: bool) -> &'static str {
    if mac { "Cmd+Shift+V" } else { "Ctrl+Shift+V" }
}
