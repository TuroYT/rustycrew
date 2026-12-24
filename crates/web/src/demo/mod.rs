//! A pretend server, for looking at screens without one. Debug builds only: open the
//! page with `?demo=1`.

mod data;
mod repo;
mod talk;
mod threads;
mod views;

use crate::app::App;
use crate::clock::now;
use crate::net::{greet, receive};
use base64::{Engine, engine::general_purpose::STANDARD};
use leptos::prelude::*;
use rustycrew_proto::rpc::*;
use rustycrew_proto::*;
use serde::Serialize;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// Slow enough to see loading states.
const LATENCY: Duration = Duration::from_millis(80);
const WORD: Duration = Duration::from_millis(45);

type Answer = Result<Value, RpcError>;

pub fn start(app: App) {
    let demo = Rc::new(Demo {
        app,
        views: RefCell::default(),
        output: RefCell::default(),
        git: RefCell::new(repo::git_status()),
        last_id: Cell::new(0),
    });
    let mut hello = data::hello(now());
    if is_fresh() {
        hello.projects.clear();
        hello.threads.clear();
        hello.schedules.clear();
    }
    greet(app, hello);
    app.net.start_demo(move |call, reply| {
        let demo = demo.clone();
        set_timeout(move || reply(demo.answer(call)), LATENCY);
    });
}

/// `&fresh=1` in the address shows the first visit: agents, and nothing else yet.
fn is_fresh() -> bool {
    let query = window().location().search().unwrap_or_default();
    query.contains("fresh=1")
}

struct Demo {
    app: App,
    views: RefCell<HashMap<ThreadId, ThreadView>>,
    /// Everything a terminal printed.
    output: RefCell<HashMap<TerminalId, Vec<u8>>>,
    /// One repository for every thread.
    git: RefCell<GitStatus>,
    last_id: Cell<u32>,
}

fn ok(value: impl Serialize) -> Answer {
    serde_json::to_value(value)
        .map_err(|error| RpcError::new(ErrorCode::Internal, error.to_string()))
}

fn missing(what: &str) -> RpcError {
    RpcError::new(
        ErrorCode::NotFound,
        format!("This {what} no longer exists."),
    )
}

fn conflict(message: &str) -> RpcError {
    RpcError::new(ErrorCode::Conflict, message)
}

impl Demo {
    fn unique(&self, prefix: &str) -> String {
        self.last_id.set(self.last_id.get() + 1);
        format!("{prefix}-{}", self.last_id.get())
    }

    fn shell(&self, change: ShellChange) {
        receive(self.app, ServerFrame::Shell { change });
    }

    fn thread(&self, id: &ThreadId) -> Result<Thread, RpcError> {
        self.app
            .shell
            .thread_untracked(id)
            .ok_or_else(|| missing("thread"))
    }

    fn save_thread(&self, thread: Thread) {
        self.shell(ShellChange::Thread { thread });
    }

    fn edit_thread(&self, id: &ThreadId, edit: impl FnOnce(&mut Thread)) -> Answer {
        let mut thread = self.thread(id)?;
        edit(&mut thread);
        self.save_thread(thread.clone());
        ok(thread)
    }

