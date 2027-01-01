//! Conversations of the demo that go on: turns, answers, the queue and going back.

use super::*;

const REVERT_WHILE_BUSY: &str = "Stop the agent before going back.";
const SIDE_OF_A_SIDE: &str = "A side conversation has no side conversation of its own.";
const FORK_WHILE_BUSY: &str =
    "The agent is still working on this message. Fork the thread when it is done.";

impl Demo {
    /// Applies a change to the stored conversation and sends it.
    pub(super) fn change(&self, id: &ThreadId, change: ThreadChange) {
        let seq = {
            let mut views = self.views.borrow_mut();
            let Some(view) = views.get_mut(id) else {
                return;
            };
            view.seq += 1;
            record(view, &change);
            view.seq
        };
        let thread_id = id.clone();
        self.publish(ServerFrame::Thread {
            thread_id,
            seq,
            change,
        });
    }

    fn after(
        self: &Rc<Self>,
        wait: Duration,
        run: impl FnOnce(&Rc<Self>, ThreadId) + 'static,
        id: &ThreadId,
    ) {
        let (demo, id) = (self.clone(), id.clone());
        set_timeout(move || run(&demo, id), wait);
    }

    pub(super) fn open_view(&self, thread: &Thread) {
        self.views
            .borrow_mut()
            .entry(thread.id.clone())
            .or_insert_with(|| views::view(now(), thread.clone()));
    }

    pub(super) fn create(
        self: &Rc<Self>,
        now: Millis,
        call: ThreadCreate,
        place: Option<Workspace>,
    ) -> Thread {
        let id = self.unique("new");
        let text = call.message.as_ref().map_or("", |m| m.text.as_str());
        let title = match text {
            "" => "New thread".into(),
            text => crate::thread_actions::shorten(text, 60),
        };
        let mut thread = threads::thread(now, &id, call.project_id.as_str(), &title);
        thread.config = call.config;
        thread.workspace.kind = call.workspace;
        let scratch = super::data::scratch();
        if let Some(place) = place {
            thread.workspace = place;
        } else if thread.project_id == scratch.id {
            thread.workspace.path = format!("{}/{id}", scratch.path);
            thread.workspace.branch = None;
            thread.workspace.base_branch = None;
        }
        self.start_thread(thread.clone(), Vec::new(), Vec::new());
        if !text.is_empty() {
            self.reply_to(&thread.id, views::user(text));
        }
        self.thread(&thread.id).unwrap_or(thread)
    }

    pub(super) fn start_thread(&self, thread: Thread, turns: Vec<Turn>, items: Vec<Item>) {
        self.save_thread(thread.clone());
        let view = ThreadView {
            turns,
            items,
            ..views::empty(thread)
        };
        self.views.borrow_mut().insert(view.thread.id.clone(), view);
    }

    pub(super) fn subscribe(self: &Rc<Self>, id: &ThreadId) -> Answer {
        let thread = self.thread(id)?;
        let known = self.views.borrow().contains_key(id);
        self.open_view(&thread);
        if !known && id.as_str() == threads::STREAMING {
            self.after(
                LATENCY * 4,
                |demo, id| demo.reply_to(&id, views::user("Go on with the fix.")),
                id,
            );
        }
        let mut views = self.views.borrow_mut();
        let view = views.get_mut(id).ok_or_else(|| missing("thread"))?;
        view.thread = thread;
        ok(&*view)
    }

    pub(super) fn move_thread(&self, id: &ThreadId, project: &ProjectId) -> Answer {
        let project = untrack(|| self.app.shell.project(project));
        let project = project.ok_or_else(|| missing("project"))?;
        self.edit_thread(id, |thread| {
            thread.project_id = project.id;
            thread.workspace = Workspace {
                kind: WorkspaceKind::Local,
                path: project.path,
                branch: project.default_branch.clone(),
                base_branch: project.default_branch,
                borrowed: false,
            };
        })
    }

    pub(super) fn project_from(&self, id: &ThreadId) -> Answer {
        let thread = self.thread(id)?;
        let project = Project {
            path: thread.workspace.path,
            is_git: false,
            default_branch: None,
            ..super::data::project(id.as_str(), &thread.title, 9)
        };
        self.shell(ShellChange::Project {
            project: project.clone(),
        });
        self.edit_thread(id, |thread| thread.project_id = project.id.clone())?;
        ok(project)
    }

