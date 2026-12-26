//! The watch over one machine: connects, listens, and connects again.

use super::{
    Desk, NoticeId, WatchState,
    line::{Ear, Heard, Line, WeakLine},
};
use crate::{
    error::CoreError,
    machines::Record,
    routes::{Place, Ways},
    session,
};
use rustycrew_peer::HANDSHAKE_TIME;
use rustycrew_proto::{News, Notice, WATCH, WatchFrame};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, oneshot},
    time::{sleep, timeout},
};

/// Longest wait between two attempts that nobody sees. A new network, the alarm of the phone or the
/// opening of the app ends it.
const LONGEST: Duration = Duration::from_secs(5 * 60);

/// Answered once the machine is known to be there or not.
pub(super) type Asked = oneshot::Sender<()>;

pub(super) struct Runner {
    desk: Arc<Desk>,
    machine: Record,
    asked: mpsc::UnboundedReceiver<Asked>,
    /// Who waits for the outcome of the attempt or of the question that goes on.
    waiting: Vec<Asked>,
    /// What was told and not seen yet: since when it waits, and whether it could be answered. Told once.
    told: HashMap<NoticeId, (i64, bool)>,
}

impl Runner {
    pub fn new(desk: Arc<Desk>, machine: Record, asked: mpsc::UnboundedReceiver<Asked>) -> Self {
        Self {
            desk,
            machine,
            asked,
            waiting: Vec::new(),
            told: HashMap::new(),
        }
    }

    /// Until the task is stopped, or for ever once the machine turned this phone away.
    pub async fn run(mut self) {
        let mut failures = 0;
        loop {
            self.show(WatchState::Connecting, None);
            let problem = match self.connect().await {
                Ok((line, ear)) => {
                    failures = 0;
                    let place = line.place.clone();
                    self.show(WatchState::Watching, self.desk.advice(&place));
                    self.waiting.clear();
                    self.listen(&line, ear).await
                }
                Err(problem) => problem,
            };
            self.waiting.clear();
            let words = problem.to_string();
            if matches!(problem, CoreError::NotApproved(_)) {
                self.show(WatchState::Ended { problem: words }, None);
                // Pairing again starts another watch.
                while self.asked.recv().await.is_some() {}
                return;
            }
            self.show(WatchState::Waiting { problem: words }, None);
            let is_front = *self.desk.front.borrow();
            let delay = delay(is_front, failures);
            failures += 1;
            tokio::select! {
                () = sleep(delay) => {}
                asked = self.asked.recv() => match asked {
                    Some(asked) => {
                        self.waiting.push(asked);
                        failures = 0;
                    }
                    None => return,
                },
            }
        }
    }

    fn show(&self, state: WatchState, advice: Option<String>) {
        self.desk.show(&self.machine, state, advice);
    }

    /// Asks who comes meanwhile to wait too.
    async fn connect(&mut self) -> Result<(Line, Ear), CoreError> {
        if let Some(known) = self.desk.net.machines.by_key(&self.machine.key).await
            && known.alias == self.machine.alias
        {
            self.machine = known;
        }
        let (desk, machine) = (self.desk.clone(), self.machine.clone());
        let mut attempt = Box::pin(reach(desk, machine));
        loop {
            tokio::select! {
                reached = &mut attempt => return reached,
                Some(asked) = self.asked.recv() => self.waiting.push(asked),
            }
        }
    }

    async fn listen(&mut self, line: &Line, mut ear: Ear) -> CoreError {
        loop {
            tokio::select! {
                heard = ear.recv() => match heard {
                    Some(Heard::Open(name)) => {
                        if let Some(name) = name {
                            self.machine.name = name;
                        }
                    }
                    Some(Heard::Frame(frame)) => self.hear(frame).await,
                    Some(Heard::Alive) => self.waiting.clear(),
                    Some(Heard::Ended(error)) => return error,
                    None => return CoreError::Dropped(line.place.clone()),
                },
                Some(asked) = self.asked.recv() => {
                    self.waiting.push(asked);
                    line.ask();
                }
            }
        }
    }