    fn answer(self: &Rc<Self>, call: Call) -> Answer {
        let now = now();
        match call {
            Call::Ping(_)
            | Call::ThreadUnsubscribe(_)
            | Call::TerminalDetach(_)
            | Call::TerminalResize(_)
            | Call::SessionRestart(_)
            | Call::EditorOpen(_) => ok(()),
            Call::FoldersBrowse(call) => ok(data::folders(call.path.as_deref())),
            Call::ProjectAdd(call) => self.add_project(&call.path),
            Call::ProjectCreate(call) => {
                self.add_project(&format!("{}/{}", call.parent, call.name))
            }
            Call::ProjectClone(call) => self.add_project(&call.url),
            Call::ProjectUpdate(call) => {
                self.shell(ShellChange::Project {
                    project: call.project.clone(),
                });
                ok(call.project)
            }
            Call::ProjectRemove(call) => {
                self.shell(ShellChange::ProjectRemoved { id: call.id });
                ok(())
            }
            Call::ProjectReorder(call) => {
                for (position, id) in (0..).zip(call.ids) {
                    if let Some(mut project) = untrack(|| self.app.shell.project(&id)) {
                        project.position = position;
                        self.shell(ShellChange::Project { project });
                    }
                }
                ok(())
            }
            Call::ProjectsScan(_) => ok(data::repositories(now)),

            Call::ThreadCreate(call) => ok(self.create(now, call)),
            Call::ThreadUpdate(call) => self.update(now, &call.id, call.patch),
            Call::ThreadVisit(call) => self.edit_thread(&call.id, |thread| thread.see(now)),
            Call::ThreadReorder(call) => self.reorder(now, call),
            Call::ThreadRetitle(call) => self.retitle(&call.id),
            Call::ThreadFork(call) => self.fork(now, &call.id, &call.turn_id),
            Call::ThreadDelete(call) => {
                self.shell(ShellChange::ThreadRemoved { id: call.id });
                ok(())
            }
            Call::ThreadsArchived(_) => ok(threads::archived(now)),
            Call::ThreadsSearch(call) => ok(self.search(&call.query, call.limit)),
            Call::ThreadSubscribe(call) => self.subscribe(&call.id),
            Call::ItemsBefore(_) => ok(ItemPage {
                items: Vec::new(),
                has_older: false,
            }),

            Call::MessageSend(call) => self.send(&call.thread_id, call.message, call.delivery),
            Call::TurnInterrupt(call) => self.interrupt(&call.thread_id),
            Call::RequestRespond(call) => {
                self.respond(&call.thread_id, &call.request_id, call.answer)
            }
            Call::ThreadRevert(call) => self.revert(&call.thread_id, &call.turn_id),
            Call::QueueEdit(call) => {
                self.edit_queue(&call.thread_id, |queue| edit(queue, &call.id, call.message))
            }
            Call::QueueMove(call) => self.edit_queue(&call.thread_id, |queue| {
                move_before(queue, &call.id, call.before.as_ref())
            }),
            Call::QueueRemove(call) => {
                self.edit_queue(&call.thread_id, |queue| take(queue, &call.id).map(|_| ()))
            }
            Call::QueueSendNow(call) => self.send_now(&call.thread_id, &call.id),
            Call::QueueResume(call) => self.resume(&call.thread_id),

            Call::GitStatusGet(_) => ok(&*self.git.borrow()),
            Call::GitDiffGet(_) => ok(repo::diff()),
            Call::GitTotals(call) => ok(repo::totals(call.base)),
            Call::GitFileLines(call) => ok(repo::lines(call.from, call.to)),
            Call::GitCommits(_) => ok(repo::commits(now)),
            Call::GitBranches(call) => ok(repo::branches(now, &call.query)),
            Call::GitDraftMessage(_) => ok("fix: read the cookie before the token"),
            Call::GitSwitch(call) => self.edit_git(|git| {
                git.branch = Some(call.branch);
                git.pr = None;
            }),
            Call::GitDiscard(call) => self.edit_git(|git| {
                git.files.retain(|file| !call.paths.contains(&file.path));
            }),
            Call::GitPush(_) => self.edit_git(|git| git.ahead = 0),
            Call::GitPull(_) => self.edit_git(|git| git.behind = 0),
            Call::GitCommit(call) => {
                self.edit_git(|git| {
                    git.files.retain(|file| {
                        call.paths
                            .as_ref()
                            .is_some_and(|paths| !paths.contains(&file.path))
                    });
                    git.ahead += 1;
                    git.ahead_of_default += 1;
                })?;
                ok(repo::commit(now, &call.message))
            }
            Call::GitCancel(_) => ok(false),
            Call::PrDraft(_) => ok(repo::pull_request_text()),
            Call::PrCreate(call) => self.open_pull_request(&call.thread_id, call.text, call.draft),
            Call::PrRefresh(_) => ok(&self.git.borrow().pr),
            Call::PrDetailGet(_) => {
                let pr = self.git.borrow().pr.clone();
                ok(pr.map(|pr| repo::pull_request_detail(now, pr)))
            }
            Call::PrSearch(call) => ok(repo::pull_requests(now, &call.query)),

            Call::FilesList(call) => ok(repo::list(&call.path)),
            Call::FilesSearch(call) => {
                let found =
                    crate::fuzzy::rank(&call.query, repo::FILES, |file| (**file).to_owned());
                ok(found.into_iter().map(|(file, _)| *file).collect::<Vec<_>>())
            }
            Call::FilesGrep(call) => ok(repo::grep(&call.query, call.case_sensitive)),
            Call::FileRead(call) => ok(FileContent::Text {
                text: repo::text(&call.path),
                version: "1".into(),
                truncated: false,
            }),
            Call::FileWrite(_) => ok("2"),
            Call::EditorsList(_) => ok(data::editors()),
            Call::SkillsList(_) => ok(data::skills()),

            Call::TerminalList(call) => {
                let mut terminals = self.app.shell.terminals.get_untracked();
                terminals.retain(|t| call.thread_id.is_none() || t.thread_id == call.thread_id);
                ok(terminals)
            }
            Call::TerminalOpen(call) => {
                let id = self.unique("term");
                let title = call.command.unwrap_or_else(|| "zsh".into());
                let terminal = TerminalInfo {
                    thread_id: call.thread_id,
                    ..data::terminal(now, &id, call.project_id.as_str(), &title)
                };
                self.shell(ShellChange::Terminal {
                    terminal: terminal.clone(),
                });
                ok(terminal)
            }
            Call::TerminalAttach(call) => self.attach(&call.id),
            Call::TerminalInput(call) => {
                let typed = STANDARD.decode(call.data).unwrap_or_default();
                self.print(&call.id, &typed.iter().flat_map(echo).collect::<Vec<_>>());
                ok(())
            }
            Call::TerminalClose(call) => {
                self.shell(ShellChange::TerminalRemoved { id: call.id });
                ok(())
            }

            Call::ScheduleSave(call) => self.save_schedule(now, call),
            Call::ScheduleDelete(call) => {
                self.edit_schedules(|list| list.retain(|known| known.id != call.id));
                ok(())
            }
            Call::ScheduleRunNow(call) => self.run_schedule(now, &call.id),

            Call::SettingsSave(call) => {
                self.shell(ShellChange::Settings {
                    settings: call.settings.clone(),
                });
                ok(call.settings)
            }
            Call::AgentsRefresh(_) => ok(self.app.shell.agents.get_untracked()),
            Call::UsageGet(_) => ok(data::usage(now)),
            Call::DevicesList(_) => ok(data::devices(now)),
            Call::DevicesStatus(_) => ok(data::device_status(&data::devices(now))),
            Call::PairingCreate(call) => ok(data::pairing(now, &call.origin)),
            Call::ServerAddresses(_) => ok(["http://127.0.0.1:4577", "http://192.168.1.4:4577"]),
            Call::DeviceRevoke(_) => Err(conflict("The demo keeps its devices.")),
        }
    }