    pub(super) fn retitle(&self, id: &ThreadId) -> Answer {
        self.open_view(&self.thread(id)?);
        let said = self.views.borrow().get(id).and_then(|view| {
            view.items.iter().rev().find_map(|item| match &item.body {
                ItemBody::User { text, .. } => Some(text.clone()),
                _ => None,
            })
        });
        let said = said.ok_or_else(|| {
            conflict("Nothing was said in this thread yet, so it cannot be named after it.")
        })?;
        let title = crate::thread_actions::shorten(&said, 60);
        self.edit_thread(id, |thread| thread.title = title)
    }

    pub(super) fn fork(&self, now: Millis, id: &ThreadId, turn: &TurnId) -> Answer {
        let source = self.thread(id)?;
        self.open_view(&source);
        let (mut turns, mut items) = {
            let views = self.views.borrow();
            let view = views.get(id).ok_or_else(|| missing("thread"))?;
            (view.turns.clone(), view.items.clone())
        };
        let last = turns.iter().find(|known| known.id == *turn);
        let last = last.ok_or_else(|| missing("message"))?.clone();
        if last.status == TurnStatus::Running {
            return Err(conflict(FORK_WHILE_BUSY));
        }
        turns.retain(|known| known.ordinal <= last.ordinal);
        items.retain(|item| turns.iter().any(|t| item.turn_id.as_ref() == Some(&t.id)));
        // Background work goes on in the original only.
        for item in items.iter_mut().filter(|item| item.body.is_open()) {
            item.close(now);
        }
        let mut fork = Thread::new(
            self.unique("fork").into(),
            source.project_id.clone(),
            format!("{} (fork)", source.title.trim_end_matches(" (fork)")),
            source.config.clone().for_another_thread(),
            source.workspace.clone(),
            now,
        );
        fork.origin = Some(ThreadOrigin {
            kind: OriginKind::Fork,
            thread_id: Some(source.id),
        });
        for turn in &mut turns {
            turn.thread_id = fork.id.clone();
            turn.checkpoint = Checkpoint::Unavailable;
        }
        self.start_thread(fork.clone(), turns, items);
        ok(fork)
    }

    /// A conversation beside a thread. Nothing is added to the thread.
    pub(super) fn side(
        self: &Rc<Self>,
        now: Millis,
        id: &ThreadId,
        message: Option<MessageInput>,
    ) -> Answer {
        let main = self.thread(id)?;
        if main.is_side() {
            return Err(conflict(SIDE_OF_A_SIDE));
        }
        let asked = message.as_ref().map(|message| message.text.trim());
        let title = asked.filter(|asked| !asked.is_empty());
        let mut side = Thread::new(
            self.unique("side").into(),
            main.project_id.clone(),
            title.unwrap_or("Side conversation"),
            main.config.clone().for_another_thread(),
            main.workspace.clone(),
            now,
        );
        side.origin = Some(ThreadOrigin {
            kind: OriginKind::Side,
            thread_id: Some(main.id),
        });
        let side_id = side.id.clone();
        self.start_thread(side, Vec::new(), Vec::new());
        if let Some(message) = message {
            self.send(&side_id, message, Delivery::Queue)?;
        }
        ok(self.thread(&side_id)?)
    }

    /// The side conversations of a thread.
    pub(super) fn sides(&self, id: &ThreadId) -> Vec<ThreadId> {
        let views = self.views.borrow();
        let ours = views
            .values()
            .filter(|view| view.thread.beside() == Some(id));
        ours.map(|view| view.thread.id.clone()).collect()
    }

    pub(super) fn running_turn(&self, id: &ThreadId) -> Option<Turn> {
        let views = self.views.borrow();
        let turns = &views.get(id)?.turns;
        let running = |turn: &&Turn| turn.status == TurnStatus::Running;
        turns.iter().rev().find(running).cloned()
    }

    /// Adds a row at the end of the running turn.
    pub(super) fn add_row(&self, id: &ThreadId, turn: &TurnId, body: ItemBody) -> ItemId {
        let last = self
            .views
            .borrow()
            .get(id)
            .and_then(|view| view.items.iter().map(|item| item.ordinal).max());
        let item = views::item(turn, last.unwrap_or(0) + 1, now(), body);
        let item_id = item.id.clone();
        self.change(id, ThreadChange::Item { item });
        item_id
    }

