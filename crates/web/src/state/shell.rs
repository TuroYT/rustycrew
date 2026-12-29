//! What every screen shares: projects, threads, agents, settings, terminals.

use super::put;
use crate::paths::is_windows;
use leptos::prelude::*;
use rustycrew_proto::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub boot_id: String,
    pub home: String,
    pub access: Access,
}

pub type Threads = BTreeMap<ThreadId, ArcRwSignal<Thread>>;

/// Every field is a signal of its own, and every thread another one: a change to
/// one thread does not touch the others.
#[derive(Clone, Copy)]
pub struct Shell {
    /// `None` until the first `Hello`.
    pub server: RwSignal<Option<ServerInfo>>,
    /// In the user's order.
    pub projects: RwSignal<Vec<Project>>,
    /// The project of the threads that have none. Not listed among the others.
    pub scratch: RwSignal<Option<Project>>,
    /// Changes when threads come and go. Includes archived ones we happen to know.
    pub threads: RwSignal<Threads>,
    /// How many times the server told everything: once at first, then after each reconnect.
    pub greetings: RwSignal<u32>,
    pub agents: RwSignal<Vec<AgentInfo>>,
    pub settings: RwSignal<Settings>,
    pub schedules: RwSignal<Vec<Schedule>>,
    /// Oldest first.
    pub terminals: RwSignal<Vec<TerminalInfo>>,
    /// Pages of the browser, oldest first.
    pub browser_tabs: RwSignal<Vec<BrowserTab>>,
    /// The server has a key of OpenRouter, so dictation can work.
    pub dictation_key: RwSignal<bool>,
}

impl Default for Shell {
    fn default() -> Self {
        Self {
            server: RwSignal::new(None),
            projects: RwSignal::new(Vec::new()),
            scratch: RwSignal::new(None),
            threads: RwSignal::new(BTreeMap::new()),
            greetings: RwSignal::new(0),
            agents: RwSignal::new(Vec::new()),
            settings: RwSignal::new(Settings::default()),
            schedules: RwSignal::new(Vec::new()),
            terminals: RwSignal::new(Vec::new()),
            browser_tabs: RwSignal::new(Vec::new()),
            dictation_key: RwSignal::new(false),
        }
    }
}

/// Replaces the entry `same` finds, or adds one, then sorts by `key`.
fn upsert<T: Clone + PartialEq + Send + Sync + 'static, K: Ord>(
    signal: RwSignal<Vec<T>>,
    value: T,
    same: impl Fn(&T) -> bool,
    key: impl Fn(&T) -> K,
) {
    let mut list = signal.get_untracked();
    match list.iter_mut().find(|known| same(known)) {
        Some(known) => *known = value,
        None => list.push(value),
    }
    list.sort_by_key(key);
    put(&signal, list);
}

fn by_position(project: &Project) -> (i64, Millis) {
    (project.position, project.created_at)
}

fn by_age(terminal: &TerminalInfo) -> (Millis, String) {
    (terminal.created_at, terminal.id.to_string())
}

fn by_opening(tab: &BrowserTab) -> (Millis, String) {
    (tab.created_at, tab.id.to_string())
}

impl Shell {
    /// Whether the server runs on Windows, whatever this browser runs on. Tracked.
    pub fn is_on_windows(&self) -> bool {
        self.server
            .with(|server| server.as_ref().is_some_and(|s| is_windows(&s.home)))
    }

    /// Replaces everything. Threads we already had keep their signals.
    pub fn hello(&self, hello: Hello) {
        let (scratch, mut projects): (Vec<_>, Vec<_>) =
            hello.projects.into_iter().partition(|p| p.scratch);
        projects.sort_by_key(by_position);
        put(&self.projects, projects);
        put(&self.scratch, scratch.into_iter().next());

        self.greetings
            .update(|count| *count = count.wrapping_add(1));
        let known = self.threads.get_untracked();
        let threads: Threads = hello
            .threads
            .into_iter()
            .map(|thread| {
                let id = thread.id.clone();
                let signal = match known.get(&id) {
                    Some(signal) => {
                        put(signal, thread);
                        signal.clone()
                    }
                    None => ArcRwSignal::new(thread),
                };
                (id, signal)
            })
            .collect();
        if !known.keys().eq(threads.keys()) {
            self.threads.set(threads);
        }

        put(&self.agents, hello.agents);
        put(&self.settings, hello.settings);
        put(&self.schedules, hello.schedules);
        let mut terminals = hello.terminals;
        terminals.sort_by_key(by_age);
        put(&self.terminals, terminals);
        let mut pages = hello.browser_tabs;
        pages.sort_by_key(by_opening);
        put(&self.browser_tabs, pages);
        put(&self.dictation_key, hello.dictation_key);
        let server = ServerInfo {
            name: hello.server_name,
            version: hello.server_version,
            boot_id: hello.boot_id,
            home: hello.home,
            access: hello.access,
        };
        // Last: screens appear once it is set.
        put(&self.server, Some(server));
    }