    fn add_project(&self, path: &str) -> Answer {
        let name = path
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(path);
        let name = name.trim_end_matches(".git");
        let position = self.app.shell.projects.with_untracked(Vec::len) as i64 + 1;
        let project = data::project(name, name, position);
        self.shell(ShellChange::Project {
            project: project.clone(),
        });
        ok(project)
    }

    /// Finds threads by title, and what was said in two of them.
    fn search(&self, query: &str, limit: u32) -> Vec<SearchHit> {
        let wanted = query.trim().to_lowercase();
        if wanted.is_empty() {
            return Vec::new();
        }
        let hit = |thread: &Thread, snippet, message| SearchHit {
            thread_id: thread.id.clone(),
            title: thread.title.clone(),
            project_id: thread.project_id.clone(),
            snippet,
            message,
        };
        let all = self.threads();
        let mut hits: Vec<SearchHit> = all
            .iter()
            .filter(|thread| thread.archived_at.is_none())
            .filter(|thread| thread.title.to_lowercase().contains(&wanted))
            .map(|thread| hit(thread, String::new(), None))
            .collect();
        for thread in all
            .iter()
            .filter(|thread| ["review", "plain"].contains(&thread.id.as_str()))
        {
            self.open_view(thread);
            let views = self.views.borrow();
            let items = views.get(&thread.id).into_iter().flat_map(|v| &v.items);
            hits.extend(items.filter_map(|item| {
                let (role, text) = match &item.body {
                    ItemBody::User { text, .. } => (MessageRole::User, text),
                    ItemBody::Assistant { text, .. } => (MessageRole::Assistant, text),
                    _ => return None,
                };
                let line = text.lines().find(|l| l.to_lowercase().contains(&wanted))?;
                let message = MessageHit {
                    item_id: item.id.clone(),
                    ordinal: item.ordinal,
                    role,
                    created_at: item.created_at,
                };
                Some(hit(thread, line.to_owned(), Some(message)))
            }));
        }
        hits.truncate(limit as usize);
        hits
    }