    pub(super) fn send(
        self: &Rc<Self>,
        id: &ThreadId,
        message: MessageInput,
        delivery: Delivery,
    ) -> Answer {
        let thread = self.thread(id)?;
        self.open_view(&thread);
        match self.running_turn(id) {
            None => self.reply_to(id, views::opening(&message.text, message.fresh)),
            Some(turn) if delivery == Delivery::Steer => {
                let body = views::message(&message.text, MessageState::Read);
                self.add_row(id, &turn.id, body);
                self.answer_visitor(id, &turn.id);
            }
            Some(_) => {
                let queued = QueuedMessage {
                    comments: message.comments,
                    fresh: message.fresh,
                    ..views::queued(&self.unique("queued"), &message.text, now())
                };
                return self.edit_queue(id, |queue| {
                    queue.push(queued);
                    Ok(())
                });
            }
        }
        ok(())
    }

    pub(super) fn edit_queue(
        &self,
        id: &ThreadId,
        edit: impl FnOnce(&mut Vec<QueuedMessage>) -> Result<(), RpcError>,
    ) -> Answer {
        let queue = self.views.borrow().get(id).map(|view| view.queue.clone());
        let mut queue = queue.ok_or_else(|| missing("thread"))?;
        edit(&mut queue)?;
        let empty = queue.is_empty();
        self.change(id, ThreadChange::Queue { queue });
        if empty && self.thread(id)?.queue_paused {
            self.edit_thread(id, |thread| thread.queue_paused = false)?;
        }
        ok(())
    }

    pub(super) fn send_now(self: &Rc<Self>, id: &ThreadId, queued: &QueuedId) -> Answer {
        let mut sent = None;
        self.edit_queue(id, |queue| {
            sent = Some(take(queue, queued)?);
            Ok(())
        })?;
        match sent {
            Some(sent) => self.send(id, MessageInput::from(&sent), Delivery::Steer),
            None => ok(()),
        }
    }

    pub(super) fn resume(self: &Rc<Self>, id: &ThreadId) -> Answer {
        self.edit_thread(id, |thread| thread.queue_paused = false)?;
        if self.running_turn(id).is_none() {
            self.send_next(id);
        }
        ok(())
    }

    /// Starts a turn with the first message of the queue.
    pub(super) fn send_next(self: &Rc<Self>, id: &ThreadId) {
        let queue = self.views.borrow().get(id).map(|view| view.queue.clone());
        let Some((next, rest)) = queue.as_deref().and_then(<[_]>::split_first) else {
            return;
        };
        let queue = rest.to_vec();
        self.change(id, ThreadChange::Queue { queue });
        self.reply_to(id, views::opening(&next.text, next.fresh));
    }

    /// Starts a turn that answers.
    fn reply_to(self: &Rc<Self>, id: &ThreadId, said: ItemBody) {
        let Some(turn) = self.open_turn(id, said) else {
            return;
        };
        if !self.answer_and_end(id, &turn) {
            self.speak(id, turn);
        }
    }

    pub(super) fn open_turn(&self, id: &ThreadId, said: ItemBody) -> Option<TurnId> {
        let now = now();
        let turns = self.views.borrow().get(id).map(|view| view.turns.len());
        let ordinal = turns? as u32 + 1;
        let mut turn = views::turn(&self.unique("turn"), id, ordinal, now);
        let turn_id = turn.id.clone();
        // It only fails for a thread deleted meanwhile, and then nobody looks.
        let _ = self.edit_thread(id, |thread| {
            thread.come_back(now);
            thread.status = ThreadStatus::Running;
            thread.reason = None;
            thread.last_activity_at = now;
            thread.turn_started_at = Some(now);
            thread.last_user_message_at = Some(now);
            turn.config = thread.config.clone();
        });
        self.change(id, ThreadChange::Turn { turn });
        self.add_row(id, &turn_id, said);
        Some(turn_id)
    }