    pub fn apply(&self, change: ShellChange) {
        match change {
            ShellChange::Project { project } if project.scratch => {
                put(&self.scratch, Some(project));
            }
            ShellChange::Project { project } => {
                let id = project.id.clone();
                upsert(self.projects, project, |p| p.id == id, by_position);
            }
            ShellChange::ProjectRemoved { id } => {
                self.projects.update(|list| list.retain(|p| p.id != id));
                if self.is_scratch_untracked(&id) {
                    self.scratch.set(None);
                }
                self.threads.update(|threads| {
                    threads.retain(|_, thread| thread.with_untracked(|t| t.project_id != id));
                });
            }
            ShellChange::Thread { thread } => self.put_thread(thread),
            ShellChange::ThreadRemoved { id } => {
                if self
                    .threads
                    .with_untracked(|threads| threads.contains_key(&id))
                {
                    self.threads.update(|threads| {
                        threads.remove(&id);
                    });
                }
            }
            ShellChange::Agents { agents } => put(&self.agents, agents),
            ShellChange::Settings { settings } => put(&self.settings, settings),
            ShellChange::Schedules { schedules } => put(&self.schedules, schedules),
            ShellChange::Terminal { terminal } => {
                let id = terminal.id.clone();
                upsert(self.terminals, terminal, |t| t.id == id, by_age);
            }
            ShellChange::TerminalRemoved { id } => {
                self.terminals.update(|list| list.retain(|t| t.id != id));
            }
            ShellChange::BrowserTab { tab } => {
                let id = tab.id.clone();
                upsert(self.browser_tabs, tab, |t| t.id == id, by_opening);
            }
            ShellChange::BrowserTabRemoved { id } => self.forget_page(&id),
            ShellChange::DictationKey { set } => put(&self.dictation_key, set),
            ShellChange::Unknown => {}
        }
    }

    /// A page that was just opened, unless its news came first.
    pub fn know_page(&self, tab: BrowserTab) {
        let known = self
            .browser_tabs
            .with_untracked(|list| list.iter().any(|known| known.id == tab.id));
        if !known {
            self.apply(ShellChange::BrowserTab { tab });
        }
    }

    /// A page that is closed, or is about to be.
    pub fn forget_page(&self, id: &BrowserTabId) {
        let known = self
            .browser_tabs
            .with_untracked(|list| list.iter().any(|tab| tab.id == *id));
        if known {
            self.browser_tabs
                .update(|list| list.retain(|tab| tab.id != *id));
        }
    }

    pub fn put_thread(&self, thread: Thread) {
        let known = self
            .threads
            .with_untracked(|threads| threads.get(&thread.id).cloned());
        match known {
            Some(signal) => put(&signal, thread),
            None => self.threads.update(|threads| {
                threads.insert(thread.id.clone(), ArcRwSignal::new(thread));
            }),
        }
    }

    /// One thread. Tracks it, and its arrival or departure.
    pub fn thread(&self, id: &ThreadId) -> Option<Thread> {
        self.threads
            .with(|threads| threads.get(id).cloned())
            .map(|thread| thread.get())
    }

    pub fn thread_untracked(&self, id: &ThreadId) -> Option<Thread> {
        untrack(|| self.thread(id))
    }

    pub fn project(&self, id: &ProjectId) -> Option<Project> {
        let listed = self
            .projects
            .with(|list| list.iter().find(|p| p.id == *id).cloned());
        listed.or_else(|| self.scratch.get().filter(|p| p.id == *id))
    }

    /// Whether threads of this project are said to have none.
    pub fn is_scratch(&self, id: &ProjectId) -> bool {
        self.scratch
            .with(|scratch| scratch.as_ref().is_some_and(|p| p.id == *id))
    }

    pub fn is_scratch_untracked(&self, id: &ProjectId) -> bool {
        untrack(|| self.is_scratch(id))
    }

