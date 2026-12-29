//! The watch over every machine while no page is open, for the notifications of the phone. See
//! "Notifications without Google" in `docs/ANDROID.md`.

mod cuts;
mod line;
mod runner;

use crate::{answer::one_line, machines::Record, remote::Net};
use cuts::Cuts;
use line::WeakLine;
use runner::{Asked, Runner};
use rustycrew_i18n::t;
use rustycrew_proto::{News, Notice, in_order};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    sync::{Mutex as AsyncMutex, mpsc, oneshot, watch},
    task::AbortHandle,
    time::timeout,
};

/// Longer than an attempt over every route takes.
const LONGEST_CHECK: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum NoticeKind {
    Approval,
    Question,
    Failed,
    Finished,
    Stopped,
}

/// Something that needs the user or has ended, and that nobody has seen yet.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PhoneNotice {
    /// The [`crate::Machine::id`].
    pub machine: String,
    pub machine_name: String,
    pub thread: String,
    pub title: String,
    pub kind: NoticeKind,
    /// What to say about it.
    pub text: String,
    /// The same without the command, for a phone that somebody else may be looking at.
    pub brief: String,
    /// What the agent waits for. Each gets a notification of its own.
    pub request: Option<String>,
    /// There when the request can be answered without opening the thread.
    pub command: Option<PhoneCommand>,
}

/// A command as it will run, for [`crate::visible_text`] and [`crate::Core::answer`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PhoneCommand {
    pub text: String,
    pub folder: String,
    /// Why the agent asks, when it says so.
    pub reason: Option<String>,
}

/// One notification among those of a machine.
#[derive(Clone, Debug, PartialEq, Eq, Hash, uniffi::Record)]
pub struct NoticeId {
    pub thread: String,
    pub request: Option<String>,
}