    /// Writes [`views::PROSE`] word by word, and ends the turn.
    fn speak(self: &Rc<Self>, id: &ThreadId, turn: TurnId) {
        let item_id = self.add_row(id, &turn, views::assistant("", true));
        let words: Vec<String> = views::PROSE
            .split_inclusive(' ')
            .map(str::to_owned)
            .collect();
        self.write(id, turn, item_id, words.into_iter());
    }

    fn write(
        self: &Rc<Self>,
        id: &ThreadId,
        turn: TurnId,
        item_id: ItemId,
        mut words: std::vec::IntoIter<String>,
    ) {
        if self.running_turn(id).is_none_or(|open| open.id != turn) {
            return;
        }
        let Some(text) = words.next() else {
            self.end_turn(id, TurnStatus::Completed);
            self.send_next(id);
            return;
        };
        let change = ThreadChange::Append {
            item_id: item_id.clone(),
            text,
        };
        self.change(id, change);
        self.after(
            WORD,
            move |demo, id| demo.write(&id, turn, item_id, words),
            id,
        );
    }

    /// Ends the running turn, and what is still open in the conversation.
    pub(super) fn end_turn(&self, id: &ThreadId, status: TurnStatus) {
        let now = now();
        let open = |item: &&Item| item.body.is_open();
        let left: Vec<Item> = match self.views.borrow().get(id) {
            Some(view) => view.items.iter().filter(open).cloned().collect(),
            None => return,
        };
        for mut item in left {
            item.close(now);
            self.change(id, ThreadChange::Item { item });
        }
        let ended = self.running_turn(id).map(|mut turn| {
            views::finish(&mut turn, now);
            turn.status = status;
            if let Some((files, additions, deletions)) = self.crew_diff(id).map(|d| d.totals()) {
                turn.checkpoint = Checkpoint::Ready {
                    files,
                    additions,
                    deletions,
                };
            }
            self.change(id, ThreadChange::Turn { turn });
        });
        let _ = self.edit_thread(id, |thread| {
            thread.status = ThreadStatus::Idle;
            thread.reason = None;
            thread.subagent_count = 0;
            thread.last_activity_at = now;
            if ended.is_some() {
                thread.last_turn_ended_at = Some(now);
                thread.last_turn_outcome = Some(match status {
                    TurnStatus::Completed => TurnOutcome::Completed,
                    TurnStatus::Failed => TurnOutcome::Failed,
                    TurnStatus::Running | TurnStatus::Interrupted | TurnStatus::Unknown => {
                        TurnOutcome::Interrupted
                    }
                });
            }
        });
    }

    pub(super) fn interrupt(self: &Rc<Self>, id: &ThreadId) -> Answer {
        self.open_view(&self.thread(id)?);
        let (requests, waiting) = {
            let views = self.views.borrow();
            let view = views.get(id).ok_or_else(|| missing("thread"))?;
            let requests: Vec<RequestId> = view.requests.iter().map(|r| r.id.clone()).collect();
            (requests, !view.queue.is_empty())
        };
        for request in requests {
            self.change(id, ThreadChange::RequestClosed { id: request });
        }
        self.end_turn(id, TurnStatus::Interrupted);
        self.edit_thread(id, |thread| {
            thread.queue_paused = waiting;
            thread.see(now());
        })?;
        self.stopped(id);
        ok(())
    }

    pub(super) fn respond(
        self: &Rc<Self>,
        id: &ThreadId,
        request: &RequestId,
        answer: RequestAnswer,
    ) -> Answer {
        let asked = self.views.borrow().get(id).and_then(|view| {
            let known = view.requests.iter().find(|known| known.id == *request);
            known.cloned()
        });
        let asked = asked.ok_or_else(|| missing("question"))?;
        let closed = ThreadChange::RequestClosed {
            id: request.clone(),
        };
        self.change(id, closed);
        let denied = matches!(answer, RequestAnswer::Deny { .. });
        if let RequestBody::Questions { questions } = asked.body {
            let answers = match &answer {
                RequestAnswer::Answers { answers } => answers.clone(),
                _ => Default::default(),
            };
            let body = ItemBody::Answered { questions, answers };
            self.add_row(id, &asked.turn_id, body);
        } else if let Some(item) = asked.item_id {
            self.end_tool(id, &item, denied);
        }
        self.edit_thread(id, |thread| thread.status = ThreadStatus::Running)?;
        let went_on = {
            let views = self.views.borrow();
            views
                .get(id)
                .and_then(|view| super::members::answered(view, request))
        };
        match went_on {
            Some(crew) => self.change(id, ThreadChange::Crew { crew }),
            None if self.go_on(id, denied) => {}
            None => self.speak(id, asked.turn_id),
        }
        ok(())
    }