    fn threads(&self) -> Vec<Thread> {
        let threads = self.app.shell.threads.get_untracked();
        threads.values().map(|t| t.get_untracked()).collect()
    }

    fn update(&self, now: Millis, id: &ThreadId, mut patch: ThreadPatch) -> Answer {
        let mut thread = self.thread(id)?;
        let queued = self.views.borrow().get(id).map_or(0, |v| v.queue.len());
        let background = match thread.reason {
            Some(StatusReason::Background { count }) => count,
            _ => 0,
        };
        thread.check_place(&patch, queued, background, now)?;
        thread.apply_place(&patch, now);
        thread.title = patch.title.take().unwrap_or(thread.title);
        thread.config = patch.config.take().unwrap_or(thread.config);
        self.save_thread(thread.clone());
        ok(thread)
    }

    fn reorder(&self, now: Millis, call: ThreadReorder) -> Answer {
        let (section, before) = (call.section, call.before.as_ref());
        let moved = arrange(&self.threads(), &call.id, section, before, now)
            .ok_or_else(|| conflict("The thread at that place has moved. Drop this one again."))?;
        for (id, key) in moved.others {
            self.edit_thread(&id, |thread| thread.put(section, key, now))?;
        }
        self.edit_thread(&call.id, |thread| thread.put(section, moved.key, now))
    }

    fn edit_git(&self, edit: impl FnOnce(&mut GitStatus)) -> Answer {
        let mut git = self.git.borrow_mut();
        edit(&mut git);
        ok(&*git)
    }

    fn open_pull_request(&self, id: &ThreadId, text: PrText, draft: bool) -> Answer {
        let pr = PullRequest {
            title: text.title,
            state: if draft { PrState::Draft } else { PrState::Open },
            checks: CheckState::Pending,
            ..repo::pull_request()
        };
        self.edit_git(|git| {
            git.ahead = 0;
            git.pr = Some(pr.clone());
        })?;
        self.edit_thread(id, |thread| thread.pull_request = Some(pr.clone()))?;
        ok(pr)
    }

    fn edit_schedules(&self, edit: impl FnOnce(&mut Vec<Schedule>)) {
        let mut schedules = self.app.shell.schedules.get_untracked();
        edit(&mut schedules);
        self.shell(ShellChange::Schedules { schedules });
    }

    fn save_schedule(&self, now: Millis, call: ScheduleSave) -> Answer {
        let known = self.app.shell.schedules.get_untracked();
        let known = known.into_iter().find(|s| Some(&s.id) == call.id.as_ref());
        let next_run_at = call.spec.enabled.then_some(now + data::HOUR);
        let schedule = match known {
            Some(known) => Schedule {
                spec: call.spec,
                next_run_at,
                ..known
            },
            None => Schedule {
                id: self.unique("schedule").into(),
                spec: call.spec,
                next_run_at,
                last_run_at: None,
                last_thread_id: None,
                last_error: None,
                last_status: RunStatus::Never,
            },
        };
        self.edit_schedules(
            |list| match list.iter_mut().find(|known| known.id == schedule.id) {
                Some(known) => *known = schedule.clone(),
                None => list.push(schedule.clone()),
            },
        );
        ok(schedule)
    }

    fn run_schedule(self: &Rc<Self>, now: Millis, id: &ScheduleId) -> Answer {
        let schedules = self.app.shell.schedules.get_untracked();
        let schedule = schedules.into_iter().find(|known| known.id == *id);
        let spec = schedule.ok_or_else(|| missing("schedule"))?.spec;
        let message = MessageInput {
            text: spec.prompt,
            ..Default::default()
        };
        let thread_id = match spec.target {
            ScheduleTarget::Thread { thread_id } => {
                self.send(&thread_id, message, Delivery::Queue)?;
                thread_id
            }
            ScheduleTarget::NewThread {
                project_id,
                config,
                workspace,
            } => {
                let call = ThreadCreate {
                    project_id,
                    config,
                    workspace,
                    base_branch: None,
                    start_from_remote: false,
                    message: Some(message),
                };
                self.create(now, call).id
            }
        };
        self.edit_schedules(|list| {
            if let Some(known) = list.iter_mut().find(|known| known.id == *id) {
                known.last_run_at = Some(now);
                known.last_thread_id = Some(thread_id);
                known.last_status = RunStatus::Succeeded;
                known.last_error = None;
            }
        });
        ok(())
    }

