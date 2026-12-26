//! A crew at work, for the site: eight threads that go on by themselves, and a few that are
//! done. The client with the feature `demo` always shows them. The home page of the site has two
//! such clients side by side:
//!
//! `?crew=1&lead=1` holds the made-up server. `?crew=1` is another device: it has no state of
//! its own and sends its calls to the first over a `BroadcastChannel`, as it would over a
//! WebSocket. The page around them joins the same way. `&room=` keeps two tabs apart.
//!
//! What the agents do is in `crew.json`, which the site reads too. The settled threads are in
//! `shelf.json`.

use super::*;
use crate::panel::{Surface, open};
use crate::router::Route;
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::LazyLock;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

const ANSWER: &str = "Your message arrived, but nobody reads it: this crew is a script that runs in your browser. The real server would hand it to Claude Code, Codex or another agent on your machine.";
const REFUSED: &str = "Understood, I leave it as it is and go on with the rest.";

/// Before an idle agent gets its task again.
const NEXT: Duration = Duration::from_millis(2500);
/// The same for a thread somebody answered, and may want to look at.
const LOOK: Duration = Duration::from_secs(60);
/// After an answer, the next agent is told to ask. It finishes its sentence first, so the
/// question comes about seven seconds after the answer.
const NOMINATE: Duration = Duration::from_millis(4500);
/// Nobody ends a task so soon after an answer: everybody is then at work.
const ALL_BUSY: Millis = 5000;

/// What an agent does next.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Beat {
    User(String),
    Say(String),
    Look(String, String),
    Read(String),
    /// A file and its patch.
    Edit(String, String),
    /// A command, its lines, and the milliseconds one takes.
    Run(String, Vec<String>, u64),
    /// Looks for something shorter until it is told to ask.
    Search(String),
    /// Asks before it runs this, and why. Passed over unless it is this agent's turn.
    Ask(String, String),
    /// Asks before it changes this file: its patch, and why.
    Change(String, String, String),
    /// The task is done, and starts again after a while.
    End,
    /// The task is done for good.
    Stop,
}
use Beat::*;

impl Beat {
    fn asks(&self) -> bool {
        matches!(self, Ask(..) | Change(..))
    }
}

#[derive(Debug, Deserialize)]
struct Part {
    id: String,
    project: String,
    title: String,
    agent: String,
    /// How many beats are over when the page opens.
    done: usize,
    beats: Vec<Beat>,
}

static CREW: LazyLock<Vec<Part>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("crew.json")).expect("the story of the crew is readable")
});
/// What was done before, newest first.
static SHELF: LazyLock<Vec<Part>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("shelf.json")).expect("the settled threads are readable")
});

impl Part {
    fn question(&self) -> usize {
        self.beats.iter().position(Beat::asks).unwrap_or(0)
    }

    /// Asks only when the page says so.
    fn waits_for_page(&self) -> bool {
        matches!(self.beats.last(), Some(Stop))
    }
}

/// Everything that happened or will happen in a project.
pub fn beats_of(project: &ProjectId) -> impl Iterator<Item = &'static Beat> {
    let parts = CREW.iter().chain(SHELF.iter());
    let parts = parts.filter(move |part| part.project == project.as_str());
    parts.flat_map(|part| &part.beats)
}

/// The part a thread plays. Threads that a visitor starts play none.
fn part(id: &ThreadId) -> Option<&'static Part> {
    CREW.iter().find(|part| part.id == id.as_str())
}

/// The parts that may ask after this one, in their order around the wheel.
fn after(id: &str) -> impl Iterator<Item = &'static Part> {
    let at = CREW.iter().position(|part| part.id == id).unwrap_or(0);
    (1..CREW.len())
        .map(move |step| &CREW[(at + step) % CREW.len()])
        .filter(|part| !part.waits_for_page())
}

/// What the server remembers of its actors.
#[derive(Default)]
pub struct Stage {
    /// The other clients of this server.
    line: RefCell<Option<Line>>,
    /// Told to ask, at their next step.
    cued: RefCell<HashSet<&'static str>>,
    /// Where they were when they were told to.
    left_at: RefCell<HashMap<&'static str, usize>>,
    answered: RefCell<HashSet<&'static str>>,
    last_answer: Cell<Millis>,
    /// How often `cargo watch` ran in each thread.
    runs: RefCell<HashMap<&'static str, u32>>,
    /// The changed files that git was told about.
    changes: RefCell<HashSet<(ThreadId, String)>>,
    commits: RefCell<Vec<(ThreadId, Commit)>>,
}

impl Stage {
    pub fn is_new_change(&self, id: &ThreadId, path: &str) -> bool {
        self.changes
            .borrow_mut()
            .insert((id.clone(), path.to_owned()))
    }

