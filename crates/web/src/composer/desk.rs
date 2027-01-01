//! What the parts of the composer share: the message, the field it is written in and
//! whether it can go.

use super::blocker::{self, Blocker, Link};
use super::dictate::Dictate;
use super::draft::{Draft, Pending, SendState};
use super::field::Field;
use super::files::{self, FileEntry, Progress};
use super::gate::{self, Gate, State};
use super::guard::Guard;
use super::input::{self, AppCommand, Ask, Which};
use super::intake::Intake;
use super::question::Quiz;
use super::recall::Recall;
use super::stash::Stash;
use super::text;
use crate::app::App;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::Delivery;
use rustycrew_proto::{AgentInfo, ReviewComment, RunConfig, ThreadId};

/// What to do once a message is on its way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum After {
    /// Stay in the thread, or go to the one that starts.
    #[default]
    Usual,
    /// Go to the next thread.
    Next,
    /// Let the new thread run and stay on the start screen.
    Stay,
}

/// The questions of the agent, and what answering them does.
#[derive(Clone, Copy)]
pub struct Answering {
    pub quiz: Quiz,
    pub can_answer: Signal<bool>,
    pub on_answers: Callback<()>,
    pub on_dismiss: Callback<()>,
}

impl Answering {
    /// Goes to the next question, or sends the answers after the last one.
    pub fn advance(&self) {
        let quiz = self.quiz;
        let ready = untrack(|| quiz.is_answered() && !quiz.busy.get() && self.can_answer.get());
        if !ready {
            return;
        }
        if untrack(|| quiz.is_last()) {
            self.on_answers.run(());
        } else {
            quiz.at.update(|at| *at += 1);
        }
    }
}

/// Where messages go, given by the screen the composer is on.
#[derive(Clone, Copy)]
pub struct Way {
    pub config: Signal<RunConfig>,
    pub on_config: Callback<RunConfig>,
    pub blocker: Signal<Option<Blocker>>,
    pub running: Signal<bool>,
    pub on_submit: Callback<(Pending, After)>,
    pub on_command: Callback<AppCommand>,
    /// See `Editor::duplicates`.
    pub duplicates: bool,
    /// `None` on the start screen.
    pub thread: StoredValue<Option<ThreadId>>,
}

/// Everything about the message being written.
#[derive(Clone, Copy)]
pub struct Desk {
    pub app: App,
    pub draft: StoredValue<Draft, LocalStorage>,
    pub field: Field,
    pub files: RwSignal<Vec<FileEntry>>,
    pub comments: RwSignal<Vec<ReviewComment>>,
    pub send_state: RwSignal<SendState>,
    /// See `Draft::fresh`.
    pub fresh: RwSignal<bool>,
    pub agent: Memo<Option<AgentInfo>>,
    pub config: Signal<RunConfig>,
    pub on_config: Callback<RunConfig>,
    pub blocker: Signal<Option<Blocker>>,
    pub intake: Intake,
    pub stash: Stash,
    pub quiz: Option<Answering>,
    /// The banner of the usage limits shows.
    pub limits: RwSignal<bool>,
    pub progress: Memo<Progress>,
    pub is_empty: Memo<bool>,
    pub sending: Memo<bool>,
    pub link_note: Memo<Option<&'static str>>,
    pub gate: Memo<Gate>,
    pub over: Memo<usize>,
    pub usual: Memo<Delivery>,
    /// The agent can take the message now or later, whichever is asked.
    pub both_ways: Memo<bool>,
    pub recall: StoredValue<Recall>,
    link: Memo<Link>,
    text: RwSignal<String>,
    /// A message that waits for its files.
    held: RwSignal<Option<(Which, After)>>,
    way: Way,
    /// Speaking the message instead of typing it.
    pub dictate: Dictate,
    pub guard: Guard,
}