    pub fn agent(&self, id: &AgentId) -> Option<AgentInfo> {
        self.agents
            .with(|list| list.iter().find(|a| a.id == *id).cloned())
    }

    pub fn agent_untracked(&self, id: &AgentId) -> Option<AgentInfo> {
        untrack(|| self.agent(id))
    }

    /// False for a device paired as read-only: hide or disable what changes something, and
    /// what shows files, folders, terminals or devices. See `Rpc::FULL_ACCESS`.
    pub fn full_access(&self) -> bool {
        self.server
            .with(|server| server.as_ref().is_some_and(|s| s.access == Access::Full))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sidebar::tests::{project, thread};

    fn hello(projects: Vec<Project>, threads: Vec<Thread>) -> Hello {
        Hello {
            protocol: PROTOCOL_VERSION,
            oldest_client: OLDEST_CLIENT,
            server_name: "s".into(),
            server_version: "1".into(),
            boot_id: "b".into(),
            home: "/home/u".into(),
            access: Access::Full,
            projects,
            threads,
            agents: Vec::new(),
            settings: Settings::default(),
            schedules: Vec::new(),
            browser_tabs: Vec::new(),
            terminals: Vec::new(),
            dictation_key: false,
        }
    }

    fn with_shell(test: impl FnOnce(Shell)) {
        Owner::new().with(|| test(Shell::default()));
    }

    #[test]
    fn a_second_hello_keeps_signals_and_drops_what_is_gone() {
        with_shell(|shell| {
            shell.hello(hello(vec![], vec![thread("a", "p"), thread("b", "p")]));
            let before = shell.threads.get_untracked()[&"a".into()].clone();
            let mut renamed = thread("a", "p");
            renamed.title = "New".into();
            shell.hello(hello(vec![], vec![renamed, thread("c", "p")]));
            assert_eq!(before.get_untracked().title, "New");
            let ids: Vec<String> = shell
                .threads
                .with_untracked(|t| t.keys().map(ToString::to_string).collect());
            assert_eq!(ids, ["a", "c"]);
        });
    }

    #[test]
    fn changes_are_idempotent() {
        with_shell(|shell| {
            shell.hello(hello(vec![], vec![]));
            for _ in 0..2 {
                shell.apply(ShellChange::Project {
                    project: project("p", 1),
                });
                shell.apply(ShellChange::Thread {
                    thread: thread("a", "p"),
                });
            }
            assert_eq!(shell.projects.with_untracked(Vec::len), 1);
            assert_eq!(shell.threads.with_untracked(BTreeMap::len), 1);
            for _ in 0..2 {
                shell.apply(ShellChange::ThreadRemoved { id: "a".into() });
            }
            assert!(shell.threads.with_untracked(BTreeMap::is_empty));
        });
    }

    #[test]
    fn the_project_of_threads_without_one_is_not_listed() {
        with_shell(|shell| {
            let scratch = |id| Project {
                scratch: true,
                agent_browser: None,
                ..project(id, 0)
            };
            shell.hello(hello(vec![scratch("none"), project("a", 1)], vec![]));
            let listed = || shell.projects.with_untracked(Vec::len);
            assert_eq!(listed(), 1);
            assert!(shell.is_scratch_untracked(&"none".into()));
            assert!(!shell.is_scratch_untracked(&"a".into()));
            let found = |id: &str| untrack(|| shell.project(&id.into())).is_some();
            assert!(found("none") && found("a") && !found("b"));

            shell.apply(ShellChange::ProjectRemoved { id: "none".into() });
            assert!(!found("none"));
            shell.apply(ShellChange::Project {
                project: scratch("none"),
            });
            assert!(found("none") && listed() == 1);
        });
    }

    #[test]
    fn projects_follow_their_position_and_take_their_threads_along() {
        with_shell(|shell| {
            shell.hello(hello(
                vec![project("b", 2), project("a", 1)],
                vec![thread("1", "a"), thread("2", "b")],
            ));
            shell.apply(ShellChange::Project {
                project: project("a", 3),
            });
            let ids = |shell: Shell| -> Vec<String> {
                shell
                    .projects
                    .with_untracked(|list| list.iter().map(|p| p.id.to_string()).collect())
            };
            assert_eq!(ids(shell), ["b", "a"]);
            shell.apply(ShellChange::ProjectRemoved { id: "a".into() });
            assert_eq!(ids(shell), ["b"]);
            assert!(shell.thread_untracked(&"1".into()).is_none());
            assert!(shell.thread_untracked(&"2".into()).is_some());
        });
    }
}
