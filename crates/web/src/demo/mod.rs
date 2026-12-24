//! A pretend server, for looking at screens without one. Debug builds only: open the
//! page with `?demo=1`.

mod data;

use crate::app::App;
use crate::clock::now;
use crate::net::{greet, receive};
use base64::{Engine, engine::general_purpose::STANDARD};
use leptos::prelude::*;
use rustycrew_proto::rpc::{Call, ItemPage, SearchHit, TerminalReplay, ThreadPatch};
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
        last_id: Cell::new(0),
    });
    greet(app, data::hello(now()));
    app.net.start_demo(move |call, reply| {
        let demo = demo.clone();
        set_timeout(move || reply(demo.answer(call)), LATENCY);
    });
}

struct Demo {
    app: App,
    views: RefCell<HashMap<ThreadId, ThreadView>>,
    /// Everything a terminal printed.
    output: RefCell<HashMap<TerminalId, Vec<u8>>>,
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

    fn edit_thread(&self, id: &ThreadId, edit: impl FnOnce(&mut Thread)) -> Answer {
        let mut thread = self.thread(id)?;
        edit(&mut thread);
        self.shell(ShellChange::Thread {
            thread: thread.clone(),
        });
        ok(thread)
    }

    /// Applies a change to the stored conversation and sends it.
    fn change(&self, id: &ThreadId, change: ThreadChange) {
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
        receive(
            self.app,
            ServerFrame::Thread {
                thread_id,
                seq,
                change,
            },
        );
    }