impl Desk {
    pub fn new(app: App, draft: &Draft, way: Way, quiz: Option<Answering>) -> Self {
        let text = RwSignal::from(draft.text.clone());
        let files = RwSignal::from(draft.files.clone());
        let comments = RwSignal::from(draft.comments.clone());
        let send_state = RwSignal::from(draft.send.clone());
        let fresh = RwSignal::from(draft.fresh.clone());
        let config = way.config;
        let agent =
            Memo::new(move |_| app.shell.agent(&config.with(|config| config.agent.clone())));
        let field = match quiz {
            Some(answering) => shared_field(text, answering.quiz),
            None => Field::new(text),
        };
        let handle = StoredValue::new_local(draft.clone());
        let read_only = Signal::derive(move || way.blocker.with(|b| *b == Some(Blocker::ReadOnly)));
        let answers = Signal::derive(move || quiz.is_some_and(|quiz| quiz.quiz.is_open()));
        let connection = app.net.status;
        let link = Memo::new(move |_| connection.with(blocker::link));
        let link_note = Memo::new(move |_| connection.with(|status| link.get().explain(status)));
        let progress = Memo::new(move |_| files.with(|files| files::progress(files)));
        let over = Memo::new(move |_| text.with(|text| text::chars_over(text)));
        let is_empty = Memo::new(move |_| {
            text.with(|text| text.trim().is_empty())
                && files.with(Vec::is_empty)
                && comments.with(Vec::is_empty)
        });
        let sending = Memo::new(move |_| send_state.with(|state| *state == SendState::Sending));
        let gate = Memo::new(move |_| {
            let state = State {
                blocked: way.blocker.with(Option::is_some),
                sending: sending.get(),
                empty: is_empty.get(),
                over: over.get(),
                failed: progress.get().failed,
                link: link.get(),
            };
            gate::gate(state, link_note.get())
        });
        let preferred = app.prefs.memo(|prefs| prefs.follow_up);
        let both_ways = Memo::new(move |_| {
            way.running.get()
                && agent.with(|a| a.as_ref().is_some_and(|a| a.capabilities.steer))
                && !text.with(|text| input::is_command(text))
        });
        let usual = Memo::new(move |_| {
            if both_ways.get() {
                preferred.get()
            } else {
                Delivery::Queue
            }
        });
        let this = Self {
            app,
            draft: handle,
            field,
            files,
            comments,
            send_state,
            fresh,
            agent,
            config,
            on_config: way.on_config,
            blocker: way.blocker,
            intake: Intake::new(handle, field, agent, read_only, answers),
            stash: Stash::new(),
            quiz,
            limits: RwSignal::new(false),
            progress,
            is_empty,
            sending,
            link_note,
            gate,
            over,
            usual,
            both_ways,
            recall: StoredValue::new(Recall::default()),
            link,
            text,
            held: RwSignal::new(None),
            way,
            dictate: Dictate::new(),
            guard: Guard::new(app, text, way.thread),
        };
        this.follow();
        this
    }

    /// What happens by itself.
    fn follow(&self) {
        let this = *self;
        Effect::new(move |ran: Option<()>| {
            this.text.track();
            this.files.track();
            this.comments.track();
            this.draft.with_value(|draft| draft.choices.track());
            if ran.is_some() {
                this.draft.with_value(Draft::save_soon);
            }
        });
        // Writing more takes back a message that waits for its files.
        Effect::new(move |before: Option<String>| {
            let now = this.text.get();
            if before.is_some_and(|before| before != now) {
                this.let_go();
            }
            now
        });
        Effect::new(move |_| {
            let Some((which, after)) = this.held.get() else {
                return;
            };
            let progress = this.progress.get();
            if progress.failed > 0 {
                this.held.set(None);
            } else if progress.uploading == 0 {
                this.held.set(None);
                untrack(|| this.submit(which, after));
            }
        });
        // The answer to a message may have been lost: once the connection is back, it is
        // sent again. The key is the same, so the server takes it only once.
        Effect::new(move |_| {
            this.send_state.track();
            if this.way.duplicates || this.link.get() != Link::Up {
                return;
            }
            let again = this.draft.with_value(|draft| {
                let pending = draft.auto_retry()?;
                draft.begin(pending.delivery, true, super::client_key)
            });
            if let Some(pending) = again {
                this.way.on_submit.run((pending, After::Usual));
            }
        });
    }

    pub fn is_answering(&self) -> bool {
        self.quiz.is_some_and(|answering| answering.quiz.is_open())
    }

    pub fn is_held(&self) -> bool {
        self.held.with(Option::is_some)
    }

    /// Takes back a message that waits for its files. True when there was one.
    pub fn let_go(&self) -> bool {
        let held = self.held.with_untracked(Option::is_some);
        if held {
            self.held.set(None);
        }
        held
    }

    pub fn send(&self, which: Which) {
        self.submit(which, After::Usual);
    }

