//! The application: what every component can reach, and the root component.

use crate::clock::Clock;
use crate::commands::{Commands, Context};
use crate::net::{self, Connection, Net};
use crate::prefs::Prefs;
use crate::router::{PanelTab, Route, Router, Section};
use crate::state::open::OpenThreads;
use crate::state::review::{DiffTarget, FileTarget, Review};
use crate::state::shell::Shell;
use crate::state::sidebar::{Groups, group, page_title};
use crate::state::terminals::Terminals;
use crate::ui::Ui;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{Rpc, TerminalOpen, ThreadPatch, ThreadUpdate};
use rustycrew_proto::*;

/// `Copy`: move it into closures freely. Get it with [`use_app`] in a component's
/// body, not in an event handler.
#[derive(Clone, Copy)]
pub struct App {
    pub net: Net,
    /// Projects, threads, agents, settings, terminals.
    pub shell: Shell,
    /// Conversations.
    pub open: OpenThreads,
    /// Terminal output.
    pub terminals: Terminals,
    /// Comments waiting to be sent, and what the panel should show.
    pub review: Review,
    pub prefs: Prefs,
    pub router: Router,
    pub commands: Commands,
    pub ui: Ui,
    pub clock: Clock,
    /// Text of the sidebar's filter.
    pub filter: RwSignal<String>,
    /// Threads as grouped in the sidebar.
    pub groups: Memo<Groups>,
}

/// The app of the running page.
///
/// # Panics
/// Outside a component of the page, for instance in an event handler.
pub fn use_app() -> App {
    expect_context::<App>()
}

impl App {
    /// Sends a call and shows its error, if any, as a toast.
    pub fn run<R: Rpc>(&self, call: R) {
        self.run_then(call, |_| {});
    }

    /// Same as [`App::run`], then hands over the result.
    pub fn run_then<R: Rpc>(&self, call: R, then: impl FnOnce(R::Output) + 'static) {
        let toasts = self.ui.toasts;
        let reply = self.net.call(call);
        spawn_local(async move {
            match reply.await {
                Ok(output) => then(output),
                Err(error) => toasts.error(error.message),
            }
        });
    }

    /// Changes one thread, showing any error as a toast.
    pub fn patch(&self, id: &ThreadId, patch: ThreadPatch) {
        self.run(ThreadUpdate {
            id: id.clone(),
            patch,
        });
    }

    /// The thread on screen. Tracked.
    pub fn current_thread(&self) -> Option<Thread> {
        self.router.thread().and_then(|id| self.shell.thread(&id))
    }

    /// The project of the screen: the open thread's, or the one a new thread is for.
    pub fn current_project(&self) -> Option<ProjectId> {
        self.router.route.with(|route| match route {
            Route::Thread(id) => self.shell.thread(id).map(|thread| thread.project_id),
            Route::New { project } => project.clone(),
            _ => None,
        })
    }

    /// Opens a panel tab, or closes the panel if that tab is already showing.
    pub fn toggle_panel(&self, tab: PanelTab) {
        let open = self.router.panel.get_untracked() == Some(tab);
        self.prefs.update(|prefs| prefs.last_panel = tab);
        self.router.set_panel((!open).then_some(tab));
    }

    /// Shows a file of the thread's workspace in the Files tab. `line` is 1-based.
    pub fn open_file(&self, thread_id: &ThreadId, path: impl Into<String>, line: Option<u32>) {
        self.review.file.set(Some(FileTarget {
            thread_id: thread_id.clone(),
            path: path.into(),
            line,
        }));
        self.show_panel(PanelTab::Files);
    }

    /// Shows changes in the Changes tab, at one file if `path` says so.
    pub fn open_diff(&self, thread_id: &ThreadId, scope: DiffScope, path: Option<String>) {
        self.review.diff.set(Some(DiffTarget {
            thread_id: thread_id.clone(),
            scope,
            path,
        }));
        self.show_panel(PanelTab::Diff);
    }

    fn show_panel(&self, tab: PanelTab) {
        self.prefs.update(|prefs| prefs.last_panel = tab);
        self.router.set_panel(Some(tab));
    }

    /// Runs a command in a new terminal of the project and shows it. `None` opens a
    /// plain shell.
    pub fn open_terminal(&self, project: &ProjectId, command: Option<String>) {
        let app = *self;
        let thread = untrack(|| self.current_thread()).filter(|t| t.project_id == *project);
        if thread.is_none() {
            let project = Some(project.clone());
            self.router.go(Route::New { project });
        }
        let call = TerminalOpen {
            project_id: project.clone(),
            thread_id: thread.map(|t| t.id),
            // The view sends its real size as soon as it shows the terminal.
            cols: 120,
            rows: 30,
            command,
        };
        self.run_then(call, move |terminal| {
            app.ui.terminal.set(Some(terminal.id));
            app.prefs.update(|prefs| prefs.drawer_open = true);
        });
    }

    fn key_context(&self) -> Context {
        let thread = untrack(|| self.current_thread());
        Context {
            focus: crate::commands::focus(),
            thread: self.router.thread_untracked().is_some(),
            busy: thread.is_some_and(|thread| thread.status.is_busy()),
        }
    }

    /// The commands that would do something now.
    pub fn available_commands(&self) -> Vec<&'static crate::commands::Spec> {
        self.commands.available(&self.key_context())
    }
}