    async fn hear(&mut self, frame: WatchFrame) {
        let id = self.machine.id();
        match frame {
            WatchFrame::Now { at, notices } => {
                let known: Vec<NoticeId> = notices.iter().map(NoticeId::from).collect();
                self.told.retain(|notice, _| known.contains(notice));
                self.desk.watcher.keep(id, known);
                let until = self.machine.told_until;
                // The most urgent one last: that is where Android puts it first.
                for notice in notices.iter().rev() {
                    // Someone who has just turned this on is not told what ended last month.
                    if notice.news.waits() || until.is_some_and(|until| notice.at > until) {
                        self.tell(notice);
                    }
                }
                let ended = notices.iter().filter(|notice| !notice.news.waits());
                let last = ended.map(|notice| notice.at).max();
                self.confirm(until.map_or(Some(at), |_| last)).await;
            }
            WatchFrame::Told { notice } => {
                self.tell(&notice);
                self.confirm(Some(notice.at)).await;
            }
            WatchFrame::Seen { thread_id, request } => {
                let notice = NoticeId {
                    thread: thread_id.to_string(),
                    request: request.map(|request| request.to_string()),
                };
                self.told.remove(&notice);
                self.desk.watcher.seen(id, notice);
            }
            WatchFrame::Unknown => {}
        }
    }

    /// Not twice: a machine repeats what still waits at each connection, and the user may have
    /// swiped it away.
    fn tell(&mut self, notice: &Notice) {
        if notice.news == News::Unknown {
            return;
        }
        let now = (notice.at, notice.command.is_some());
        if self.told.insert(notice.into(), now) != Some(now) {
            self.desk.tell(&self.machine, notice);
        }
    }

    /// Notes until when the user was told.
    async fn confirm(&mut self, at: Option<i64>) {
        let until = self.machine.told_until.max(at);
        if until == self.machine.told_until {
            return;
        }
        self.machine.told_until = until;
        let machines = &self.desk.net.machines;
        // When it cannot be saved, the next start of the app may tell something twice.
        let _ = machines
            .update(&self.machine.alias, |record| record.told_until = until)
            .await;
    }
}

/// Straight to the machine if it answers, else over the line to Connect that all machines share.
async fn reach(desk: Arc<Desk>, machine: Record) -> Result<(Line, Ear), CoreError> {
    let direct = match desk.net.race(&machine, Ways::Direct).await {
        Ok(reached) => return start(&desk, reached, machine).await,
        Err(error) => error,
    };
    if !desk.net.has_connect().await {
        return Err(direct);
    }
    // One at a time, so that the second machine finds the line of the first one.
    let mut shared = desk.relay.lock().await;
    if let Some(line) = shared.as_ref().and_then(WeakLine::open)
        && let Some(place) = desk.net.known_in_connect(&machine).await
        && place.to_string() == line.place
        && let Some(ear) = join(&line, &place, &machine).await?
    {
        return Ok((line, ear));
    }
    let reached = desk.net.reach_through_connect(&machine).await?;
    let (line, ear) = start(&desk, reached, machine).await?;
    *shared = Some(line.weak());
    Ok((line, ear))
}

async fn start(
    desk: &Arc<Desk>,
    reached: crate::remote::Reached,
    machine: Record,
) -> Result<(Line, Ear), CoreError> {
    let alias = machine.alias.clone();
    let proof = desk
        .net
        .prove(reached, machine.device, alias, WATCH, &machine.name, false);
    let opened = proof.await?;
    Ok(Line::start(desk.clone(), opened, machine))
}

/// `None` when another try may find the machine: Connect knows it under another name now, or
/// the line has just ended.
async fn join(line: &Line, place: &Place, machine: &Record) -> Result<Option<Ear>, CoreError> {
    let mut ear = line.open(machine.clone(), place.target().to_owned());
    let too_long = || CoreError::Dropped(line.place.clone());
    match timeout(HANDSHAKE_TIME, ear.recv()).await {
        Ok(Some(Heard::Open(_))) => Ok(Some(ear)),
        Ok(Some(Heard::Ended(CoreError::NotListed(_))) | None) => Ok(None),
        Ok(Some(Heard::Ended(error))) => Err(error),
        Ok(Some(Heard::Frame(_) | Heard::Alive)) | Err(_) => Err(too_long()),
    }
}

/// While the app is on the screen, as often as a page tries. Else 2 s, doubling to five minutes: a
/// machine that is off must not cost the battery.
fn delay(is_front: bool, failures: u32) -> Duration {
    if is_front {
        return session::delay(failures, 1.0);
    }
    Duration::from_secs(2 << failures.min(10)).min(LONGEST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_that_is_off_is_left_alone_in_the_background() {
        assert_eq!(delay(false, 0), Duration::from_secs(2));
        assert_eq!(delay(false, 7), Duration::from_secs(256));
        assert_eq!(delay(false, 8), LONGEST);
        assert_eq!(delay(false, u32::MAX), LONGEST);
        assert_eq!(delay(true, u32::MAX), Duration::from_secs(10));
    }
}
