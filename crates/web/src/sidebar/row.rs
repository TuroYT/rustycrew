//! A thread in the list: two lines, or one on the shelves and in folders.

use super::details::{ThreadDetails, running_terminals};
use super::drag::{Handle, select_range, zone_name};
use super::icon::ProjectIcon;
use super::rename::RenameField;
use super::snooze;
use super::status::{PrBadge, StatusLabel, ThreadMark};
use super::undo::Done;
use crate::app::{App, use_app};
use crate::composer::draft::Draft;
use crate::router::Route;
use crate::state::sidebar::{Label, Place, recedes};
use crate::thread_actions as actions;
use crate::ui::{AgentLogo, Align, Glyph, HoverCard, Icon, Kbd, MenuButton, Renaming, Side};
use leptos::prelude::*;
use rustycrew_i18n::{one, t};
use rustycrew_proto::rpc::ThreadPatch;
use rustycrew_proto::{Thread, ThreadId, ThreadStatus};

/// What every part of a row reads. `Copy`.
#[derive(Clone, Copy)]
struct Row {
    app: App,
    id: StoredValue<ThreadId>,
    thread: RwSignal<Thread>,
    place: Place,
    current: Memo<bool>,
    renaming: Memo<bool>,
    /// Something is written in the thread and was not sent.
    unsent: Memo<bool>,
}

impl Row {
    fn new(app: App, id: ThreadId, place: Place) -> Option<Self> {
        let thread = app
            .shell
            .threads
            .with_untracked(|threads| threads.get(&id).cloned())?;
        let id = StoredValue::new(id);
        let current = Memo::new(move |_| {
            app.router
                .thread()
                .is_some_and(|open| id.with_value(|id| *id == open))
        });
        let renaming = Memo::new(move |_| {
            app.ui
                .renaming
                .with(|r| matches!(r, Some(Renaming::Thread(t)) if id.with_value(|id| id == t)))
        });
        let draft = id.with_value(|id| Draft::of_thread(id.as_str()));
        let (text, files, comments) = (draft.text, draft.files, draft.comments);
        let unsent = Memo::new(move |_| {
            let written = text.with(|text| !text.trim().is_empty())
                || files.with(|files| !files.is_empty())
                || comments.with(|comments| !comments.is_empty());
            written && !current.get()
        });
        Some(Self {
            app,
            id,
            thread: thread.into(),
            place,
            current,
            renaming,
            unsent,
        })
    }

    fn read<T: PartialEq + Send + Sync + 'static>(self, read: fn(&Thread) -> T) -> Memo<T> {
        Memo::new(move |_| self.thread.with(read))
    }

    fn open(self) {
        self.app.router.go(Route::Thread(self.id.get_value()));
    }

    fn run(self, run: fn(App, &[ThreadId])) {
        self.id
            .with_value(|id| run(self.app, std::slice::from_ref(id)));
    }

    fn click(self, event: &web_sys::MouseEvent) {
        let state = self.app.sidebar;
        let id = self.id.get_value();
        if event.shift_key() {
            event.prevent_default();
            select_range(self.app, &id);
        } else if event.ctrl_key() || event.meta_key() {
            event.prevent_default();
            state.anchor.set(Some(id.clone()));
            state.selected.update(|selected| {
                if !selected.remove(&id) {
                    selected.insert(id);
                }
            });
        } else {
            state.anchor.set(Some(id));
            state.clear_selection();
        }
    }

    fn context_menu(self, event: &web_sys::MouseEvent) {
        let id = self.id.get_value();
        let selected = self.app.sidebar.selected.get_untracked();
        let entries = if selected.len() > 1 && selected.contains(&id) {
            let ids: Vec<ThreadId> = selected.into_iter().collect();
            actions::selection_menu(self.app, &ids)
        } else {
            self.app.sidebar.clear_selection();
            actions::row_menu(self.app, &self.thread.get_untracked())
        };
        self.app.ui.context_menu(event, entries);
    }
}