impl From<&Notice> for NoticeId {
    fn from(notice: &Notice) -> Self {
        Self {
            thread: notice.thread_id.to_string(),
            request: notice.request.as_ref().map(ToString::to_string),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum WatchState {
    Connecting,
    Watching,
    /// Not connected. Another attempt follows by itself.
    Waiting {
        problem: String,
    },
    /// The machine turned this phone away.
    Ended {
        problem: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Watched {
    /// The [`crate::Machine::id`].
    pub machine: String,
    pub name: String,
    pub state: WatchState,
    /// What the user can change on the way to this machine to spare the battery.
    pub advice: Option<String>,
}

/// Where the watch says what happens. Calls must return quickly.
#[uniffi::export(with_foreign)]
pub trait Watcher: Send + Sync {
    /// Replaces what was said about the same request, or about the end of the same thread.
    fn tell(&self, notice: PhoneNotice);
    /// Somebody opened the thread, on any device, or answered.
    fn seen(&self, machine: String, notice: NoticeId);
    /// Of this machine, nothing but these is still to be seen.
    fn keep(&self, machine: String, notices: Vec<NoticeId>);
    /// Every machine, each time that one of them changes.
    fn changed(&self, machines: Vec<Watched>);
}

/// Goes on until [`Self::end`] or until it is dropped. It follows the list of machines by itself.
#[derive(uniffi::Object)]
pub struct Watch {
    desk: Arc<Desk>,
    guard: AbortHandle,
}

#[uniffi::export]
impl Watch {
    /// Whether the app is on the screen. Behind another app the machines send the signs of life
    /// alone, and seldom.
    pub fn front(&self, on: bool) {
        self.desk
            .front
            .send_if_modified(|front| std::mem::replace(front, on) != on);
    }

    /// The network changed, the phone woke up or its alarm rang: finds out which connections
    /// live, and tries again at once where there is none. Returns when that is known, for the shell
    /// to keep the phone awake until then.
    pub async fn check(&self) {
        let answers: Vec<_> = {
            let runners = lock(&self.desk.runners);
            let ask = |running: &Running| {
                let (asked, answer) = oneshot::channel();
                running.asked.send(asked).ok().map(|()| answer)
            };
            runners.values().filter_map(ask).collect()
        };
        let all = async {
            for answer in answers {
                let _ = answer.await;
            }
        };
        // Tokio's timer needs the runtime of the core, and the shell calls from its own threads.
        let limited = {
            let _runtime = self.desk.runtime.enter();
            timeout(LONGEST_CHECK, all)
        };
        // A machine that takes longer is no reason to keep the phone awake.
        let _ = limited.await;
    }

    pub fn end(&self) {
        self.guard.abort();
        lock(&self.desk.runners).clear();
    }
}

impl Watch {
    /// Starts the watch on the runtime of the caller.
    pub(crate) fn start(net: Net, watcher: Arc<dyn Watcher>) -> Self {
        let desk = Arc::new(Desk {
            net,
            watcher,
            runtime: tokio::runtime::Handle::current(),
            front: watch::Sender::new(false),
            relay: AsyncMutex::new(None),
            runners: Mutex::default(),
            states: Mutex::default(),
            cuts: Mutex::default(),
        });
        let guard = tokio::spawn(follow_list(desk.clone())).abort_handle();
        Self { desk, guard }
    }

    /// How many machines are reached over the line to Connect.
    #[cfg(test)]
    pub(crate) async fn sharing(&self) -> usize {
        let line = self.desk.relay.lock().await;
        line.as_ref().map_or(0, WeakLine::users)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.end();
    }
}

struct Running {
    asked: mpsc::UnboundedSender<Asked>,
    task: AbortHandle,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// What the watches of all machines share.
struct Desk {
    net: Net,
    watcher: Arc<dyn Watcher>,
    runtime: tokio::runtime::Handle,
    front: watch::Sender<bool>,
    /// The line to Connect while it is used, for every machine that is not reached directly.
    relay: AsyncMutex<Option<WeakLine>>,
    /// By the name of this phone's key: a machine that is paired again gets another watch.
    runners: Mutex<HashMap<String, Running>>,
    states: Mutex<Vec<Watched>>,
    /// By the address of the socket.
    cuts: Mutex<HashMap<String, Cuts>>,
}

impl Desk {
    fn show(&self, machine: &Record, state: WatchState, advice: Option<String>) {
        let id = machine.id();
        let mut states = lock(&self.states);
        let Some(shown) = states.iter_mut().find(|shown| shown.machine == id) else {
            // It was forgotten in this moment.
            return;
        };
        let now = Watched {
            machine: id,
            name: machine.name.clone(),
            state,
            advice,
        };
        if *shown != now {
            *shown = now;
            // Under the lock, so that the last word is the newest.
            self.watcher.changed(states.clone());
        }
    }

    fn tell(&self, machine: &Record, notice: &Notice) {
        let kind = match notice.news {
            News::Approval => NoticeKind::Approval,
            News::Question => NoticeKind::Question,
            News::Failed => NoticeKind::Failed,
            News::Finished => NoticeKind::Finished,
            News::Stopped => NoticeKind::Stopped,
            News::Unknown => return,
        };
        let command = notice.command.as_ref();
        let brief = notice.news.text().to_owned();
        self.watcher.tell(PhoneNotice {
            machine: machine.id(),
            machine_name: machine.name.clone(),
            thread: notice.thread_id.to_string(),
            title: one_line(&notice.title),
            kind,
            text: command.map_or_else(
                || brief.clone(),
                |command| {
                    let command = in_order(&one_line(&command.text));
                    t!(
                        format!("Wants to run {command}"),
                        format!("Veut lancer {command}")
                    )
                },
            ),
            brief,
            request: notice.request.as_ref().map(ToString::to_string),
            command: command.map(|command| PhoneCommand {
                text: command.text.clone(),
                folder: command.folder.clone(),
                // The agent writes it, and could draw a second command with its lines.
                reason: command
                    .reason
                    .as_ref()
                    .map(|r| r.replace(['\n', '\t'], " ")),
            }),
        });
    }

    fn every(&self, place: &str) -> Duration {
        lock(&self.cuts)
            .entry(place.to_owned())
            .or_default()
            .every()
    }

    fn advice(&self, place: &str) -> Option<String> {
        lock(&self.cuts).get(place).and_then(Cuts::advice)
    }

    fn note_cut(&self, place: &str, idle: Duration) {
        lock(&self.cuts)
            .entry(place.to_owned())
            .or_default()
            .note(idle);
    }
}

/// Keeps one watch for each machine of the list.
async fn follow_list(desk: Arc<Desk>) {
    let mut changes = desk.net.machines.changes();
    loop {
        changes.mark_unchanged();
        let machines = desk.net.machines.records().await;
        desk.follow(&machines);
        if changes.changed().await.is_err() {
            return;
        }
    }
}

impl Desk {
    fn follow(self: &Arc<Self>, machines: &[Record]) {
        let mut runners = lock(&self.runners);
        runners.retain(|alias, _| machines.iter().any(|machine| machine.alias == *alias));
        self.list(machines, &runners);
        for machine in machines {
            if runners.contains_key(&machine.alias) {
                continue;
            }
            let (asked, received) = mpsc::unbounded_channel();
            let runner = Runner::new(self.clone(), machine.clone(), received);
            let task = tokio::spawn(runner.run()).abort_handle();
            runners.insert(machine.alias.clone(), Running { asked, task });
        }
    }

    /// Shows the machines of the list, those without a watch as if they connected already.
    fn list(&self, machines: &[Record], runners: &HashMap<String, Running>) {
        let mut states = lock(&self.states);
        let shown = |machine: &Record| {
            let id = machine.id();
            let known = states.iter().find(|shown| shown.machine == id);
            let known = known.filter(|_| runners.contains_key(&machine.alias));
            known.cloned().unwrap_or(Watched {
                machine: id,
                name: machine.name.clone(),
                state: WatchState::Connecting,
                advice: None,
            })
        };
        let now: Vec<Watched> = machines.iter().map(shown).collect();
        if *states != now || now.is_empty() {
            *states = now;
            self.watcher.changed(states.clone());
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
