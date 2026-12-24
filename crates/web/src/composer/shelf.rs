//! What stands behind the top of the card: notices about sending, the question of the
//! agent and the tab of the stash. Styles: `styles/composer.css`.

use super::banner::{Banner, Tone};
use super::blocker::Notice;
use super::config;
use super::desk::Desk;
use super::draft::{self, Draft, SendState};
use super::input::Which;
use super::limits::LimitsBanner;
use super::question::QuestionDrawer;
use super::stash::StashTab;
use crate::ui::{Button, Icon, Kind, Size};
use leptos::prelude::*;
use rustycrew_proto::{AgentId, ThreadId};

/// What a message that waits for its files says.
fn waiting_for(files: usize) -> String {
    match files {
        0 | 1 => "Sending once the file is ready".to_owned(),
        n => format!("Sending once {n} files are ready"),
    }
}

/// The words of a failed send. `duplicates` when sending again could do the work twice.
fn failure(message: &str, unsure: bool, duplicates: bool) -> (&'static str, String) {
    match (unsure, duplicates) {
        (false, _) => (
            "The message was not sent",
            format!("{message} It is still here."),
        ),
        (true, false) => (
            "The connection dropped before the server answered",
            "The message may have arrived. Sending it again is safe: it goes out once.".to_owned(),
        ),
        (true, true) => (
            "The connection dropped before the server answered",
            "The thread may have been started: look in the list before starting it again."
                .to_owned(),
        ),
    }
}

#[component]
pub fn Shelf(
    desk: Desk,
    thread_id: Option<ThreadId>,
    /// See `Editor::duplicates`.
    duplicates: bool,
) -> impl IntoView {
    let unsaved = RwSignal::from(draft::unsaved());
    let warned = RwSignal::new(false);
    let use_agent = Callback::new(move |id: AgentId| {
        if let Some(agent) = desk.app.shell.agent_untracked(&id) {
            let next = config::with_agent(&desk.config.get_untracked(), &agent);
            desk.on_config.run(next);
        }
    });
    let numbered = move || {
        let notes = desk.intake.notes.get();
        notes.into_iter().enumerate().collect::<Vec<_>>()
    };
    let is_offline = Memo::new(move |_| desk.link_note.get().is_some() && !desk.is_empty.get());
    let failed = move || match desk.send_state.get() {
        SendState::Failed { message, unsure } => Some((message, unsure)),
        _ => None,
    };
    view! {
        <div class="dock-row">
            <div class="banner-shelf">
                <Show when=move || desk.limits.get()>
                    <LimitsBanner agent=desk.agent on_dismiss=Callback::new(move |()| desk.limits.set(false))/>
                </Show>
                {move || desk.blocker.get().map(|blocker| view! {
                    <Notice
                        blocker current=desk.config.with_untracked(|config| config.agent.clone())
                        thread_id=thread_id.clone() on_use=use_agent
                    />
                })}
                <Show when=move || is_offline.get()>
                    <Banner
                        icon=None title="Not connected"
                        about=Signal::derive(move || desk.link_note.get().map(str::to_owned))
                    />
                </Show>
                <Show when=move || unsaved.get() && !warned.get()>
                    <Banner
                        tone=Tone::Warning icon=Some(Icon::TriangleAlert) title="Draft not saved"
                        about="This message could not be saved in the browser and may be lost when the page closes."
                        dismiss=("Dismiss warning", Callback::new(move |()| warned.set(true)))
                    />
                </Show>
                <Show when=move || desk.fresh.get()>
                    <Banner
                        icon=Some(Icon::Eraser) title="Your next message starts a fresh session"
                        about="The agent won't see earlier messages in this thread."
                        dismiss=("Keep the current session", Callback::new(move |()| desk.fresh.set(false)))
                    />
                </Show>
                <For each=numbered key=|(at, note)| (*at, note.clone()) let:item>
                    <Banner
                        icon=Some(Icon::Paperclip) title=item.1
                        dismiss=("Dismiss the note", Callback::new(move |()| {
                            desk.intake.notes.update(|notes| {
                                if item.0 < notes.len() {
                                    notes.remove(item.0);
                                }
                            });
                        }))
                    />
                </For>
                {move || failed().map(|(message, unsure)| {
                    let (title, about) = failure(&message, unsure, duplicates);
                    view! {
                        <Banner
                            tone=Tone::Error icon=Some(Icon::CircleAlert) title about
                            dismiss=("Dismiss", Callback::new(move |()| {
                                desk.draft.with_value(Draft::dismiss_failure);
                            }))
                            actions=move || view! {
                                <Button size=Size::Xs on:click=move |_| desk.send(Which::Usual)>
                                    {if unsure && duplicates { "Start anyway" } else { "Send again" }}
                                </Button>
                            }
                        />
                    }
                })}
                <Show when=move || desk.is_held()>
                    <Banner
                        icon=None title=Signal::derive(move || waiting_for(desk.progress.get().uploading))
                        about="Edit or press Esc to cancel"
                        actions=move || view! {
                            <Button size=Size::Xs kind=Kind::Ghost on:click=move |_| { desk.let_go(); }>"Cancel"</Button>
                        }
                    />
                </Show>
                {desk.quiz.map(|quiz| view! {
                    <QuestionDrawer
                        quiz=quiz.quiz in_field=Signal::from(desk.field.focused) can_answer=quiz.can_answer
                        on_advance=Callback::new(move |()| quiz.advance())
                        on_dismiss=quiz.on_dismiss
                    />
                })}
            </div>
            <StashTab stash=desk.stash/>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_message_counts_its_files() {
        assert_eq!(waiting_for(1), "Sending once the file is ready");
        assert_eq!(waiting_for(2), "Sending once 2 files are ready");
    }

    #[test]
    fn a_failure_says_whether_sending_again_is_safe() {
        assert_eq!(failure("Full.", false, true).1, "Full. It is still here.");
        assert!(failure("x", true, false).1.contains("goes out once"));
        assert!(failure("x", true, true).1.contains("may have been started"));
    }
}
