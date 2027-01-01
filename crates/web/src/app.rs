//! The application: what every component can reach, and the root component.

use crate::clock::Clock;
use crate::commands::{Commands, Context};
use crate::dictation::Dictation;
use crate::net::{self, Connection, Net};
use crate::panel::Panels;
use crate::prefs::Prefs;
use crate::router::{Route, Router, Section};
use crate::sidebar::SidebarState;
use crate::state::git::GitWork;
use crate::state::open::OpenThreads;
use crate::state::pages::Pages;
use crate::state::review::Review;
use crate::state::shell::Shell;
use crate::state::sidebar::page_title;
use crate::state::terminals::Terminals;
use crate::ui::Ui;
use futures_channel::mpsc;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t};
use rustycrew_proto::rpc::{Rpc, TerminalOpen, ThreadPatch, ThreadUpdate, ThreadVisit};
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
    /// Pictures of the pages of the browser.
    pub pages: Pages,
    /// Pushes, pulls and clones under way.
    pub git: GitWork,
    /// Comments waiting to be sent, and what the panel should show.
    pub review: Review,
    pub prefs: Prefs,
    pub router: Router,
    /// The tabs of the right panel, thread by thread.
    pub panels: Panels,
    pub commands: Commands,
    pub ui: Ui,
    pub clock: Clock,
    /// Which threads the sidebar lists, and what is going on in it.
    pub sidebar: SidebarState,
    /// The microphone, when somebody dictates.
    pub dictation: Dictation,
}

/// The app of the running page.
///
/// # Panics
/// Outside a component of the page, for instance in an event handler.
pub fn use_app() -> App {
    expect_context::<App>()
}

impl App {
    /// Where the machine is, such as `http://desk:4577`. Tracked.
    pub fn address(&self) -> String {
        match crate::phone::get() {
            Some(phone) => phone.address.get(),
            None => location().origin().unwrap_or_default() + &crate::router::base(),
        }
    }

    /// A link to a screen that also works outside this page.
    pub fn link_to(&self, route: Route) -> String {
        let origin = match crate::phone::get() {
            Some(phone) => phone.address.get_untracked(),
            None => location().origin().unwrap_or_default(),
        };
        if crate::router::ONE_PAGE {
            // Its links start at the page they are on.
            let page = location().pathname().unwrap_or_default();
            return origin + &page + &self.router.href(route);
        }
        origin + &self.router.href(route)
    }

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

    /// The thread on screen, also under the settings. Tracked.
    pub fn current_thread(&self) -> Option<Thread> {
        self.router.thread().and_then(|id| self.shell.thread(&id))
    }

    /// The project of the screen: the open thread's, or the one a new thread is for.
    pub fn current_project(&self) -> Option<ProjectId> {
        self.router.workspace.with(|route| match route {
            Route::Thread(id) => self.shell.thread(id).map(|thread| thread.project_id),
            Route::New { project } => project.clone(),
            _ => None,
        })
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
        let project = project.clone();
        let thread = thread.map(|thread| thread.id);
        let call = TerminalOpen {
            project_id: project.clone(),
            thread_id: thread.clone(),
            // The view sends its real size as soon as it shows the terminal.
            cols: 120,
            rows: 30,
            command,
        };
        self.run_then(call, move |terminal| {
            app.ui.terminal.set(Some(terminal.id));
            app.panels.set_drawer(thread.as_ref(), &project, true);
        });
    }

    /// Where a keystroke happens, to choose what it does.
    fn key_context(&self) -> Context {
        let route = self.router.route.get_untracked();
        let modal = route.is_modal();
        let thread = untrack(|| self.current_thread()).filter(|_| !modal);
        // Escape in a side conversation stops that one.
        let side = crate::commands::side_with_focus();
        let side = side.and_then(|id| self.shell.thread_untracked(&id));
        let is_busy = side
            .as_ref()
            .or(thread.as_ref())
            .is_some_and(|thread| thread.status.is_busy());
        let panel_open = self
            .panels
            .current
            .with_untracked(|panel| panel.as_ref().is_some_and(|panel| panel.open));
        Context {
            terminal_open: untrack(|| self.panels.drawer()),
            model_picker_open: self.ui.model_picker.get_untracked(),
            right_panel_open: panel_open,
            thread_open: thread.is_some(),
            draft_thread_route: matches!(route, Route::New { .. }),
            // Escape closes what lies over the conversation before it stops the agent.
            turn_running: !modal && is_busy && !crate::layout::is_covered(),
            usage_page_open: route == Route::Usage,
            modal_open: modal,
            ..crate::commands::focus()
        }
    }
}

/// What components need, not connected to any machine.
fn assemble(net: Net) -> App {
    let shell = Shell::default();
    let router = Router::start();
    let prefs = Prefs::start();
    App {
        net,
        shell,
        open: OpenThreads::new(net, shell),
        terminals: Terminals::new(net),
        pages: Pages::new(net),
        git: GitWork::new(),
        review: Review::new(),
        prefs,
        router,
        panels: Panels::start(router),
        commands: Commands::new(shell.settings),
        ui: Ui::new(),
        clock: Clock::start(),
        sidebar: SidebarState::new(shell, prefs),
        dictation: Dictation::new(net),
    }
}

/// The way to the machine that serves this page, or to the one that the app or a Connect server
/// shows with it.
fn way() -> (Net, mpsc::UnboundedReceiver<()>) {
    if let Some(remote) = crate::remote::get() {
        let way = Net::new(remote.link());
        remote.follow(way.0);
        return way;
    }
    #[cfg(feature = "demo")]
    if crate::router::ONE_PAGE {
        return Net::new(net::Nowhere);
    }
    match crate::phone::start() {
        Some(link) => Net::new(link),
        None => Net::new(net::Direct),
    }
}