/// Builds the app and starts the connection, or the demo.
fn boot() -> App {
    let (net, woken) = Net::new();
    let shell = Shell::default();
    let filter = RwSignal::new(String::new());
    let router = Router::start();
    let app = App {
        net,
        shell,
        open: OpenThreads::new(net, shell),
        terminals: Terminals::new(net),
        review: Review::new(),
        prefs: Prefs::start(),
        router,
        commands: Commands::new(shell.settings),
        ui: Ui::new(),
        clock: Clock::start(),
        filter,
        groups: Memo::new(move |_| {
            let threads = shell.threads.get();
            let threads: Vec<Thread> = threads.values().map(|thread| thread.get()).collect();
            shell
                .projects
                .with(|projects| filter.with(|filter| group(projects, &threads, filter)))
        }),
    };
    router.intercept_links();
    app.commands.listen(move || app.key_context());
    #[cfg(debug_assertions)]
    if router.is_demo() {
        crate::demo::start(app);
        return app;
    }
    net::start(app, woken);
    app
}

/// The whole page.
#[component]
pub fn Root() -> impl IntoView {
    let app = boot();
    provide_context(app);
    let gate = Memo::new(move |_| {
        gate(
            &app.net.status.get(),
            app.shell.server.with(Option::is_some),
        )
    });
    view! {
        {move || match gate.get() {
            Gate::Pairing => view! { <crate::pairing::Pairing/> }.into_any(),
            Gate::Waiting => view! { <crate::connection::Splash/> }.into_any(),
            Gate::Open => view! { <Main/> }.into_any(),
        }}
        <crate::ui::Hosts/>
    }
}

/// Which of the three screens the connection allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate {
    Pairing,
    /// Nothing to show yet, or nothing that can be trusted.
    Waiting,
    Open,
}

fn gate(connection: &Connection, greeted: bool) -> Gate {
    match connection {
        Connection::Unpaired => Gate::Pairing,
        Connection::Incompatible { .. } => Gate::Waiting,
        _ if greeted => Gate::Open,
        _ => Gate::Waiting,
    }
}

#[component]
fn Main() -> impl IntoView {
    let app = use_app();
    global_commands(app);
    crate::thread_actions::commands(app);
    follow_title(app);
    mark_read(app);
    crate::notify::follow(app);
    view! { <crate::layout::Layout/> }
}

fn global_commands(app: App) {
    let commands = app.commands;
    commands.on("palette.open", move || {
        app.ui.show(crate::ui::Overlay::Palette)
    });
    commands.on("project.add", move || {
        app.ui.show(crate::ui::Overlay::AddProject)
    });
    commands.on("settings.open", move || {
        app.router.go(Route::Settings(Section::General))
    });
    commands.on("usage.open", move || app.router.go(Route::Usage));
    commands.on("schedules.open", move || app.router.go(Route::Schedules));
    commands.on("thread.new", move || {
        let project = untrack(|| app.current_project());
        app.router.go(Route::New { project });
        app.ui.nav_open.set(false);
    });
    commands.on("theme.next", move || {
        use crate::prefs::Theme;
        app.prefs.update(|prefs| {
            prefs.theme = match prefs.theme {
                Theme::System => Theme::Light,
                Theme::Light => Theme::Dark,
                Theme::Dark => Theme::System,
            };
        });
        let name = app.prefs.with_untracked(|prefs| match prefs.theme {
            Theme::System => "Theme follows the system",
            Theme::Light => "Light theme",
            Theme::Dark => "Dark theme",
        });
        app.ui.toasts.info(name);
    });
}

fn follow_title(app: App) {
    Effect::new(move || {
        let waiting = app.shell.threads.with(|threads| {
            threads
                .values()
                .filter(|thread| thread.with(|t| t.archived_at.is_none() && t.status.needs_user()))
                .count()
        });
        let screen = match app.router.route.get() {
            Route::Thread(_) => app.current_thread().map(|thread| thread.title),
            Route::New { .. } => Some("New thread".to_owned()),
            Route::Settings(section) => Some(section.label().to_owned()),
            Route::Usage => Some("Usage".to_owned()),
            Route::Schedules => Some("Schedules".to_owned()),
            Route::NotFound => None,
        };
        document().set_title(&page_title(waiting, screen.as_deref()));
    });
}

/// Clears the unread mark of the thread on screen, unless the user just set it there.
fn mark_read(app: App) {
    Effect::new(move |previous: Option<Option<ThreadId>>| {
        let open = app.router.thread();
        if previous.is_some_and(|previous| previous != open) {
            app.ui.kept_unread.set(None);
        }
        // Reading the clock retries when the page becomes visible again.
        app.clock.now.track();
        let unread = open
            .as_ref()
            .and_then(|id| app.shell.thread(id))
            .is_some_and(|thread| thread.unread);
        let kept = app.ui.kept_unread.get();
        if let Some(id) = open.as_ref().filter(|id| {
            unread && kept.as_ref() != Some(id) && !document().hidden() && app.shell.full_access()
        }) {
            let patch = ThreadPatch {
                unread: Some(false),
                ..ThreadPatch::default()
            };
            let id = id.clone();
            // Not worth a message: the next tick of the clock tries again.
            app.net.call_then(ThreadUpdate { id, patch }, |_| {});
        }
        open
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_connection_keeps_the_screen_once_there_was_one() {
        let waiting = Connection::Waiting { retry_at: 0 };
        assert_eq!(gate(&waiting, false), Gate::Waiting);
        assert_eq!(gate(&waiting, true), Gate::Open);
        assert_eq!(gate(&Connection::Offline, true), Gate::Open);
        assert_eq!(gate(&Connection::Unpaired, true), Gate::Pairing);
        let incompatible = Connection::Incompatible { server: 2 };
        assert_eq!(gate(&incompatible, true), Gate::Waiting);
    }
}