    pub fn committed(&self, id: &ThreadId, commit: Commit) {
        self.commits.borrow_mut().insert(0, (id.clone(), commit));
    }

    pub fn commits(&self, id: &ThreadId) -> Vec<Commit> {
        let all = self.commits.borrow();
        let of_thread = all.iter().filter(|(thread, _)| thread == id);
        of_thread.map(|(_, commit)| commit.clone()).collect()
    }

    /// Sends a frame to the other clients.
    pub fn tell(&self, frame: &ServerFrame) {
        if let Some(line) = &*self.line.borrow() {
            line.say(&Note::Frame {
                frame: Box::new(frame.clone()),
            });
        }
    }
}

pub fn hello(now: Millis) -> Hello {
    let mut hello = data::hello(now);
    hello.projects.truncate(2);
    hello.projects[1].pinned = false;
    hello
        .projects
        .push(data::project("homepage", "homepage", 3));
    for agent in &mut hello.agents {
        agent.status = AgentStatus::Ready;
        agent.version.get_or_insert_with(|| "1.0.0".into());
    }
    let mut threads: Vec<Thread> = CREW
        .iter()
        .zip(0..)
        .map(|(part, n)| thread(part, now, now - (20 + 23 * n) * 1000))
        .collect();
    let settled = SHELF.iter().zip(1..);
    threads.extend(settled.map(|(part, n)| settled_thread(part, now, now - n * 20 * data::HOUR)));
    hello.threads = threads;
    hello.schedules.clear();
    let watching = |part: &Part| TerminalInfo {
        thread_id: Some(part.id.as_str().into()),
        busy: true,
        ..data::terminal(now, &watcher(part), &part.project, "cargo watch")
    };
    let code = CREW.iter().filter(|part| part.project != "homepage");
    hello.terminals = code.map(watching).collect();
    hello
}

fn thread(part: &Part, now: Millis, since: Millis) -> Thread {
    let mut thread = threads::thread(now, &part.id, &part.project, &part.title);
    let branch = format!("crew/{}", part.id);
    thread.workspace = Workspace {
        kind: WorkspaceKind::Worktree,
        path: format!("/home/ada/.local/share/rustycrew/worktrees/{branch}"),
        branch: Some(branch),
        base_branch: Some("main".into()),
        borrowed: false,
    };
    let is_claude = part.agent == "claude";
    thread.config = RunConfig {
        agent: part.agent.as_str().into(),
        model: is_claude.then(|| "claude-opus-5-6".into()),
        effort: is_claude.then(|| "high".into()),
        mode: PermissionMode::Supervised,
        plan: false,
        options: Default::default(),
    };
    thread.status = ThreadStatus::Running;
    thread.last_activity_at = since;
    thread.turn_started_at = Some(since);
    thread.last_user_message_at = Some(since);
    thread
}

fn settled_thread(part: &Part, now: Millis, ended: Millis) -> Thread {
    let mut thread = thread(part, now, ended - 3 * data::MINUTE);
    thread.status = ThreadStatus::Idle;
    thread.created_at = ended - 3 * data::MINUTE;
    thread.last_activity_at = ended;
    thread.last_turn_ended_at = Some(ended);
    thread.last_turn_outcome = Some(TurnOutcome::Completed);
    thread.last_visited_at = Some(ended + data::MINUTE);
    thread.settled_at = Some(ended + 2 * data::MINUTE);
    thread
}

/// What a beat leaves in the conversation.
fn trace(beat: &Beat) -> Option<ItemBody> {
    Some(match beat {
        User(text) => views::user(text),
        Say(text) => views::assistant(text, false),
        Look(what, found) => ItemBody::Tool(ToolCall {
            output: found.clone(),
            ..views::call("Grep", ToolKind::Search, what)
        }),
        Read(path) => ItemBody::Tool(views::call("Read", ToolKind::Read, path)),
        Edit(path, patch) => views::edit(path, patch),
        Run(title, lines, _) => views::command(title, 0, &lines.concat()),
        Search(_) | Ask(..) | Change(..) | End | Stop => return None,
    })
}

fn watcher(part: &Part) -> String {
    format!("watch-{}", part.id)
}

/// One message between the clients.
#[derive(Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum Note {
    /// A client opened.
    Join,
    /// The first client opened: who is there?
    Lead,
    Welcome {
        hello: Box<Hello>,
    },
    Call {
        from: String,
        id: u64,
        call: Box<Call>,
    },
    Answer {
        to: String,
        id: u64,
        outcome: Outcome,
    },
    Frame {
        frame: Box<ServerFrame>,
    },
    /// From the page around the clients: this thread should ask.
    Cue {
        thread: ThreadId,
    },
    /// Every client goes to this thread.
    Go {
        thread: ThreadId,
    },
    /// The first client shows what this thread changed, and its terminal.
    Review {
        thread: ThreadId,
    },
}