    pub fn submit(&self, which: Which, after: After) {
        // What is being said belongs to the message: it goes once the last words are there.
        self.dictate.send_as.set_value((which, after));
        if self.app.dictation.holds(self.dictate.owner) {
            return;
        }
        if let Some(answering) = self.quiz.filter(|_| untrack(|| self.is_answering())) {
            answering.advance();
            return;
        }
        let typed = self.text.get_untracked();
        let alone =
            self.files.with_untracked(Vec::is_empty) && self.comments.with_untracked(Vec::is_empty);
        let command = AppCommand::parse(&typed);
        // A question asked beside the thread is a message too: its keys are asked about first.
        let this = *self;
        if matches!(command, Some(AppCommand::Side(_)))
            && self.guard.stops(move || this.submit(which, after))
        {
            return;
        }
        if let Some(AppCommand::Side(ask)) = command.as_ref().filter(|_| !alone) {
            self.ask_beside(ask.text.clone(), which, after);
            return;
        }
        if let Some(command) = command.filter(|_| alone) {
            self.text.set(String::new());
            self.recall.update_value(Recall::reset);
            self.run(command);
            return;
        }
        if !self.gate.get_untracked().can_send {
            return;
        }
        if self.guard.stops(move || this.submit(which, after)) {
            return;
        }
        if self.progress.get_untracked().uploading > 0 {
            self.held.set(Some((which, after)));
            return;
        }
        let delivery = input::delivery(
            which,
            self.way.running.get_untracked(),
            self.app.prefs.with_untracked(|prefs| prefs.follow_up),
            self.agent
                .with_untracked(|agent| agent.as_ref().is_some_and(|a| a.capabilities.steer)),
            // The running turn has its session: a new one waits, like a command.
            input::is_command(&typed) || self.fresh.get_untracked(),
        );
        let pending = self
            .draft
            .with_value(|draft| draft.begin(delivery, false, super::client_key));
        if let Some(pending) = pending {
            self.recall.update_value(Recall::reset);
            self.intake.notes.set(Vec::new());
            self.way.on_submit.run((pending, after));
        }
    }

    /// A question asked beside the thread takes the files and the notes of the message along,
    /// once they are there. Left to the usual way, all of it would go to the thread.
    fn ask_beside(&self, text: String, which: Which, after: After) {
        let progress = self.progress.get_untracked();
        if progress.failed > 0 {
            self.app.ui.toasts.error(t!(
                "A file was not sent. Remove it or try it again first.",
                "Un fichier n’a pas été envoyé. Retirez-le ou réessayez d’abord."
            ));
            return;
        }
        if progress.uploading > 0 {
            self.held.set(Some((which, after)));
            return;
        }
        let files = self.files.get_untracked();
        let ask = Ask {
            text,
            attachments: files
                .iter()
                .filter_map(FileEntry::attachment)
                .cloned()
                .collect(),
            comments: self.comments.get_untracked(),
        };
        self.draft.with_value(Draft::discard);
        self.recall.update_value(Recall::reset);
        self.intake.notes.set(Vec::new());
        self.run(AppCommand::Side(ask));
    }

    pub fn run(&self, command: AppCommand) {
        match command {
            AppCommand::UsageLimits => self.limits.set(true),
            other => self.way.on_command.run(other),
        }
    }

    /// Puts the message aside, or takes one back when nothing is written.
    pub fn stash(&self) {
        if !self.is_empty.get_untracked() {
            let done = self.draft.with_value(|draft| self.stash.put(draft));
            if let Err(why) = done {
                self.app.ui.toasts.error(why);
            }
            return;
        }
        let stashed = self.stash.items.get_untracked();
        match stashed.as_slice() {
            [] => self.app.ui.toasts.info(t!(
                "Nothing stashed yet.",
                "Rien en réserve pour l’instant."
            )),
            [one] => self.unstash(one),
            _ => self.stash.open.set(true),
        }
    }

    pub fn unstash(&self, item: &super::stash::Stashed) {
        self.draft.with_value(|draft| self.stash.take(item, draft));
        self.field.focus();
    }
}

/// A field that holds the message, or the answer to the question on screen. The message
/// waits untouched while the agent asks.
fn shared_field(message: RwSignal<String>, quiz: Quiz) -> Field {
    let source = move || {
        if quiz.is_open() {
            quiz.own()
        } else {
            message.get()
        }
    };
    let shown = RwSignal::new(untrack(source));
    Effect::new(move |_| {
        let wanted = source();
        if shown.with_untracked(|shown| *shown != wanted) {
            shown.set(wanted);
        }
    });
    Effect::new(move |ran: Option<()>| {
        let written = shown.get();
        if ran.is_none() {
            return;
        }
        if untrack(|| quiz.is_open()) {
            quiz.write(&written);
        } else if message.with_untracked(|message| *message != written) {
            message.set(written);
        }
    });
    Field::new(shown)
}