/// `in_folder` leaves out what the folder above already says.
#[component]
pub fn ThreadRow(id: ThreadId, place: Place, #[prop(optional)] in_folder: bool) -> impl IntoView {
    let app = use_app();
    let row = Row::new(app, id, place)?;
    let is_card = !in_folder && !matches!(place, Place::Settled | Place::Snoozed);
    let handle = Handle::new(app);
    let title = row.read(|t| t.title.clone());
    let label = row.read(Label::of);
    let waits = Memo::new(move |_| label.get().is_some_and(Label::needs_user));
    let recedes = row.read(recedes);
    // A thread without a project has no colour.
    let tone = Memo::new(move |_| {
        let project = row.thread.with(|thread| thread.project_id.clone());
        (!app.shell.is_scratch(&project)).then(|| crate::tone::of_project(&project))
    });
    let selected = Memo::new(move |_| {
        app.sidebar
            .selected
            .with(|ids| row.id.with_value(|id| ids.contains(id)))
    });
    let dragged = Memo::new(move |_| {
        app.sidebar.drag.with(|drag| {
            let mine = drag
                .as_ref()
                .filter(|d| row.id.with_value(|id| *id == d.id));
            mine.map(|drag| drag.by)
        })
    });
    let lands_above = Memo::new(move |_| {
        app.sidebar.drag.with(|drag| {
            drag.as_ref()
                .is_some_and(|d| row.id.with_value(|id| d.above() == Some(id)))
        })
    });
    let name = move || {
        let state = label
            .get()
            .map(|label| format!(", {}", label.text()))
            .unwrap_or_default();
        let draft = if row.unsent.get() {
            t!(", unsent draft", ", brouillon non envoyé")
        } else {
            ""
        };
        // Only the icon of the project is on such a row, or nothing for one in a folder.
        let project = row.thread.with(|thread| thread.project_id.clone());
        let place = (!in_folder && !app.shell.is_scratch(&project))
            .then(|| app.shell.project(&project))
            .flatten()
            .map(|project| format!(", {}", project.name))
            .unwrap_or_default();
        format!("{}{place}{state}{draft}", title.get())
    };
    let steps_back = move || {
        let looked_at = row.current.get() || selected.get() || row.unsent.get();
        recedes.get() && !waits.get() && !looked_at
    };
    let details = move || view! { <ThreadDetails thread=row.thread/> };
    let body = if is_card {
        view! { <Card row/> }.into_any()
    } else {
        view! { <Line row in_folder/> }.into_any()
    };
    Some(view! {
        <li
            class="thread" class:tooth-list=row.current class:card=is_card class:slim=!is_card class:in-folder=in_folder
            class:parked=matches!(place, Place::Settled | Place::Snoozed)
            class:current=row.current class:selected=selected class:receding=steps_back
            class:dragged=move || dragged.get().is_some() class:lands-above=lands_above
            data-tone=tone
            data-row-id=move || row.id.get_value().into_string()
            style:translate=move || dragged.get().map(|by| format!("0 {by}px"))
            on:pointerdown=move |event| handle.press(&event)
            on:pointermove=move |event| row.id.with_value(|id| handle.travel(&event, id, place))
            on:pointerup=move |_| handle.release(true)
            on:pointercancel=move |_| handle.release(false)
            on:contextmenu=move |event| row.context_menu(&event)
        >
            <HoverCard content=details side=Side::Beside align=Align::Start>
                <div class="thread-box">
                    <a
                        class="thread-link" draggable="false"
                        href=move || app.router.href(Route::Thread(row.id.get_value()))
                        data-row="" data-thread=row.id.get_value().into_string()
                        data-place=zone_name(place)
                        aria-label=name aria-current=move || row.current.get().then_some("page")
                        on:click=move |event| row.click(&event)
                        on:dblclick=move |_| {
                            if untrack(|| app.shell.full_access()) {
                                app.ui.renaming.set(Some(Renaming::Thread(row.id.get_value())));
                            }
                        }
                        on:keydown=move |event| if event.key() == " " {
                            event.prevent_default();
                            row.open();
                        }
                    ></a>
                    {body}
                </div>
            </HoverCard>
        </li>
    })
}

#[component]
fn Card(row: Row) -> impl IntoView {
    let app = row.app;
    let project = row.read(|t| t.project_id.clone());
    let project_name = Memo::new(move |_| {
        let project = project.with(|id| app.shell.project(id));
        project.map(|p| p.name).unwrap_or_default()
    });
    let in_project = move || {
        let id = project.get();
        (!app.shell.is_scratch(&id)).then_some(id)
    };
    let subagents = row.read(|t| t.subagent_count);
    let pr = row.read(|t| t.pull_request.clone());
    let terminals = running_terminals(row.thread.into());
    view! {
        <div class="card-body">
            <ThreadMark thread=row.thread/>
            <Title row/>
            <span class="row-note">
                <UnsentMark row/>
                {move || in_project().map(|_| view! {
                    <span class="truncate" dir="auto">{project_name}</span>
                })}
                <PinMark row/>
                <TerminalCount count=terminals/>
                <Show when=move || subagents.get() != 0>
                    <span
                        class="count tabular" role="img"
                        aria-label=move || subagent_count(subagents.get())
                        data-tip=move || subagent_count(subagents.get())
                    >
                        <Glyph icon=Icon::Bot/>{subagents}
                    </span>
                </Show>
                <Pull row pr/>
            </span>
            <Corner row in_card=true/>
            <AgentMark row/>
        </div>
    }
}