    fn answer(self: &Rc<Self>, call: Call) -> Answer {
        let now = now();
        match call {
            Call::Ping(_)
            | Call::ThreadUnsubscribe(_)
            | Call::TerminalDetach(_)
            | Call::TerminalResize(_) => ok(()),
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
            Call::ThreadCreate(call) => {
                let id = self.unique("new");
                let title = call
                    .message
                    .as_ref()
                    .map_or("New thread", |m| m.text.as_str());
                let title = crate::thread_actions::shorten(title, 60);
                let mut thread = data::thread(now, &id, call.project_id.as_str(), &title);
                thread.config = call.config;
                thread.workspace.kind = call.workspace;
                self.shell(ShellChange::Thread {
                    thread: thread.clone(),
                });
                let mut view = data::view(now, thread.clone());
                view.turns.clear();
                view.items.clear();
                self.views.borrow_mut().insert(thread.id.clone(), view);
                if let Some(message) = call.message {
                    self.reply_to(&thread.id, &message.text);
                }
                ok(thread)
            }
            Call::ThreadUpdate(call) => {
                self.edit_thread(&call.id, |thread| apply_patch(thread, call.patch, now))
            }
            Call::ThreadVisit(call) => self.edit_thread(&call.id, |thread| {
                thread.last_visited_at = Some(now);
            }),
            Call::ThreadDelete(call) => {
                self.shell(ShellChange::ThreadRemoved { id: call.id });
                ok(())
            }
            Call::ThreadsArchived(_) => ok(data::archived(now)),
            Call::ThreadsSearch(call) => ok(self.search(&call.query)),
            Call::ThreadSubscribe(call) => self.subscribe(&call.id),
            Call::ItemsBefore(_) => ok(ItemPage {
                items: Vec::new(),
                has_older: false,
            }),
            Call::MessageSend(call) => {
                self.reply_to(&call.thread_id, &call.message.text);
                ok(())
            }
            Call::TurnInterrupt(call) => {
                self.end_turn(&call.thread_id, TurnStatus::Interrupted);
                ok(())
            }
            Call::RequestRespond(call) => {
                self.change(
                    &call.thread_id,
                    ThreadChange::RequestClosed {
                        id: call.request_id,
                    },
                );
                self.reply_to(&call.thread_id, "Go on.");
                ok(())
            }
            Call::QueueRemove(call) => {
                self.change(&call.thread_id, ThreadChange::Queue { queue: Vec::new() });
                ok(())
            }
            Call::GitStatusGet(_) => ok(data::git_status()),
            Call::GitDiffGet(_) => ok(data::diff()),
            Call::GitCommits(_) => ok(data::commits(now)),
            Call::GitBranches(_) => ok(data::branches(now)),
            Call::GitDraftMessage(_) => ok("fix: read the cookie before the token"),
            Call::FilesList(call) => ok(data::list(&call.path)),
            Call::FilesSearch(call) => {
                let found =
                    crate::fuzzy::rank(&call.query, data::FILES, |file| (**file).to_owned());
                ok(found.into_iter().map(|(file, _)| *file).collect::<Vec<_>>())
            }
            Call::FileRead(call) => ok(FileContent::Text {
                text: format!(
                    "// {}\nfn main() {{\n    println!(\"été 🦀\");\n}}\n",
                    call.path
                ),
                version: "1".into(),
                truncated: false,
            }),
            Call::FileWrite(_) => ok("2"),
            Call::TerminalOpen(call) => {
                let id = self.unique("term");
                let title = call.command.unwrap_or_else(|| "zsh".into());
                let terminal = data::terminal(now, &id, call.project_id.as_str(), &title);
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
            Call::SettingsSave(call) => {
                self.shell(ShellChange::Settings {
                    settings: call.settings.clone(),
                });
                ok(call.settings)
            }
            Call::AgentsRefresh(_) => ok(self.app.shell.agents.get_untracked()),
            Call::UsageGet(_) => ok(data::usage(now)),
            Call::DevicesList(_) => ok(data::devices(now)),
            Call::PairingCreate(call) => ok(data::pairing(now, &call.origin)),
            Call::ServerAddresses(_) => ok(["http://127.0.0.1:4577", "http://192.168.1.4:4577"]),
            other => Err(RpcError::new(
                ErrorCode::Conflict,
                format!("The demo has no {}.", other.name().replace('_', " ")),
            )),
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

    fn search(&self, query: &str) -> Vec<SearchHit> {
        if !data::PROSE.to_lowercase().contains(&query.to_lowercase()) {
            return Vec::new();
        }
        ["review", "plain"]
            .iter()
            .filter_map(|id| self.thread(&(*id).into()).ok())
            .map(|thread| SearchHit {
                thread_id: thread.id,
                title: thread.title,
                project_id: thread.project_id,
                snippet: format!("… {query} is mentioned in the last answer …"),
                message: None,
            })
            .collect()
    }

    fn subscribe(self: &Rc<Self>, id: &ThreadId) -> Answer {
        let known = self.views.borrow().contains_key(id);
        if !known {
            let view = data::view(now(), self.thread(id)?);
            self.views.borrow_mut().insert(id.clone(), view);
            if id.as_str() == data::STREAMING {
                self.after(
                    LATENCY * 4,
                    |demo, id| demo.reply_to(&id, "Go on with the fix."),
                    id,
                );
            }
        }
        let thread = self.thread(id)?;
        let mut views = self.views.borrow_mut();
        let view = views.get_mut(id).ok_or_else(|| missing("thread"))?;
        view.thread = thread;
        ok(&*view)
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

    /// Starts a turn that runs a command, then writes [`data::PROSE`] word by word.
    fn reply_to(self: &Rc<Self>, id: &ThreadId, text: &str) {
        let now = now();
        let turn_id: TurnId = self.unique("turn").into();
        let next = self.views.borrow().get(id).map(|view| {
            let ordinal = view.items.last().map_or(0, |item| item.ordinal);
            (view.turns.len() as u32 + 1, ordinal)
        });
        let Some((ordinal, last)) = next else { return };
        let turn = data::turn(turn_id.as_str(), id, ordinal, now);
        let _ = self.edit_thread(id, |thread| {
            thread.status = ThreadStatus::Running;
            thread.last_activity_at = now;
        });
        self.change(id, ThreadChange::Turn { turn });
        let said = data::item(&turn_id, last + 1, now, data::user(text));
        self.change(id, ThreadChange::Item { item: said });
        let answer = data::item(&turn_id, last + 2, now, data::assistant("", true));
        let item_id = answer.id.clone();
        self.change(id, ThreadChange::Item { item: answer });
        let words = data::PROSE
            .split_inclusive(' ')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        self.write(id, turn_id, item_id, words.into_iter());
    }

    fn write(
        self: &Rc<Self>,
        id: &ThreadId,
        turn: TurnId,
        item_id: ItemId,
        mut words: std::vec::IntoIter<String>,
    ) {
        let running = self.views.borrow().get(id).is_some_and(|view| {
            view.turns
                .iter()
                .any(|t| t.id == turn && t.status == TurnStatus::Running)
        });
        if !running {
            return;
        }
        match words.next() {
            Some(text) => {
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
            None => self.end_turn(id, TurnStatus::Completed),
        }
    }

    fn end_turn(&self, id: &ThreadId, status: TurnStatus) {
        let running = self.views.borrow().get(id).and_then(|view| {
            let turn = view
                .turns
                .iter()
                .rev()
                .find(|t| t.status == TurnStatus::Running)?;
            Some((turn.clone(), view.items.last().cloned()))
        });
        let Some((mut turn, last)) = running else {
            return;
        };
        if let Some(mut item) = last
            && let ItemBody::Assistant { streaming, .. } = &mut item.body
        {
            *streaming = false;
            self.change(id, ThreadChange::Item { item });
        }
        data::finish(&mut turn, now());
        turn.status = status;
        self.change(id, ThreadChange::Turn { turn });
        let _ = self.edit_thread(id, |thread| {
            thread.status = ThreadStatus::Idle;
            thread.last_turn_ended_at = Some(now());
            thread.last_visited_at = Some(now());
        });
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

/// Keeps the stored conversation in step, for the next subscription.
fn record(view: &mut ThreadView, change: &ThreadChange) {
    match change {
        ThreadChange::Turn { turn } => {
            view.turns.retain(|known| known.id != turn.id);
            view.turns.push(turn.clone());
        }
        ThreadChange::Item { item } => {
            view.items.retain(|known| known.id != item.id);
            view.items.push(item.clone());
        }
        ThreadChange::Append { item_id, text } => {
            let item = view.items.iter_mut().find(|known| known.id == *item_id);
            if let Some(ItemBody::Assistant { text: shown, .. }) = item.map(|item| &mut item.body) {
                shown.push_str(text);
            }
        }
        ThreadChange::RequestClosed { id } => view.requests.retain(|known| known.id != *id),
        ThreadChange::Queue { queue } => view.queue.clone_from(queue),
        ThreadChange::Request { .. }
        | ThreadChange::ItemsRemoved { .. }
        | ThreadChange::TurnsRemoved { .. } => {}
    }
}

fn apply_patch(thread: &mut Thread, patch: ThreadPatch, now: Millis) {
    let when = |on: bool| on.then_some(now);
    if let Some(title) = patch.title {
        thread.title = title;
    }
    if let Some(config) = patch.config {
        thread.config = config;
    }
    if let Some(pinned) = patch.pinned {
        thread.pinned = pinned;
    }
    if let Some(settled) = patch.settled {
        thread.settled_at = when(settled);
    }
    if let Some(archived) = patch.archived {
        thread.archived_at = when(archived);
    }
    if let Some(unread) = patch.unread {
        thread.last_visited_at = if unread { None } else { Some(now) };
        if unread && thread.last_turn_ended_at.is_none() {
            thread.last_turn_ended_at = Some(now);
        }
    }
}
