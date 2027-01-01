//! A pretend server, for looking at screens without one. In a debug build, open the page
//! with `?demo=1`. The feature `demo`, for the site, has it always on.

mod crew;
mod data;
mod fleet;
mod import;
mod members;
mod pages;
mod repo;
mod sessions;
mod story;
mod talk;
mod threads;
mod views;

pub use fleet::fleet;

use crate::app::App;
use crate::clock::now;
use crate::net::{greet, receive};
use crate::prefs::Theme;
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
/// For a text written by an agent.
const WRITING: Duration = Duration::from_millis(1200);
/// For what goes over the network.
const LONG: Duration = Duration::from_secs(4);
const WORD: Duration = Duration::from_millis(45);

type Answer = Result<Value, RpcError>;

pub fn start(app: App) {
    match query("theme").as_deref() {
        Some("dark") => app.prefs.update(|prefs| prefs.theme = Theme::Dark),
        Some("light") => app.prefs.update(|prefs| prefs.theme = Theme::Light),
        _ => {}
    }
    let beside_others = asks_for("crew");
    if beside_others && !asks_for("lead") {
        return crew::follow(app);
    }
    let plays = beside_others || crate::router::ONE_PAGE;
    let demo = Rc::new(Demo {
        app,
        plays,
        stage: crew::Stage::default(),
        views: RefCell::default(),
        output: RefCell::default(),
        git: RefCell::default(),
        git_stopped: Cell::new(false),
        said: RefCell::default(),
        saved: RefCell::default(),
        edited_by_others: Cell::new(asks_for("edited")),
        last_id: Cell::new(0),
        connect: RefCell::default(),
        sessions: Default::default(),
        pages: Default::default(),
    });
    let mut hello = match plays {
        true => crew::hello(now()),
        false => data::hello(now()),
    };
    if asks_for("readonly") {
        hello.access = Access::ReadOnly;
    }
    // The first visit: agents, and nothing else yet.
    if asks_for("fresh") {
        hello.projects.clear();
        hello.threads.clear();
        hello.schedules.clear();
    }
    greet(app, hello);
    if plays {
        demo.lead(!beside_others);
    }
    app.net.start_demo(move |call, reply| {
        let demo = demo.clone();
        let wait = demo.begin(&call);
        set_timeout(move || reply(demo.answer(call)), wait);
    });
}

/// States to ask for in the address: `&machines=1` for other machines beside this one, `&fresh=1`, `&readonly=1`, `&edited=1` for a file that
/// somebody else changes while it is being edited, `&no-t3=1` without T3 Code on the machine
/// and `&t3-away=1` for a browser on another one.
fn asks_for(state: &str) -> bool {
    asks_for_value(state, "1")
}

fn asks_for_value(state: &str, value: &str) -> bool {
    query(state).as_deref() == Some(value)
}

/// A plain value of the address.
fn query(name: &str) -> Option<String> {
    let query = window().location().search().unwrap_or_default();
    let mut pairs = query
        .split(['?', '&'])
        .filter_map(|pair| pair.split_once('='));
    pairs
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_owned())
}

struct Demo {
    app: App,
    /// Whether the threads tell the story of the site. Else there is one in every state, for
    /// developers.
    plays: bool,
    stage: crew::Stage,
    views: RefCell<HashMap<ThreadId, ThreadView>>,
    /// Everything a terminal printed.
    output: RefCell<HashMap<TerminalId, Vec<u8>>>,
    /// The repository of each thread, once something asked for it.
    git: RefCell<HashMap<ThreadId, GitStatus>>,
    /// Someone asked git to stop.
    git_stopped: Cell<bool>,
    /// What was answered on the pull request of each thread.
    said: RefCell<HashMap<ThreadId, Vec<PrComment>>>,
    /// Files that were saved, and how many times.
    saved: RefCell<HashMap<String, (String, u32)>>,
    /// Somebody else is about to change the next file that is saved.
    edited_by_others: Cell<bool>,
    last_id: Cell<u32>,
    connect: RefCell<ConnectStatus>,
    sessions: sessions::Sessions,
    pages: pages::Pages,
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

fn untrusted_folder(path: &str) -> UntrustedFolder {
    UntrustedFolder {
        path: path.trim_end_matches('/').replacen('~', "/home/ada", 1),
        repository: None,
    }
}

/// As the server does for a folder that nobody vouched for.
fn untrusted(path: &str) -> RpcError {
    RpcError {
        untrusted: Some(untrusted_folder(path)),
        ..conflict("Nobody said yet that this folder can be trusted.")
    }
}

fn conflict(message: &str) -> RpcError {
    RpcError::new(ErrorCode::Conflict, message)
}

impl Demo {
    fn unique(&self, prefix: &str) -> String {
        self.last_id.set(self.last_id.get() + 1);
        format!("{prefix}-{}", self.last_id.get())
    }