#[derive(Clone)]
struct Line(web_sys::BroadcastChannel);

impl Line {
    fn open(hear: impl Fn(Note) + 'static) -> Option<Self> {
        let room = query("room").unwrap_or_default();
        let channel = web_sys::BroadcastChannel::new(&format!("rustycrew-demo-{room}")).ok()?;
        let heard =
            Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
                let text = event.data().as_string();
                if let Some(note) = text.and_then(|text| serde_json::from_str(&text).ok()) {
                    hear(note);
                }
            });
        channel.set_onmessage(Some(heard.as_ref().unchecked_ref()));
        heard.forget();
        Some(Self(channel))
    }

    fn say(&self, note: &Note) {
        if let Ok(text) = serde_json::to_string(note) {
            let _ = self.0.post_message(&text.into());
        }
    }
}

/// How the clients on the page look: everything that happens is in sight.
fn dress(app: App) {
    app.prefs.update(|prefs| {
        prefs.working_shelf = false;
        prefs.diff_files_collapsed = false;
        prefs.notify_in_app = false;
        // The line about past sessions would push the list down under the pointer.
        let projects = CREW.iter().map(|part| part.project.as_str().into());
        prefs.sessions_offered.extend(projects);
    });
}

fn go(app: App, thread: ThreadId) {
    if app.router.thread_untracked().as_ref() != Some(&thread) {
        app.router.replace(Route::Thread(thread));
    }
}

/// Another device: everything it knows comes from the first client.
pub fn follow(app: App) {
    type Pending = Rc<RefCell<HashMap<u64, Box<dyn FnOnce(Answer)>>>>;
    dress(app);
    let me = js_sys::Math::random().to_string();
    let pending = Pending::default();
    let line: Rc<RefCell<Option<Line>>> = Rc::default();
    let (to_me, waiting, back) = (me.clone(), pending.clone(), line.clone());
    let opened = Line::open(move |note| match note {
        Note::Lead => {
            if let Some(line) = &*back.borrow() {
                line.say(&Note::Join);
            }
        }
        Note::Welcome { hello } if !app.net.is_live() => greet(app, *hello),
        Note::Frame { frame } if app.net.is_live() => receive(app, *frame),
        Note::Answer { to, id, outcome } if to == to_me => {
            let waiter = waiting.borrow_mut().remove(&id);
            if let Some(waiter) = waiter {
                waiter(match outcome {
                    Outcome::Ok(value) => Ok(value),
                    Outcome::Err(error) => Err(error),
                });
            }
        }
        Note::Go { thread } => go(app, thread),
        _ => {}
    });
    let Some(opened) = opened else { return };
    line.replace(Some(opened.clone()));
    let last = Cell::new(0);
    let sender = opened.clone();
    app.net.start_demo(move |call, reply| {
        last.set(last.get() + 1);
        let id = last.get();
        pending.borrow_mut().insert(id, Box::new(reply));
        let from = me.clone();
        let call = Box::new(call);
        sender.say(&Note::Call { from, id, call });
    });
    // Live once the first client answered.
    app.net.status.set(crate::net::Connection::Connecting);
    opened.say(&Note::Join);
}

impl Demo {
    /// Lets the agents work. `alone` when no other client may join.
    pub(super) fn lead(self: &Rc<Self>, alone: bool) {
        dress(self.app);
        for part in SHELF.iter() {
            self.put_away(part);
        }
        for part in CREW.iter() {
            self.prepare(part);
            match part.beats[part.done] {
                // One question is there from the start, so that nobody sees it come up.
                Ask(..) => {
                    self.stage.cued.borrow_mut().insert(&part.id);
                    self.play(part, part.done);
                }
                _ => self.later(part, part.done, Duration::from_millis(900)),
            }
        }
        if alone {
            return;
        }
        let demo = self.clone();
        let line = Line::open(move |note| match note {
            Note::Join => demo.welcome(),
            Note::Cue { thread } => demo.cue(&thread),
            Note::Go { thread } => go(demo.app, thread),
            Note::Review { thread } => demo.review(&thread),
            Note::Call { from, id, call } => {
                let (demo, wait) = (demo.clone(), demo.begin(&call));
                let answer = move || {
                    let outcome = match demo.answer(*call) {
                        Ok(value) => Outcome::Ok(value),
                        Err(error) => Outcome::Err(error),
                    };
                    if let Some(line) = &*demo.stage.line.borrow() {
                        let to = from;
                        line.say(&Note::Answer { to, id, outcome });
                    }
                };
                set_timeout(answer, wait);
            }
            _ => {}
        });
        if let Some(line) = line {
            line.say(&Note::Lead);
            self.stage.line.replace(Some(line));
        }
    }