/// Builds the app and starts the connection, or the demo.
fn boot() -> App {
    let (net, woken) = way();
    let app = assemble(net);
    app.router.intercept_links();
    crate::panel::browser::follow_links(app);
    app.commands.listen(
        move || app.key_context(),
        move |stroke, context| crate::actions::under_keys(app, stroke, context),
    );
    #[cfg(any(debug_assertions, feature = "demo"))]
    if crate::router::ONE_PAGE || app.router.is_demo() && crate::remote::get().is_none() {
        crate::demo::start(app);
        return app;
    }
    net::start(app, woken);
    app
}

/// The whole page.
#[component]
pub fn Root() -> impl IntoView {
    if !crate::connect::serves_this_page() {
        view! { <Machine/> }.into_any()
    } else if let Some(id) = crate::remote::asked_for() {
        view! { <crate::remote::Open id/> }.into_any()
    } else {
        view! { <Hosted/> }.into_any()
    }
}

/// The pages of a Connect server, which stands between this browser and its machines.
#[component]
pub fn Hosted() -> impl IntoView {
    let (net, _) = Net::new(net::Direct);
    provide_context(assemble(net));
    view! {
        <crate::connect::Root/>
        <crate::ui::Hosts/>
    }
}

/// The app, for one machine.
#[component]
pub fn Machine() -> impl IntoView {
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
        Connection::Incompatible(_) | Connection::Barred => Gate::Waiting,
        _ if greeted => Gate::Open,
        _ => Gate::Waiting,
    }
}

#[component]
fn Main() -> impl IntoView {
    let app = use_app();
    global_commands(app);
    // Pairing again mounts all of this anew, so the access never changes underneath it.
    if untrack(|| app.shell.full_access()) {
        full_access_commands(app);
        crate::sessions::follow(app);
    }
    crate::thread_actions::commands(app);
    crate::panel::browser::follow(app);
    crate::panel::side::follow(app);
    crate::fleet::follow(app);
    follow_title(app);
    mark_read(app);
    crate::notify::follow(app);
    crate::phone::share::follow(app);
    crate::phone::notices::follow(app);
    let welcome = RwSignal::new(crate::welcome::starts(app));
    let done = Callback::new(move |()| welcome.set(false));
    view! {
        <Show when=move || !welcome.get() fallback=move || view! { <crate::welcome::Welcome on_done=done/> }>
            <crate::layout::Layout/>
        </Show>
        // The Android app has releases and a button of its own.
        {crate::phone::get().is_none().then(|| view! { <crate::host::UpdateNotice/> })}
    }
}

fn global_commands(app: App) {
    let commands = app.commands;
    commands.on("palette.open", move || {
        app.ui.show(crate::ui::Overlay::Palette)
    });
    commands.on("settings.open", move || {
        app.router.go(Route::Settings(Section::General))
    });
    commands.on("usage.open", move || app.router.go(Route::Usage));
    commands.on("schedules.open", move || {
        app.router.go(Route::Settings(Section::ScheduledTasks))
    });
    commands.on("pull_requests.open", move || {
        app.router.go(Route::PullRequests)
    });
    commands.on("theme.choose", move || {
        app.ui.show(crate::ui::Overlay::Themes)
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
            Theme::System => t!("Theme follows the system", "Le thème suit le système"),
            Theme::Light => t!("Light theme", "Thème clair"),
            Theme::Dark => t!("Dark theme", "Thème sombre"),
        });
        app.ui.toasts.info(name);
    });
}

/// What a device that may only read has no use for: the server would refuse it.
fn full_access_commands(app: App) {
    let commands = app.commands;
    commands.on("files.go", move || {
        app.ui.show(crate::ui::Overlay::GoToFile)
    });
    commands.on("project.search", move || {
        app.ui.show(crate::ui::Overlay::ProjectSearch)
    });
    commands.on("project.add", move || {
        app.ui.show(crate::ui::Overlay::AddProject)
    });
    commands.on("sessions.import", move || {
        app.ui.show(crate::ui::Overlay::PastSessions(None))
    });
    commands.on("thread.new", move || crate::sidebar::new_thread(app));
    commands.on("thread.new_here", move || {
        crate::sidebar::new_thread_here(app)
    });
    commands.on("thread.new_without_project", move || {
        crate::new_thread::start_without_project(app, None)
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
            Route::New { .. } => Some(common::NEW_THREAD.get().to_owned()),
            Route::Settings(section) => Some(section.label().to_owned()),
            Route::Usage => Some(t!("Usage", "Utilisation").to_owned()),
            Route::PullRequests => Some(t!("Pull requests", "Pull requests").to_owned()),
            Route::NotFound => None,
        };
        document().set_title(&page_title(waiting, screen.as_deref()));
    });
}

/// Tells the server that the thread on screen was looked at, unless the user just marked it
/// unread there.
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
            .is_some_and(|thread| thread.is_unread() || News::unseen(&thread).is_some());
        let kept = app.ui.kept_unread.get();
        if let Some(id) = open.as_ref().filter(|id| {
            unread && kept.as_ref() != Some(id) && !document().hidden() && app.shell.full_access()
        }) {
            // Not worth a message: the next tick of the clock tries again.
            app.net.call_then(ThreadVisit { id: id.clone() }, |_| {});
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
        let incompatible = Connection::Incompatible(Side::Client);
        assert_eq!(gate(&incompatible, true), Gate::Waiting);
        assert_eq!(gate(&Connection::Barred, true), Gate::Waiting);
    }
}