    fn attach(&self, id: &TerminalId) -> Answer {
        let info = self
            .app
            .shell
            .terminals
            .with_untracked(|list| list.iter().find(|t| t.id == *id).cloned());
        let info = info.ok_or_else(|| missing("terminal"))?;
        let mut output = self.output.borrow_mut();
        let printed = output.entry(id.clone()).or_insert_with(|| {
            b"\x1b[1mworkshop\x1b[0m ~/code \x1b[32m$\x1b[0m cargo test\r\n\x1b[32mtest result: ok\x1b[0m. 9 passed; 0 failed\r\n$ ".to_vec()
        });
        ok(TerminalReplay {
            info,
            offset: 0,
            data: STANDARD.encode(printed),
        })
    }

    fn print(&self, id: &TerminalId, bytes: &[u8]) {
        let offset = {
            let mut output = self.output.borrow_mut();
            let printed = output.entry(id.clone()).or_default();
            let offset = printed.len() as u64;
            printed.extend_from_slice(bytes);
            offset
        };
        let event = TerminalEvent::Output {
            offset,
            data: STANDARD.encode(bytes),
        };
        receive(
            self.app,
            ServerFrame::Terminal {
                terminal_id: id.clone(),
                event,
            },
        );
    }
}

/// What a terminal shows for a typed byte.
fn echo(byte: &u8) -> Vec<u8> {
    match byte {
        b'\r' => b"\r\n$ ".to_vec(),
        0x7f => b"\x08 \x08".to_vec(),
        other => vec![*other],
    }
}

fn take(queue: &mut Vec<QueuedMessage>, id: &QueuedId) -> Result<QueuedMessage, RpcError> {
    let index = queue.iter().position(|known| known.id == *id);
    index
        .map(|index| queue.remove(index))
        .ok_or_else(|| missing("message"))
}

fn move_before(
    queue: &mut Vec<QueuedMessage>,
    id: &QueuedId,
    before: Option<&QueuedId>,
) -> Result<(), RpcError> {
    if before == Some(id) {
        return Ok(());
    }
    let moved = match before {
        Some(before) if !queue.iter().any(|known| known.id == *before) => {
            return Err(missing("message"));
        }
        _ => take(queue, id)?,
    };
    let place = before.and_then(|before| queue.iter().position(|known| known.id == *before));
    queue.insert(place.unwrap_or(queue.len()), moved);
    Ok(())
}

/// Files can only be taken off: the demo stores no uploads.
fn edit(queue: &mut [QueuedMessage], id: &QueuedId, message: MessageInput) -> Result<(), RpcError> {
    let queued = queue.iter_mut().find(|known| known.id == *id);
    let queued = queued.ok_or_else(|| missing("message"))?;
    queued.text = message.text;
    queued.comments = message.comments;
    queued
        .attachments
        .retain(|known| message.attachments.contains(&known.id));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue() -> Vec<QueuedMessage> {
        ["a", "b", "c"].map(|id| views::queued(id, id, 0)).into()
    }

    fn ids(queue: &[QueuedMessage]) -> String {
        queue.iter().map(|queued| queued.id.as_str()).collect()
    }

    #[test]
    fn queued_messages_move_right_before_another() {
        for (id, before, expected) in [
            ("a", None, "bca"),
            ("c", Some("a"), "cab"),
            ("a", Some("c"), "bac"),
            ("b", Some("b"), "abc"),
            ("a", Some("b"), "abc"),
        ] {
            let mut queue = queue();
            move_before(&mut queue, &id.into(), before.map(Into::into).as_ref()).unwrap();
            assert_eq!(ids(&queue), expected, "{id} before {before:?}");
        }
        for (id, before) in [("x", Some("a")), ("a", Some("x"))] {
            let mut queue = queue();
            assert!(move_before(&mut queue, &id.into(), before.map(Into::into).as_ref()).is_err());
            assert_eq!(ids(&queue), "abc", "nothing is lost");
        }
    }

    #[test]
    fn a_queued_message_is_taken_or_edited_by_id() {
        let mut queue = queue();
        assert_eq!(take(&mut queue, &"b".into()).unwrap().text, "b");
        assert!(take(&mut queue, &"b".into()).is_err());
        let message = MessageInput {
            text: "new".into(),
            ..Default::default()
        };
        edit(&mut queue, &"c".into(), message).unwrap();
        assert_eq!((ids(&queue), queue[1].text.as_str()), ("ac".into(), "new"));
    }
}