    fn welcome(&self) {
        let mut hello = hello(now());
        hello.projects = self.app.shell.projects.get_untracked();
        hello.threads = self.threads();
        hello.terminals = self.app.shell.terminals.get_untracked();
        if let Some(line) = &*self.stage.line.borrow() {
            let hello = Box::new(hello);
            line.say(&Note::Welcome { hello });
        }
    }

    fn review(&self, id: &ThreadId) {
        if self.app.router.thread_untracked().as_ref() == Some(id) {
            open(self.app, Surface::DIFF);
            self.app.panels.update(id, |panel| panel.drawer = true);
        }
    }

    /// The conversation as it stands when the page opens.
    fn prepare(self: &Rc<Self>, part: &'static Part) {
        let id: ThreadId = part.id.as_str().into();
        let Ok(thread) = self.thread(&id) else { return };
        let since = thread.turn_started_at.unwrap_or_else(now);
        let view = views::empty(thread.clone());
        self.views.borrow_mut().insert(id.clone(), view);
        let mut turn = views::turn(&format!("{}-1", part.id), &id, 1, since);
        turn.config = thread.config;
        self.change(&id, ThreadChange::Turn { turn });
        for beat in &part.beats[..part.done] {
            self.at_once(&id, beat);
        }
        let screen = "\x1b[1m[Running 'cargo test']\x1b[0m\r\nrunning 6 tests\r\n......\r\n\x1b[32mtest result: ok\x1b[0m. 6 passed; 0 failed\r\n\x1b[2m[Waiting for a file to change]\x1b[0m\r\n";
        let mut output = self.output.borrow_mut();
        output.insert(watcher(part).as_str().into(), screen.into());
    }

    /// The conversation of a settled thread.
    fn put_away(&self, part: &Part) {
        let id: ThreadId = part.id.as_str().into();
        let Ok(thread) = self.thread(&id) else { return };
        let (Some(started), Some(ended)) = (thread.turn_started_at, thread.last_turn_ended_at)
        else {
            return;
        };
        let mut turn = views::turn(&format!("{id}-1"), &id, 1, started);
        turn.config = thread.config.clone();
        views::finish(&mut turn, ended);
        let step = (ended - started) / (part.beats.len() as Millis + 1);
        let rows = (1..).zip(part.beats.iter().filter_map(trace));
        let items = rows.map(|(n, body)| views::item(&turn.id, n, started + n * step, body));
        let mut view = views::empty(thread);
        view.items = items.collect();
        view.turns = vec![turn.clone()];
        self.views.borrow_mut().insert(id.clone(), view);
        let (files, additions, deletions) = self.crew_diff(&id).unwrap_or_default().totals();
        turn.checkpoint = Checkpoint::Ready {
            files,
            additions,
            deletions,
        };
        if let Some(view) = self.views.borrow_mut().get_mut(&id) {
            view.turns = vec![turn];
        }
    }

    /// Adds what a beat leaves in the conversation, without the time it takes.
    fn at_once(&self, id: &ThreadId, beat: &Beat) {
        if let (Some(turn), Some(body)) = (self.running_turn(id), trace(beat)) {
            self.add_row(id, &turn.id, body);
        }
    }

    /// Somebody opened a thread. The page of the site says itself when one should ask.
    pub(super) fn visited(self: &Rc<Self>, id: &ThreadId) {
        let is_alone = self.plays && self.stage.line.borrow().is_none();
        if is_alone && self.running_turn(id).is_some() && part(id).is_some_and(Part::waits_for_page)
        {
            self.cue(id);
        }
    }

    /// Plays a beat after a while, if the agent is still at the same task then.
    fn later(self: &Rc<Self>, part: &'static Part, at: usize, wait: Duration) {
        let id = part.id.as_str().into();
        let task = self.running_turn(&id).map(|turn| turn.id);
        let demo = self.clone();
        let play = move || {
            if at == 0 || demo.running_turn(&id).map(|turn| turn.id) == task {
                demo.play(part, at);
            }
        };
        set_timeout(play, wait);
    }

    fn goes_on(&self, id: &ThreadId, turn: &TurnId) -> bool {
        self.running_turn(id).is_some_and(|open| open.id == *turn)
    }

    fn is_cued(&self, part: &Part) -> bool {
        self.stage.cued.borrow().contains(part.id.as_str())
    }