/// `1 subagent`, `3 subagents`.
fn subagent_count(count: u32) -> String {
    let noun = if one(count) {
        t!("subagent", "sous-agent")
    } else {
        t!("subagents", "sous-agents")
    };
    format!("{count} {noun}")
}

/// `1 running terminal`, `3 running terminals`.
fn terminal_count(count: usize) -> String {
    let noun = if one(count) {
        t!("running terminal", "terminal actif")
    } else {
        t!("running terminals", "terminaux actifs")
    };
    format!("{count} {noun}")
}

/// One line: 32 pixels.
#[component]
fn Line(row: Row, in_folder: bool) -> impl IntoView {
    let project = row.read(|t| t.project_id.clone());
    let pr = row.read(|t| t.pull_request.clone());
    let terminals = running_terminals(row.thread.into());
    view! {
        <div class="slim-body">
            <ThreadMark thread=row.thread/>
            <UnsentMark row/>
            <Title row/>
            <PinMark row/>
            <TerminalCount count=terminals/>
            <Pull row pr/>
            <Corner row in_card=false/>
            {(!in_folder).then_some(move || view! { <ProjectIcon id=project.get()/> })}
        </div>
    }
}

#[component]
fn Title(row: Row) -> impl IntoView {
    let app = row.app;
    let title = row.read(|t| t.title.clone());
    let busy = Memo::new(move |_| {
        app.sidebar
            .retitling
            .with(|busy| row.id.with_value(|id| busy.contains(id)))
    });
    move || {
        if row.renaming.get() {
            let id = row.id.get_value();
            let selector = format!(".thread-link[data-thread='{id}']");
            let save = move |title: String| {
                let title = Some(title);
                app.patch(
                    &id,
                    ThreadPatch {
                        title,
                        ..ThreadPatch::default()
                    },
                );
            };
            view! {
                <RenameField
                    name=title.get_untracked() label=t!("Thread title", "Titre du fil")
                    empty=t!("Thread title cannot be empty", "Le titre du fil ne peut pas être vide") row=selector on_rename=save
                />
            }
            .into_any()
        } else {
            view! {
                <span class="row-title truncate" class:shine=busy data-text=title dir="auto">{title}</span>
            }
            .into_any()
        }
    }
}

#[component]
fn UnsentMark(row: Row) -> impl IntoView {
    view! {
        <Show when=move || row.unsent.get()>
            <span class="unsent-mark" data-tip=t!("Unsent draft", "Brouillon non envoyé")><Glyph icon=Icon::SquarePen/></span>
        </Show>
    }
}

/// The pin, which turns into the way to take it off.
#[component]
fn PinMark(row: Row) -> impl IntoView {
    let pinned = row.read(|t| t.pinned && t.settled_at.is_none() && !t.is_snoozed());
    view! {
        <Show when=move || pinned.get()>
            <button
                type="button" class="pin-mark"
                aria-label=t!("Unpin thread", "Désépingler le fil")
                data-tip=t!("Unpin thread", "Désépingler le fil")
                disabled=move || !row.app.shell.full_access()
                on:click=move |_| row.run(actions::unpin)
            >
                <Glyph icon=Icon::Pin/>
                <Glyph icon=Icon::PinOff/>
            </button>
        </Show>
    }
}

#[component]
fn AgentMark(row: Row) -> impl IntoView {
    let app = row.app;
    let agent = Memo::new(move |_| {
        let id = row.thread.with(|t| t.config.agent.clone());
        app.shell.agent(&id)
    });
    view! { <span class="agent-mark"><AgentLogo agent/></span> }
}

#[component]
fn TerminalCount(count: Memo<usize>) -> impl IntoView {
    let text = move || terminal_count(count.get());
    view! {
        <Show when=move || count.get() != 0>
            <span class="count tabular" role="img" aria-label=text data-tip=text>
                <Glyph icon=Icon::SquareTerminal/>
                {move || (count.get() > 1).then(|| count.get())}
            </span>
        </Show>
    }
}

#[component]
fn Pull(row: Row, pr: Memo<Option<rustycrew_proto::PullRequest>>) -> impl IntoView {
    let has = Memo::new(move |_| pr.with(Option::is_some));
    move || {
        has.get().then(|| {
            let known = StoredValue::new(pr.get_untracked());
            let pr = Signal::derive(move || pr.get().or_else(|| known.get_value()));
            let first = pr.get_untracked()?;
            let pr = Signal::derive(move || pr.get().unwrap_or_else(|| first.clone()));
            Some(view! { <PrBadge thread=row.id.get_value() pr/> })
        })
    }
}