    pub(super) fn stop_crew(&self, id: &ThreadId, who: &CrewId) -> Answer {
        let stopped = {
            let views = self.views.borrow();
            views
                .get(id)
                .and_then(|view| super::members::stopped(view, who, now()))
        };
        let crew = stopped.ok_or_else(|| missing("agent"))?;
        self.change(id, ThreadChange::Crew { crew });
        ok(())
    }

    pub(super) fn end_tool(&self, id: &ThreadId, item: &ItemId, denied: bool) {
        let known = self.views.borrow().get(id).and_then(|view| {
            let known = view.items.iter().find(|known| known.id == *item);
            known.cloned()
        });
        let Some(mut item) = known else { return };
        item.close(now());
        if let ItemBody::Tool(call) = &mut item.body
            && !denied
        {
            call.status = ToolStatus::Completed;
            call.exit_code = Some(0);
        }
        self.change(id, ThreadChange::Item { item });
    }

    pub(super) fn revert(&self, id: &ThreadId, turn: &TurnId) -> Answer {
        if self.running_turn(id).is_some() {
            return Err(conflict(REVERT_WHILE_BUSY));
        }
        let (turns, items, last) = {
            let views = self.views.borrow();
            let view = views.get(id).ok_or_else(|| missing("thread"))?;
            let first = view.turns.iter().find(|known| known.id == *turn);
            let first = first.ok_or_else(|| missing("message"))?.ordinal;
            let (gone, kept): (Vec<&Turn>, Vec<&Turn>) =
                view.turns.iter().partition(|known| known.ordinal >= first);
            let gone: Vec<TurnId> = gone.iter().map(|turn| turn.id.clone()).collect();
            let items = view.items.iter();
            let items =
                items.filter(|item| item.turn_id.as_ref().is_some_and(|t| gone.contains(t)));
            let items: Vec<ItemId> = items.map(|item| item.id.clone()).collect();
            (gone, items, kept.last().map(|turn| (*turn).clone()))
        };
        self.change(id, ThreadChange::ItemsRemoved { ids: items });
        self.change(id, ThreadChange::TurnsRemoved { ids: turns });
        self.edit_thread(id, |thread| {
            thread.status = ThreadStatus::Idle;
            thread.reason = None;
            thread.turn_started_at = last.as_ref().map(|turn| turn.started_at);
            thread.last_turn_ended_at = last.as_ref().and_then(|turn| turn.ended_at);
            thread.last_turn_outcome = last.is_some().then_some(TurnOutcome::Completed);
        })?;
        ok(())
    }
}

/// Keeps the stored conversation in step, for the next subscription.
fn record(view: &mut ThreadView, change: &ThreadChange) {
    match change {
        ThreadChange::Turn { turn } => {
            view.turns.retain(|known| known.id != turn.id);
            view.turns.push(turn.clone());
            view.turns.sort_by_key(|turn| turn.ordinal);
        }
        ThreadChange::Item { item } => {
            view.items.retain(|known| known.id != item.id);
            view.items.push(item.clone());
            view.items.sort_by_key(|item| item.ordinal);
        }
        ThreadChange::Append { item_id, text } => {
            let item = view.items.iter_mut().find(|known| known.id == *item_id);
            if let Some(shown) = item.and_then(|item| item.body.text_mut()) {
                shown.push_str(text);
            }
        }
        ThreadChange::Request { request } => view.requests.push(request.clone()),
        ThreadChange::RequestClosed { id } => view.requests.retain(|known| known.id != *id),
        ThreadChange::ItemsRemoved { ids } => {
            view.items.retain(|item| !ids.contains(&item.id));
            view.crew.forget(ids);
        }
        ThreadChange::TurnsRemoved { ids } => view.turns.retain(|turn| !ids.contains(&turn.id)),
        ThreadChange::Queue { queue } => view.queue.clone_from(queue),
        ThreadChange::Crew { crew } => view.crew.apply(crew.clone()),
        ThreadChange::Unknown => {}
    }
}