    fn play(self: &Rc<Self>, part: &'static Part, mut at: usize) {
        let id: ThreadId = part.id.as_str().into();
        if at == 0 {
            return self.start_over(part, &id);
        }
        let Some(turn) = self.running_turn(&id).map(|turn| turn.id) else {
            return;
        };
        // Told to ask: go to that place, and come back later.
        if self.is_cued(part) && at != part.question() {
            self.stage.left_at.borrow_mut().insert(&part.id, at);
            at = part.question();
        }
        let Some(beat) = part.beats.get(at) else {
            return;
        };
        let then = |wait| self.later(part, at + 1, Duration::from_millis(wait));
        match beat {
            User(_) => {}
            Look(..) | Read(_) => {
                self.at_once(&id, beat);
                then(1100);
            }
            Edit(..) => {
                self.at_once(&id, beat);
                self.rerun(part);
                then(2200);
            }
            Say(text) => {
                let demo = self.clone();
                let next = move || demo.later(part, at + 1, Duration::from_millis(1300));
                self.utter(&id, turn, text, next);
            }
            Run(title, lines, pace) => {
                let item = self.start_tool(&id, &turn, command(title));
                self.print_lines(part, at, turn, item, lines, Duration::from_millis(*pace));
            }
            Search(title) => {
                let item = self.start_tool(&id, &turn, command(title));
                self.seek(part, at, turn, item, 1);
            }
            Ask(..) | Change(..) if !self.is_cued(part) => then(0),
            Ask(title, reason) => {
                self.ask(part, turn, command(title), views::approval(title, reason));
            }
            Change(path, patch, reason) => {
                let ItemBody::Tool(edit) = views::edit(path, patch) else {
                    return;
                };
                let request = views::change_approval(&edit, reason);
                self.ask(part, turn, edit, request);
            }
            End => {
                if self.should_go_on() {
                    return self.later(part, at, Duration::from_millis(900));
                }
                self.end_task(&id);
                let answered = self.stage.answered.borrow_mut().remove(part.id.as_str());
                self.later(part, 0, if answered { LOOK } else { NEXT });
            }
            Stop => self.end_task(&id),
        }
    }

    /// The task from the beginning, once the thread is free.
    fn start_over(self: &Rc<Self>, part: &'static Part, id: &ThreadId) {
        let User(text) = &part.beats[0] else { return };
        if self.thread(id).is_err() {
            return; // deleted by the visitor
        }
        if self.running_turn(id).is_some() {
            return self.later(part, 0, NEXT); // the visitor talks with this agent
        }
        self.open_turn(id, views::user(text));
        self.later(part, 1, Duration::from_millis(900));
    }

    fn end_task(self: &Rc<Self>, id: &ThreadId) {
        self.end_turn(id, TurnStatus::Completed);
        self.send_next(id);
    }

    /// The page says how many agents work. It should not drop to six while you look at
    /// your own answer.
    fn should_go_on(&self) -> bool {
        let threads = self.threads();
        let resting = threads
            .iter()
            .filter(|thread| part(&thread.id).is_some_and(|part| !part.waits_for_page()))
            .any(|thread| thread.status == ThreadStatus::Idle);
        resting || now() - self.stage.last_answer.get() < ALL_BUSY
    }

    fn start_tool(&self, id: &ThreadId, turn: &TurnId, call: ToolCall) -> ItemId {
        let call = ToolCall {
            status: ToolStatus::Running,
            ..call
        };
        self.add_row(id, turn, ItemBody::Tool(call))
    }

    fn ask(&self, part: &'static Part, turn: TurnId, call: ToolCall, body: RequestBody) {
        let id: ThreadId = part.id.as_str().into();
        self.stage.cued.borrow_mut().remove(part.id.as_str());
        let item = self.start_tool(&id, &turn, call);
        let request = Request {
            id: self.unique("request").into(),
            thread_id: id.clone(),
            turn_id: turn,
            item_id: Some(item),
            created_at: now(),
            body,
        };
        self.change(&id, ThreadChange::Request { request });
        let _ = self.edit_thread(&id, |thread| thread.status = ThreadStatus::NeedsApproval);
    }

    /// Writes a text word by word, then goes on.
    fn utter(
        self: &Rc<Self>,
        id: &ThreadId,
        turn: TurnId,
        text: &'static str,
        then: impl FnOnce() + 'static,
    ) {
        let item = self.add_row(id, &turn, views::assistant("", true));
        self.write_words(id.clone(), turn, item, text.split_inclusive(' '), then);
    }

    fn write_words(
        self: &Rc<Self>,
        id: ThreadId,
        turn: TurnId,
        item: ItemId,
        mut words: std::str::SplitInclusive<'static, char>,
        then: impl FnOnce() + 'static,
    ) {
        if !self.goes_on(&id, &turn) {
            return;
        }
        let Some(word) = words.next() else {
            self.close_row(&id, &item);
            return then();
        };
        let change = ThreadChange::Append {
            item_id: item.clone(),
            text: word.into(),
        };
        self.change(&id, change);
        let demo = self.clone();
        let next = move || demo.write_words(id, turn, item, words, then);
        set_timeout(next, Duration::from_millis(70));
    }