    /// Sends a frame to this client, and to those that follow it.
    fn publish(&self, frame: ServerFrame) {
        self.stage.tell(&frame);
        receive(self.app, frame);
    }

    fn shell(&self, change: ShellChange) {
        self.publish(ServerFrame::Shell { change });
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

    /// How long a call takes. What is long says where it is meanwhile.
    fn begin(&self, call: &Call) -> Duration {
        let (thread_id, operation, label) = match call {
            Call::GitDraftMessage(_) | Call::PrDraft(_) => return WRITING,
            Call::GitPush(call) => (&call.thread_id, GitOperation::Push, "Pushing"),
            Call::GitPull(call) => (&call.thread_id, GitOperation::Pull, "Pulling"),
            Call::PrCreate(call) => (&call.thread_id, GitOperation::PullRequest, "Creating"),
            _ => return LATENCY,
        };
        self.git_stopped.set(false);
        self.git_progress(thread_id, operation, ProgressPhase::Running, label);
        LONG
    }

    fn git_progress(
        &self,
        thread_id: &ThreadId,
        operation: GitOperation,
        phase: ProgressPhase,
        label: &str,
    ) {
        let progress = GitProgress {
            target: GitTarget::Thread {
                thread_id: thread_id.clone(),
            },
            operation,
            phase,
            label: label.into(),
            detail: Some("Writing objects:  40% (12/30), 1.20 MiB | 2.31 MiB/s".into()),
            started_at: now(),
        };
        self.publish(ServerFrame::GitProgress { progress });
    }

    /// What a long operation leaves behind, unless it was stopped.
    fn end_git(
        &self,
        thread_id: &ThreadId,
        operation: GitOperation,
        end: impl FnOnce() -> Answer,
    ) -> Answer {
        let stopped = self.git_stopped.take();
        let phase = if stopped {
            ProgressPhase::Cancelled
        } else {
            ProgressPhase::Done
        };
        self.git_progress(thread_id, operation, phase, "");
        if stopped {
            return Err(conflict("The operation was stopped."));
        }
        end()
    }

    fn text(&self, id: &ThreadId, path: &str) -> String {
        match self.thread(id) {
            Ok(thread) if self.plays => story::text(&thread.project_id, path),
            _ => repo::text(path),
        }
    }

    fn files(&self, project: &ProjectId) -> Vec<String> {
        if self.plays {
            return story::files(project);
        }
        repo::FILES.iter().map(|file| (*file).to_owned()).collect()
    }

    fn read_file(&self, id: &ThreadId, path: &str) -> (String, u32) {
        let saved = self.saved.borrow().get(path).cloned();
        saved.unwrap_or_else(|| (self.text(id, path), 1))
    }

    fn write_file(&self, call: FileWrite) -> Answer {
        if self.edited_by_others.take() {
            let (text, version) = self.read_file(&call.thread_id, &call.path);
            let text = format!("{text}\nAdded by somebody else.\n");
            let mut saved = self.saved.borrow_mut();
            saved.insert(call.path.clone(), (text, version + 1));
        }
        let (_, version) = self.read_file(&call.thread_id, &call.path);
        if call
            .version
            .is_some_and(|known| known != version.to_string())
        {
            return Err(conflict("The file changed since it was read."));
        }
        let mut saved = self.saved.borrow_mut();
        saved.insert(call.path, (call.text, version + 1));
        ok((version + 1).to_string())
    }

    fn answer(self: &Rc<Self>, call: Call) -> Answer {
        let now = now();
        if call.needs_full_access() && !untrack(|| self.app.shell.full_access()) {
            return Err(RpcError::new(
                ErrorCode::Forbidden,
                "This device may only read.",
            ));
        }
        let call = match self.browse(now, call) {
            Ok(answer) => return answer,
            Err(other) => *other,
        };
        match call {
            Call::Ping(_)
            | Call::ThreadUnsubscribe(_)
            | Call::TerminalDetach(_)
            | Call::TerminalResize(_)
            | Call::SessionRestart(_)
            | Call::EditorOpen(_) => ok(()),
            Call::FoldersBrowse(call) => ok(data::folders(call.path.as_deref())),
            Call::FoldersUntrusted(call) => {
                let asked = call.paths.iter().map(|path| Some(untrusted_folder(path)));
                ok(asked.collect::<Vec<_>>())
            }
            Call::ProjectAdd(call) if call.trust.is_none() => Err(untrusted(&call.path)),
            Call::ProjectAdd(call) => self.add_project(&call.path),
            Call::ProjectCreate(call) => {
                self.add_project(&format!("{}/{}", call.parent, call.name))
            }
            Call::ProjectClone(call) => {
                let url = call.url.trim_end_matches('/').trim_end_matches(".git");
                let name = url.rsplit(['/', ':']).next().unwrap_or(url);
                Err(untrusted(&format!("{}/{name}", call.parent)))
            }
            Call::ProjectScratch(_) => {
                let project = data::scratch();
                self.shell(ShellChange::Project {
                    project: project.clone(),
                });
                ok(project)
            }
            Call::ProjectFromThread(call) => self.project_from(&call.thread_id),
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
            Call::SessionsList(_) => self.sessions(),
            Call::SessionImport(call) => self.import_session(call),
            Call::SourceToolsGet(_) => ok(data::source_tools()),
            Call::ProjectsScan(_) => ok(data::repositories(now)),

            Call::ThreadCreate(call) => ok(self.create(now, call, None)),
            Call::ThreadCreateBeside(call) => {
                let other = self.thread(&call.worktree_of)?;
                let create = ThreadCreate {
                    project_id: other.project_id,
                    config: call.config,
                    workspace: other.workspace.kind,
                    base_branch: None,
                    start_from_remote: false,
                    message: call.message,
                };
                ok(self.create(now, create, Some(other.workspace)))
            }
            Call::ThreadUpdate(call) => self.update(now, &call.id, call.patch),
            Call::ThreadVisit(call) => self.edit_thread(&call.id, |thread| thread.see(now)),
            Call::ThreadReorder(call) => self.reorder(now, call),
            Call::ThreadRetitle(call) => self.retitle(&call.id),
            Call::ThreadMove(call) => self.move_thread(&call.id, &call.project_id),
            Call::ThreadFork(call) => self.fork(now, &call.id, &call.turn_id),
            Call::ThreadSide(call) => self.side(now, &call.id, call.message),
            Call::ThreadDelete(call) => {
                for side in self.sides(&call.id) {
                    self.shell(ShellChange::ThreadRemoved { id: side });
                }
                self.shell(ShellChange::ThreadRemoved { id: call.id });
                ok(())
            }
            Call::ThreadsArchived(_) if self.plays => ok(Vec::<Thread>::new()),
            Call::ThreadsArchived(_) => ok(threads::archived(now)),
            Call::ThreadsSearch(call) => ok(self.search(&call.query, call.limit)),
            Call::ThreadSubscribe(call) => {
                self.visited(&call.id);
                self.subscribe(&call.id)
            }
            Call::ItemsBefore(_) => ok(ItemPage {
                items: Vec::new(),
                has_older: false,
            }),

            Call::MessageSend(call) => self.send(&call.thread_id, call.message, call.delivery),
            Call::TurnInterrupt(call) => self.interrupt(&call.thread_id),
            Call::RequestRespond(call) => {
                self.respond(&call.thread_id, &call.request_id, call.answer)
            }
            Call::SecretKeep(_) => ok("/home/ada/.local/share/rustycrew/secrets/demo/a1b2c3"),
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
            Call::ResumeNow(call) => self.send(
                &call.thread_id,
                MessageInput {
                    text: "Continue where you left off.".to_owned(),
                    ..MessageInput::default()
                },
                Delivery::Queue,
            ),
            Call::ResumeCancel(call) => {
                self.edit_thread(&call.thread_id, |thread| thread.auto_resume = None)?;
                ok(())
            }

            Call::GitStatusGet(call) => self.edit_git(&call.thread_id, |_| {}),
            Call::GitDiffGet(call) => {
                ok(self.crew_diff(&call.thread_id).unwrap_or_else(repo::diff))
            }
            Call::GitTotals(call) => {
                let diff = self.crew_diff(&call.thread_id).unwrap_or_else(repo::diff);
                ok(repo::totals(&diff, &call.scope, call.base))
            }
            Call::GitFileLines(call) => {
                let text = self.text(&call.thread_id, &call.path);
                ok(repo::lines(&text, call.from, call.to))
            }
            Call::GitCommits(call) if self.plays => ok(self.stage.commits(&call.thread_id)),
            Call::GitCommits(_) => ok(repo::commits(now)),
            Call::GitBranches(call) if self.plays => {
                ok(self.story_branches(now, &call.project_id, &call.query))
            }
            Call::GitBranches(call) => ok(repo::branches(now, &call.query)),
            Call::GitDraftMessage(call) if self.plays => {
                ok(self.story_draft(&call.thread_id)?.title)
            }
            Call::GitDraftMessage(_) => ok("fix: read the cookie before the token"),
            Call::GitSwitch(call) => {
                self.edit_thread(&call.thread_id, |thread| {
                    thread.workspace.branch = Some(call.branch);
                    thread.pull_request = None;
                })?;
                self.git.borrow_mut().remove(&call.thread_id);
                self.edit_git(&call.thread_id, |_| {})
            }
            Call::GitDiscard(call) => self.edit_git(&call.thread_id, |git| {
                git.files.retain(|file| !call.paths.contains(&file.path));
            }),
            Call::GitPush(call) => self.end_git(&call.thread_id, GitOperation::Push, || {
                self.edit_git(&call.thread_id, |git| {
                    git.ahead = 0;
                    git.upstream = git.branch.as_ref().map(|branch| format!("origin/{branch}"));
                })
            }),
            Call::GitPull(call) => self.end_git(&call.thread_id, GitOperation::Pull, || {
                self.edit_git(&call.thread_id, |git| git.behind = 0)
            }),
            Call::GitCommit(call) => {
                self.edit_git(&call.thread_id, |git| {
                    git.files.retain(|file| {
                        call.paths
                            .as_ref()
                            .is_some_and(|paths| !paths.contains(&file.path))
                    });
                    git.ahead += 1;
                    git.ahead_of_default += 1;
                })?;
                let commit = repo::commit(now, &call.message);
                self.stage.committed(&call.thread_id, commit.clone());
                ok(commit)
            }
            Call::GitCancel(_) => {
                self.git_stopped.set(true);
                ok(true)
            }
            Call::PrDraft(call) if self.plays => ok(self.story_draft(&call.thread_id)?),
            Call::PrDraft(_) => ok(repo::pull_request_text()),
            Call::PrCreate(call) => {
                self.end_git(&call.thread_id, GitOperation::PullRequest, || {
                    self.open_pull_request(&call.thread_id, call.text, call.draft)
                })
            }
            Call::PrRefresh(call) => ok(self.thread(&call.thread_id)?.pull_request),
            Call::PrDetailGet(call) if self.plays => {
                let detail = self.story_pull_request(now, &self.thread(&call.thread_id)?);
                ok(detail.map(|detail| self.with_answers(&call.thread_id, detail)))
            }
            Call::PrDetailGet(call) => {
                let pr = self.thread(&call.thread_id)?.pull_request;
                ok(pr.map(|pr| {
                    self.with_answers(&call.thread_id, repo::pull_request_detail(now, pr))
                }))
            }
            Call::PrMerge(call) => {
                let merge = |pr: &mut Option<PullRequest>| {
                    if let Some(pr) = pr {
                        pr.state = PrState::Merged;
                    }
                };
                self.edit_git(&call.thread_id, |git| merge(&mut git.pr))?;
                self.edit_thread(&call.thread_id, |thread| merge(&mut thread.pull_request))?;
                ok(())
            }
            Call::PrCommentAdd(call) => {
                self.say(
                    &call.thread_id,
                    repo::said(now, call.body, ReviewDecision::None),
                );
                ok(())
            }
            Call::PrReviewAdd(call) => {
                let verdict = match call.verdict {
                    PrVerdict::Approve => ReviewDecision::Approved,
                    _ => ReviewDecision::ChangesRequested,
                };
                self.say(&call.thread_id, repo::said(now, call.body, verdict));
                ok(())
            }
            Call::PrCheckout(call) => self.edit_git(&call.thread_id, |_| {}),
            Call::PrThread(call) => self.thread_on(now, call),
            Call::PrSearch(call) => ok(repo::pull_requests(now, &call.query)),

            Call::FilesList(call) => {
                let files = self.files(&self.thread(&call.thread_id)?.project_id);
                ok(repo::list(&files, &call.path))
            }
            Call::FilesSearch(call) => {
                let files = self.files(&call.project_id);
                let found = crate::fuzzy::rank(&call.query, &files, |file| (*file).clone());
                ok(found.into_iter().map(|(file, _)| file).collect::<Vec<_>>())
            }
            Call::FilesResolve(call) => {
                let files = self.files(&self.thread(&call.thread_id)?.project_id);
                let known = |path: String| files.contains(&path).then_some(path);
                ok(call.paths.into_iter().map(known).collect::<Vec<_>>())
            }
            Call::FilesGrep(call) => {
                let texts = self.files(&call.project_id).into_iter().map(|path| {
                    let text = match self.plays {
                        true => story::text(&call.project_id, &path),
                        false => repo::text(&path),
                    };
                    (path, text)
                });
                ok(repo::grep(texts, &call.query, call.case_sensitive))
            }
            Call::FileRead(call) => {
                let (text, version) = self.read_file(&call.thread_id, &call.path);
                ok(FileContent::Text {
                    text,
                    version: version.to_string(),
                    truncated: false,
                })
            }
            Call::FileWrite(call) => self.write_file(call),
            Call::EditorsList(_) => ok(data::editors()),
            Call::SkillsList(_) => ok(data::skills()),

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
                let settings = self.app.shell.settings.get_untracked();
                let settings = call.changes.apply(&settings)?;
                self.shell(ShellChange::Settings {
                    settings: settings.clone(),
                });
                ok(settings)
            }
            Call::AgentToolsGet(call) => ok(data::agent_tools(call.agent.as_str())),
            Call::AgentSetupGet(call) => ok(data::agent_setup(call.agent.as_str())),
            Call::AgentSetupRun(call) => {
                let setup = data::agent_setup(call.agent.as_str());
                let step = setup
                    .step(call.action)
                    .ok_or_else(|| conflict("This cannot be done for the agent now."))?;
                let id = self.unique("term");
                let project = call.project_id.as_str();
                let terminal = data::terminal(now, &id, project, &step.command);
                self.shell(ShellChange::Terminal {
                    terminal: terminal.clone(),
                });
                ok(terminal)
            }
            Call::AgentsRefresh(_) => ok(self.app.shell.agents.get_untracked()),
            Call::UsageGet(call) => ok(data::usage(now, call.utc_offset_minutes, call.bucket)),
            Call::UsageResets(call) => ok(data::resets(now, call.agent.as_str())),
            Call::UsageReset(_) => ok(ResetOutcome::Reset),
            Call::ConnectStatusGet(_) => {
                let status = self.connect.borrow().clone();
                data::connect_goes_on(&mut self.connect.borrow_mut());
                ok(status)
            }
            Call::ConnectStart(call) => {
                *self.connect.borrow_mut() = data::connect_request(now, &call.url);
                ok(&*self.connect.borrow())
            }
            Call::ConnectAnswer(call) => {
                *self.connect.borrow_mut() = data::connect_answer(call.accept);
                ok(&*self.connect.borrow())
            }
            Call::ConnectBrowsers(call) => {
                self.connect.borrow_mut().browsers = call.rule;
                ok(&*self.connect.borrow())
            }
            Call::ConnectUnlink(_) => ok(self.connect.take().link.map(|link| ConnectUnlinked {
                url: link.url,
                told: true,
            })),
            Call::DevicesList(_) => ok(data::devices(now)),
            Call::DevicesStatus(_) => ok(data::device_status(&data::devices(now))),
            Call::PairingCreate(call) => ok(data::pairing(now, &call.origin)),
            Call::ServerAddresses(_) => ok(["http://127.0.0.1:4577", "http://192.168.1.4:4577"]),
            Call::CrewWorkGet(call) => {
                let views = self.views.borrow();
                let view = views
                    .get(&call.thread_id)
                    .ok_or_else(|| missing("thread"))?;
                ok(members::work(view, &call.id, call.from).ok_or_else(|| missing("agent"))?)
            }
            Call::CrewStop(call) => self.stop_crew(&call.thread_id, &call.id),
            Call::DeviceRevoke(_) => Err(conflict("The demo keeps its devices.")),
            Call::ImportFind(_) => ok(import::source()),
            Call::ImportPreview(call) => import::preview(call.folder.as_deref()),
            Call::ImportApply(call) => ok(self.import_setup(call.lines)),
            // Those about pages were answered above.
            _ => ok(()),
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
            .filter(|thread| self.plays || ["review", "plain"].contains(&thread.id.as_str()))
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
            Some(StatusReason::Background { count, .. }) => count,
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

    fn edit_git(&self, id: &ThreadId, edit: impl FnOnce(&mut GitStatus)) -> Answer {
        let thread = self.thread(id)?;
        let mut all = self.git.borrow_mut();
        let git = all.entry(id.clone()).or_insert_with(|| match self.plays {
            true => Self::story_status(&thread),
            false => repo::git_status(&thread),
        });
        if self.plays {
            self.story_changes(id, git);
        }
        edit(git);
        ok(&*git)
    }

    fn say(&self, id: &ThreadId, comment: PrComment) {
        let mut said = self.said.borrow_mut();
        said.entry(id.clone()).or_default().push(comment);
    }

    fn with_answers(&self, id: &ThreadId, mut detail: PrDetail) -> PrDetail {
        let said = self.said.borrow().get(id).cloned().unwrap_or_default();
        let mut verdicts = said.iter().rev().map(|comment| comment.verdict);
        let verdict = verdicts.find(|verdict| *verdict != ReviewDecision::None);
        detail.review = verdict.unwrap_or(detail.review);
        detail.comments.extend(said);
        detail
    }

    /// A thread on the branch of a pull request of the list.
    fn thread_on(self: &Rc<Self>, now: Millis, call: PrThread) -> Answer {
        let all = repo::pull_requests(now, &call.number.to_string());
        let seen = all.into_iter().find(|pr| pr.number == call.number);
        let seen = seen.ok_or_else(|| missing("pull request"))?;
        let create = ThreadCreate {
            project_id: call.project_id,
            config: self.app.shell.settings.get_untracked().default_config,
            workspace: WorkspaceKind::Worktree,
            base_branch: None,
            start_from_remote: false,
            message: None,
        };
        let thread = self.create(now, create, None);
        self.edit_thread(&thread.id, |thread| {
            thread.title = format!("#{} {}", seen.number, seen.title);
            thread.workspace.branch = Some(seen.head.clone());
            thread.pull_request = Some(PullRequest {
                number: seen.number,
                url: seen.url,
                title: seen.title,
                state: seen.state,
                head: seen.head,
                ..repo::pull_request()
            });
        })
    }

    fn open_pull_request(&self, id: &ThreadId, text: PrText, draft: bool) -> Answer {
        let head = self.thread(id)?.workspace.branch.unwrap_or_default();
        let pr = PullRequest {
            head,
            title: text.title,
            state: if draft { PrState::Draft } else { PrState::Open },
            checks: CheckState::Pending,
            ..repo::pull_request()
        };
        self.edit_git(id, |git| {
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
                self.create(now, call, None).id
            }
            ScheduleTarget::Unknown => return Err(conflict("The demo cannot run this task.")),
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
        self.publish(ServerFrame::Terminal {
            terminal_id: id.clone(),
            event,
        });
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
    queued.fresh |= message.fresh;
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