/// The state, at the end of its line. It gives its place to the buttons under the
/// pointer, to a number while Ctrl is held, or to what a drop would do.
#[component]
fn Corner(row: Row, in_card: bool) -> impl IntoView {
    let app = row.app;
    let place = row.place;
    let number = Memo::new(move |_| {
        let at = app.sidebar.jumps.with(|rows| {
            rows.as_ref()?
                .iter()
                .take(actions::JUMPS.len())
                .position(|id| row.id.with_value(|own| own == id))
        })?;
        app.commands.shortcut(actions::JUMPS[at])
    });
    let verb = Memo::new(move |_| {
        app.sidebar.drag.with(|drag| {
            let mine = drag
                .as_ref()
                .filter(|d| row.id.with_value(|id| *id == d.id));
            mine.and_then(super::drag::Drag::verb)
        })
    });
    let until = row.read(|t| t.snoozed_until);
    let state = move || match until.get().filter(|_| place == Place::Snoozed) {
        Some(until) => {
            let wake = Memo::new(move |_| snooze::wake_label(app.clock.now.get(), until));
            view! {
                <span class="status-time tabular"><Glyph icon=Icon::AlarmClock/>{wake}</span>
            }
            .into_any()
        }
        None => view! { <StatusLabel thread=row.thread/> }.into_any(),
    };
    view! {
        <span class="corner" class:numbered=move || number.with(Option::is_some)>
            {move || verb.get().map(|verb| view! { <span class="drop-verb" role="status">{verb}</span> })}
            <Show when=move || verb.with(Option::is_none)>
                <span class="corner-state">{state()}</span>
                <Show when=move || app.shell.full_access()>
                    <span class="corner-controls"><Controls row in_card/></span>
                </Show>
            </Show>
            {move || number.get().map(|keys| view! { <Kbd keys/> })}
        </span>
    }
}

#[component]
fn Controls(row: Row, in_card: bool) -> impl IntoView {
    let app = row.app;
    let button = move |label: &'static str, icon: Icon, run: fn(App, &[ThreadId])| {
        view! {
            <button
                type="button" class="corner-button" aria-label=label data-tip=label
                on:click=move |_| row.run(run)
            >
                <Glyph icon/>
            </button>
        }
    };
    match row.place {
        Place::Settled => button(
            t!("Un-settle thread", "Rouvrir le fil"),
            Icon::Undo2,
            actions::unsettle,
        )
        .into_any(),
        Place::Snoozed => button(
            t!("Wake thread now", "Réveiller le fil"),
            Icon::AlarmClockOff,
            actions::wake,
        )
        .into_any(),
        _ => {
            let can_snooze = row.read(|t| t.status != ThreadStatus::NeedsApproval);
            let entries = move || snooze::entries(app, vec![row.id.get_value()]);
            view! {
                <Show when=move || row.unsent.get()>
                    <button
                        type="button" class="corner-button"
                        aria-label=t!("Discard draft", "Supprimer le brouillon")
                        data-tip=t!("Discard draft", "Supprimer le brouillon")
                        on:click=move |_| discard(row)
                    >
                        <Glyph icon=Icon::X/>
                    </button>
                </Show>
                <Show when=move || can_snooze.get()>
                    <MenuButton label=t!("Snooze thread", "Mettre le fil en pause") class="corner-button" entries align=Align::End>
                        <Glyph icon=Icon::Clock/>
                    </MenuButton>
                </Show>
                <button
                    type="button" class="corner-button"
                    aria-label=t!("Settle thread", "Classer le fil")
                    data-tip=t!("Settle thread", "Classer le fil")
                    on:click=move |_| row.run(actions::settle)
                >
                    <Glyph icon=Icon::Check/>
                    {in_card.then_some(t!("Settle", "Classer"))}
                </button>
            }
            .into_any()
        }
    }
}

fn discard(row: Row) {
    let id = row.id.get_value();
    discard_draft(row.app, move || Draft::of_thread(id.as_str()));
}

/// Empties a draft, with a way back.
pub fn discard_draft(app: App, draft: impl Fn() -> Draft + Send + Sync + 'static) {
    let now = draft();
    let text = now.text.get_untracked();
    let comments = now.comments.get_untracked();
    let mut files = now.files.get_untracked();
    // An upload that was cut short cannot go on, and previews go with the draft.
    files.retain(|file| file.attachment().is_some());
    files.iter_mut().for_each(|file| file.preview = None);
    now.discard();
    let files = StoredValue::new_local(files);
    app.sidebar.undo.offer(Done::Discarded, 1, move || {
        let draft = draft();
        draft.text.set(text.clone());
        draft.comments.set(comments.clone());
        if let Some(files) = files.try_get_value() {
            draft.files.set(files);
        }
        draft.save_now();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_and_several() {
        assert_eq!(subagent_count(1), "1 subagent");
        assert_eq!(subagent_count(2), "2 subagents");
        assert_eq!(terminal_count(1), "1 running terminal");
        assert_eq!(terminal_count(2), "2 running terminals");
    }
}