    fn close_row(&self, id: &ThreadId, item: &ItemId) {
        let known = self.views.borrow().get(id).and_then(|view| {
            let known = view.items.iter().find(|known| known.id == *item);
            known.cloned()
        });
        if let Some(mut item) = known {
            item.close(now());
            self.change(id, ThreadChange::Item { item });
        }
    }

    fn print_lines(
        self: &Rc<Self>,
        part: &'static Part,
        at: usize,
        turn: TurnId,
        item: ItemId,
        lines: &'static [String],
        pace: Duration,
    ) {
        let id: ThreadId = part.id.as_str().into();
        if !self.goes_on(&id, &turn) {
            return;
        }
        let Some((line, rest)) = lines.split_first() else {
            self.end_tool(&id, &item, false);
            return self.later(part, at + 1, Duration::from_millis(900));
        };
        let change = ThreadChange::Append {
            item_id: item.clone(),
            text: line.clone(),
        };
        self.change(&id, change);
        // Somebody waits for its question.
        let wait = if self.is_cued(part) { pace / 4 } else { pace };
        let demo = self.clone();
        let next = move || demo.print_lines(part, at, turn, item, rest, pace);
        set_timeout(next, wait);
    }

    fn seek(
        self: &Rc<Self>,
        part: &'static Part,
        at: usize,
        turn: TurnId,
        item: ItemId,
        pass: u32,
    ) {
        let id: ThreadId = part.id.as_str().into();
        if !self.goes_on(&id, &turn) {
            return;
        }
        if self.is_cued(part) {
            self.end_tool(&id, &item, false);
            return self.play(part, at + 1);
        }
        if pass % 8 == 1 {
            let change = ThreadChange::Append {
                item_id: item.clone(),
                text: search_line(pass),
            };
            self.change(&id, change);
        }
        let demo = self.clone();
        let next = move || demo.seek(part, at, turn, item, pass + 1);
        set_timeout(next, Duration::from_millis(400));
    }

    /// The visitor answered. The agent goes on where it was, and another one asks later.
    pub(super) fn go_on(self: &Rc<Self>, id: &ThreadId, denied: bool) -> bool {
        let Some(part) = part(id) else { return false };
        let question = part.question();
        let left_at = self.stage.left_at.borrow_mut().remove(part.id.as_str());
        let next = left_at.unwrap_or(0).max(question + 1);
        self.stage.last_answer.set(now());
        self.stage.answered.borrow_mut().insert(&part.id);
        if !part.waits_for_page() {
            self.nominate(part);
        }
        let wait = Duration::from_millis(700);
        if !denied {
            self.later(part, next, wait);
            return true;
        }
        let Some(turn) = self.running_turn(id).map(|turn| turn.id) else {
            return true;
        };
        let demo = self.clone();
        let (text, last) = match part.waits_for_page() {
            true => ("The name stays marked.", part.beats.len() - 1),
            // What it says at the end would not be true.
            false => (REFUSED, part.beats.len() - 1),
        };
        self.utter(id, turn, text, move || demo.later(part, last, wait));
        true
    }

    /// The visitor stopped an agent, which takes its task up again later.
    pub(super) fn stopped(self: &Rc<Self>, id: &ThreadId) {
        if let Some(part) = part(id) {
            self.stage.cued.borrow_mut().remove(part.id.as_str());
            self.stage.last_answer.set(now());
            if !part.waits_for_page() {
                self.later(part, 0, LOOK);
                self.nominate(part);
            }
        }
    }

    /// Answers a message of the visitor, unless this is the demo for developers.
    pub(super) fn answer_visitor(self: &Rc<Self>, id: &ThreadId, turn: &TurnId) -> bool {
        if !self.plays {
            return false;
        }
        self.utter(id, turn.clone(), ANSWER, || {});
        true
    }

    /// The same for a message that started a turn, which ends with the answer.
    pub(super) fn answer_and_end(self: &Rc<Self>, id: &ThreadId, turn: &TurnId) -> bool {
        if !self.plays {
            return false;
        }
        let (demo, thread) = (self.clone(), id.clone());
        self.utter(id, turn.clone(), ANSWER, move || demo.end_task(&thread));
        true
    }

    /// Tells the next agent around the wheel to ask, unless somebody waits already.
    fn nominate(self: &Rc<Self>, answered: &'static Part) {
        let demo = self.clone();
        let choose = move || {
            let is = |part: &Part, status: fn(ThreadStatus) -> bool| {
                let thread = demo.thread(&part.id.as_str().into());
                thread.is_ok_and(|thread| status(thread.status))
            };
            let someone_waits = CREW
                .iter()
                .filter(|part| !part.waits_for_page())
                .any(|part| {
                    demo.is_cued(part) || is(part, |status| status == ThreadStatus::NeedsApproval)
                });
            let mut next = after(&answered.id);
            let next = next.find(|part| is(part, |status| status == ThreadStatus::Running));
            if let Some(next) = next.filter(|_| !someone_waits) {
                demo.stage.cued.borrow_mut().insert(&next.id);
            }
        };
        set_timeout(choose, NOMINATE);
    }

    fn cue(self: &Rc<Self>, id: &ThreadId) {
        let (Some(part), Ok(thread)) = (part(id), self.thread(id)) else {
            return;
        };
        if thread.status == ThreadStatus::NeedsApproval {
            return;
        }
        self.stage.cued.borrow_mut().insert(&part.id);
        if self.running_turn(id).is_none() {
            // It was done, or refused: ask again.
            let text = match part.waits_for_page() {
                true => "Ask me again.",
                false => match &part.beats[0] {
                    User(text) => text,
                    _ => return,
                },
            };
            self.open_turn(id, views::user(text));
            self.later(part, part.question(), Duration::from_millis(600));
        }
    }

    /// `cargo watch` in the terminal of the thread sees the file change.
    fn rerun(self: &Rc<Self>, part: &'static Part) {
        let id: TerminalId = watcher(part).as_str().into();
        let run = {
            let mut runs = self.stage.runs.borrow_mut();
            let run = runs.entry(&part.id).or_default();
            *run += 1;
            *run
        };
        let lines = [
            (300, "\x1b[2J\x1b[H\x1b[1m[Running 'cargo test']\x1b[0m\r\n"),
            (900, "\x1b[32m   Compiling\x1b[0m the project\r\n"),
            (2100, "\r\nrunning 6 tests\r\n"),
            (2400, ".."),
            (2700, ".."),
            (3100, ".."),
            (
                3500,
                "\r\n\x1b[32mtest result: ok\x1b[0m. 6 passed; 0 failed\r\n",
            ),
            (3700, "\x1b[2m[Waiting for a file to change]\x1b[0m\r\n"),
        ];
        for (wait, line) in lines {
            let (demo, id) = (self.clone(), id.clone());
            // A file saved meanwhile starts the tests again.
            let show = move || {
                if demo.stage.runs.borrow().get(part.id.as_str()) == Some(&run) {
                    demo.print(&id, line.as_bytes());
                }
            };
            set_timeout(show, Duration::from_millis(wait));
        }
    }

    /// What a thread edited so far. Nothing in the demo for developers, which has one diff.
    pub(super) fn crew_diff(&self, id: &ThreadId) -> Option<Diff> {
        if !self.plays {
            return None;
        }
        let views = self.views.borrow();
        let mut files: Vec<FileDiff> = Vec::new();
        for item in views.get(id).into_iter().flat_map(|view| &view.items) {
            let ItemBody::Tool(call) = &item.body else {
                continue;
            };
            if call.status != ToolStatus::Completed {
                continue;
            }
            for change in &call.changes {
                // The task was done more than once.
                if files.iter().all(|known| known.path != change.path) {
                    let patch = change.patch.as_deref().unwrap_or_default();
                    files.push(read_patch(&change.path, patch));
                }
            }
        }
        Some(Diff { files })
    }
}

fn command(title: &str) -> ToolCall {
    views::call("Bash", ToolKind::Command, title)
}

/// What the search for the shortest way prints: it gets better, and less so each time.
fn search_line(pass: u32) -> String {
    let seconds = 3.7 + 1.9 * 0.97_f64.powi(pass as i32);
    format!("pass {pass:>4}   {seconds:.2} s\n")
}

/// Reads a patch of one hunk.
pub fn read_patch(path: &str, patch: &str) -> FileDiff {
    let head = patch.lines().next().unwrap_or_default();
    let start = |sign: char| -> u32 {
        let rest = head.split(sign).nth(1).unwrap_or_default();
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().unwrap_or(1)
    };
    let (mut old, mut new) = (start('-'), start('+'));
    let is_new = old == 0;
    let mut hunk = Hunk {
        header: head.rsplit("@@").next().unwrap_or_default().trim().into(),
        old_start: old,
        new_start: new,
        lines: Vec::new(),
    };
    for line in patch.lines().skip(1) {
        let (kind, text) = match line.split_at_checked(1) {
            Some(("+", text)) => (LineKind::Added, text),
            Some(("-", text)) => (LineKind::Removed, text),
            Some((_, text)) => (LineKind::Context, text),
            None => (LineKind::Context, ""),
        };
        hunk.lines.push(DiffLine {
            kind,
            old: (kind != LineKind::Added).then_some(old),
            new: (kind != LineKind::Removed).then_some(new),
            text: text.into(),
        });
        old += u32::from(kind != LineKind::Added);
        new += u32::from(kind != LineKind::Removed);
    }
    let count = |kind| hunk.lines.iter().filter(|line| line.kind == kind).count() as u32;
    FileDiff {
        path: path.into(),
        old_path: None,
        kind: if is_new {
            ChangeKind::Added
        } else {
            ChangeKind::Modified
        },
        binary: false,
        additions: count(LineKind::Added),
        deletions: count(LineKind::Removed),
        hunks: vec![hunk],
        truncated: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_can_be_played() {
        assert_eq!(CREW.len(), 8, "the wheel has eight places");
        for part in CREW.iter() {
            let id = &part.id;
            assert!(matches!(part.beats[0], User(_)), "{id} starts with a task");
            assert!(part.done > 0 && part.done < part.beats.len(), "{id}");
            assert!(matches!(part.beats.last(), Some(End | Stop)), "{id} ends");
            let asks = part.beats.iter().filter(|beat| beat.asks()).count();
            assert_eq!(asks, 1, "{id} asks once");
            assert!(part.question() >= part.done, "{id} has not asked yet");
        }
        let open = CREW.iter().filter(|part| part.beats[part.done].asks());
        assert_eq!(open.count(), 1, "one question is open at first");
    }

    #[test]
    fn what_is_done_leaves_a_row_for_every_beat() {
        for part in SHELF.iter() {
            let id = &part.id;
            assert!(matches!(part.beats[0], User(_)), "{id} starts with a task");
            assert!(part.beats.iter().all(|beat| trace(beat).is_some()), "{id}");
            assert!(CREW.iter().all(|other| other.id != *id), "{id} is taken");
        }
    }

    #[test]
    fn everybody_but_the_name_gets_a_turn_to_ask() {
        let order: Vec<&str> = after("migrations").map(|part| part.id.as_str()).collect();
        let expected = ["contours", "reports", "camt", "tiles", "frame", "pairing"];
        assert_eq!(order, expected);
        assert_eq!(after("pairing").next().unwrap().id, "migrations");
    }

    #[test]
    fn every_patch_says_what_its_lines_say() {
        for beat in CREW.iter().chain(SHELF.iter()).flat_map(|part| &part.beats) {
            let (Edit(path, patch) | Change(path, patch, _)) = beat else {
                continue;
            };
            let file = read_patch(path, patch);
            assert!(file.additions + file.deletions > 0, "{path}");
            // `@@ -8,9 +8,6 @@`: the counts are those of the lines.
            let mut counts = patch
                .split([',', ' '])
                .filter(|n| !n.starts_with('+'))
                .filter_map(|n| n.parse::<u32>().ok());
            let lines = &file.hunks[0].lines;
            let side = |other| lines.iter().filter(|line| line.kind != other).count() as u32;
            assert_eq!(counts.next(), Some(side(LineKind::Added)), "old {path}");
            assert_eq!(counts.next(), Some(side(LineKind::Removed)), "new {path}");
        }
    }

    #[test]
    fn a_patch_becomes_numbered_lines() {
        let file = read_patch("a.rs", "@@ -8,2 +8,2 @@ fn a() {\n a\n-b\n+c\n");
        assert_eq!((file.additions, file.deletions), (1, 1));
        let hunk = &file.hunks[0];
        assert_eq!(hunk.header, "fn a() {");
        let numbers: Vec<_> = hunk.lines.iter().map(|line| (line.old, line.new)).collect();
        assert_eq!(
            numbers,
            [(Some(8), Some(8)), (Some(9), None), (None, Some(9))]
        );
        assert_eq!(
            read_patch("b", "@@ -0,0 +1,1 @@\n+x\n").kind,
            ChangeKind::Added
        );
        assert_eq!(read_patch("b", "").hunks[0].lines.len(), 0);
    }

    #[test]
    fn notes_from_the_page_are_understood() {
        let cue = serde_json::from_str(r#"{"t":"cue","thread":"name"}"#).unwrap();
        assert!(matches!(cue, Note::Cue { thread } if thread.as_str() == "name"));
        let call = r#"{"t":"call","from":"page","id":1,"call":{"method":"thread_subscribe","params":{"id":"name"}}}"#;
        assert!(matches!(
            serde_json::from_str(call).unwrap(),
            Note::Call { .. }
        ));
    }

    #[test]
    fn the_search_gets_shorter_and_stays_above_what_the_page_takes() {
        assert_eq!(search_line(1), "pass    1   5.54 s\n");
        assert_eq!(search_line(4001), "pass 4001   3.70 s\n");
    }
}
