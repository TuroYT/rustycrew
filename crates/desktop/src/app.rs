//! The window and its life, from the first page to the end of the server.

#[cfg(target_os = "linux")]
use crate::drop::{self, Drag, Dropped};
#[cfg(windows)]
use crate::windows::{self, Stopped};
use crate::{
    backend::{Backend, News},
    folder::Folder,
    instance::Instance,
    language,
    leave::{self, Losses},
    links,
    menu::{Command, MenuBar},
    message::Message,
    view::View,
    window::{MIN_SIZE, Remembered, Screen},
};
use anyhow::Context;
use rustycrew_i18n::t;
use rustycrew_proto::PRODUCT;
use std::{process::ExitCode, time::Duration};
use tao::{
    dpi::LogicalSize,
    event::{Event as Happened, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy},
    window::{Fullscreen, Icon, Window, WindowBuilder},
};
use tokio::runtime::Runtime;

/// How long a page may take to say whether it has unsaved changes.
const PAGE_ANSWER: Duration = Duration::from_secs(1);
/// Windows ends a program that takes five seconds to answer when the session ends.
#[cfg(windows)]
const SESSION_END: Duration = Duration::from_secs(4);

/// What reaches the main thread from everywhere else.
pub enum Event {
    Server(News),
    Page(Message),
    Menu(Command),
    /// Another start of the program, with what lets this one take the focus.
    Raise(Option<String>),
    /// The address of a file to download.
    Download(String),
    Downloaded {
        name: Option<String>,
        done: bool,
    },
    #[cfg(target_os = "linux")]
    PageStopped,
    #[cfg(windows)]
    PageStopped(Stopped),
    #[cfg(target_os = "linux")]
    Dragged(Drag),
    /// The files of a drop, read.
    #[cfg(target_os = "linux")]
    Dropped(Vec<std::io::Result<Dropped>>),
    /// The page told whether it has unsaved changes, or had no more time to. Answers of an
    /// earlier `round` are too late.
    Checked {
        round: u32,
        unsaved: bool,
    },
    Counted(Losses),
    Answered(bool),
    /// The system asks this program to end.
    Terminated,
    /// Our server is gone, and everything is written.
    Ended,
}

struct Desktop {
    folder: Folder,
    instance: Instance,
    remembered: Remembered,
    view: View,
    menu: MenuBar,
    window: Window,
    backend: Backend,
    proxy: EventLoopProxy<Event>,
    runtime: Runtime,
    leaving: Leaving,
    /// Counts the times the user asked to quit.
    round: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Leaving {
    No,
    /// Looking for what would be lost, or asking about it.
    Asking,
    /// Waiting for the server to end.
    Ending,
}

pub fn run(folder: Folder, instance: Instance) -> anyhow::Result<ExitCode> {
    #[cfg(target_os = "linux")]
    {
        // The desktop finds the icon of the window and of its notifications through the first.
        gtk::glib::set_prgname(Some(crate::APP_ID));
        gtk::glib::set_application_name(PRODUCT);
        // Else the next line panics.
        gtk::init().context(t!(
            "cannot open a window, is there a screen?",
            "impossible d’ouvrir une fenêtre, y a-t-il un écran ?"
        ))?;
    }
    #[cfg(windows)]
    {
        if !windows::has_web_view() {
            return Ok(ExitCode::FAILURE);
        }
        prepare_windows();
    }
    let events: EventLoop<Event> = EventLoopBuilder::with_user_event().build();
    let mut desktop = Desktop::new(folder, instance, &events)?;
    events.run(move |event, _, control| {
        *control = ControlFlow::Wait;
        match event {
            Happened::NewEvents(StartCause::Init) => desktop.backend.open(),
            Happened::WindowEvent { event, .. } => desktop.on_window(&event),
            Happened::UserEvent(Event::Ended) => exit(control),
            Happened::UserEvent(Event::Terminated) if desktop.leaving == Leaving::Ending => {
                tracing::warn!("ended before the server did");
                exit(control);
            }
            Happened::UserEvent(event) => desktop.on_event(event),
            #[cfg(target_os = "macos")]
            Happened::Reopen { .. } => desktop.raise(None),
            // Also when the session ends, or an installer replaces our files. Then this is
            // the last thing that the program does.
            #[cfg(windows)]
            Happened::LoopDestroyed => desktop.end_at_once(),
            _ => {}
        }
    })
}

#[cfg(not(windows))]
fn exit(control: &mut ControlFlow) {
    *control = ControlFlow::Exit;
}

/// While a menu is open or the window is dragged, Windows runs a loop of its own, and the one
/// of the program would never see that it has to end.
#[cfg(windows)]
fn exit(_control: &mut ControlFlow) {
    std::process::exit(0);
}

impl Desktop {
    fn new(folder: Folder, instance: Instance, events: &EventLoop<Event>) -> anyhow::Result<Self> {
        let runtime = Runtime::new().context(t!(
            "cannot start threads",
            "impossible de démarrer les processus légers"
        ))?;
        let proxy = events.create_proxy();
        let remembered = Remembered::read(&folder);
        // Before the menus and the first page: the choice made in the page last time.
        rustycrew_i18n::set(remembered.language.lang(language::system()));
        let window = open_window(events, &remembered)?;
        let menu = MenuBar::new(&window, sender(&proxy, Event::Menu));
        let view = View::new(&window, &folder, &remembered, &proxy)?;
        let backend = Backend::new(
            folder.clone(),
            runtime.handle().clone(),
            sender(&proxy, Event::Server),
        );
        if let Err(error) = instance.listen(sender(&proxy, Event::Raise)) {
            tracing::warn!("a second start will not find this window: {error:#}");
        }
        runtime.spawn(watch_signals(proxy.clone()));
        Ok(Self {
            folder,
            instance,
            remembered,
            view,
            menu,
            window,
            backend,
            proxy,
            runtime,
            leaving: Leaving::No,
            round: 0,
        })
    }

    fn on_window(&mut self, event: &WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.ask_to_leave(),
            // The window is as large as before: the page is smaller.
            #[cfg(windows)]
            WindowEvent::Resized(_) if self.menu.is_shown(&self.window) => {}
            WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
                self.remembered.follow(&self.window);
            }
            // Often enough to survive a crash, and rare enough not to matter.
            WindowEvent::Focused(false) => self.remembered.write(&self.folder),
            _ => {}
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Server(news) => self.on_server(news),
            Event::Page(message) => self.on_message(message),
            Event::Menu(command) => self.on_command(command),
            Event::Raise(activation) => self.raise(activation),
            Event::Download(url) => self.view.download(&url),
            Event::Downloaded { name, done } => self.on_download(name, done),
            #[cfg(target_os = "linux")]
            Event::PageStopped => self.backend.open(),
            #[cfg(windows)]
            Event::PageStopped(stopped) => self.on_page_stopped(stopped),
            #[cfg(target_os = "linux")]
            Event::Dragged(drag) => self.on_drag(drag),
            #[cfg(target_os = "linux")]
            Event::Dropped(files) => self.on_dropped(&files),
            Event::Checked { round, unsaved } => self.on_checked(round, unsaved),
            Event::Counted(losses) => {
                leave::confirm(&self.window, losses, sender(&self.proxy, Event::Answered));
            }
            Event::Answered(true) | Event::Terminated => self.end(),
            Event::Answered(false) => self.leaving = Leaving::No,
            // Ends the event loop, which only its closure can do.
            Event::Ended => {}
        }
    }

    fn on_server(&mut self, news: News) {
        if self.leaving == Leaving::Ending {
            return;
        }
        let failed = match news {
            News::Ready(site) => self
                .view
                .show(&site)
                .err()
                .map(|error| format!("{error:#}")),
            News::Failed(reason) => Some(reason),
        };
        if let Some(reason) = failed {
            self.view.fail(reason);
        }
        self.view.focus();
    }

    fn on_message(&mut self, message: Message) {
        match message {
            Message::Look {
                choice,
                background,
                language,
            } => {
                self.remembered.look(choice, &background);
                self.remembered.language = language;
                let lang = language.lang(language::system());
                if lang != rustycrew_i18n::lang() {
                    rustycrew_i18n::set(lang);
                    self.menu.rebuild(&self.window);
                }
                self.window.set_theme(self.remembered.theme());
                #[cfg(windows)]
                self.view.set_theme(choice);
                if let Some((red, green, blue)) = self.remembered.background {
                    let colour = (red, green, blue, u8::MAX);
                    self.window.set_background_color(Some(colour));
                    self.view.paint_behind(colour);
                }
                // A change of the look is rare. The next start begins with it, after a crash too.
                self.remembered.write(&self.folder);
            }
            Message::Zoom { to } => {
                let factor = self.remembered.zoom(to);
                self.view.zoom(factor);
            }
            Message::Reload => self.backend.open(),
            Message::Retry => {
                self.view.start();
                self.backend.open();
            }
            Message::Fullscreen => self.toggle_fullscreen(),
            Message::Menu => {
                #[cfg(not(target_os = "macos"))]
                self.menu.toggle(&self.window);
            }
            Message::Raise => self.raise(None),
            Message::Close => self.ask_to_leave(),
            Message::OpenLogs => self.open_logs(),
        }
    }

    fn on_command(&mut self, command: Command) {
        #[cfg(not(target_os = "macos"))]
        self.menu.hide(&self.window);
        match command {
            Command::Settings => self.view.open_settings(),
            Command::Close => self.ask_to_leave(),
            Command::Reload => self.backend.open(),
            #[cfg(debug_assertions)]
            Command::Inspect => self.view.inspect(),
            Command::Zoom(to) => self.on_message(Message::Zoom { to }),
            Command::Fullscreen => self.toggle_fullscreen(),
            Command::Minimize => self.window.set_minimized(true),
            Command::OpenLogs => self.open_logs(),
        }
    }

    fn toggle_fullscreen(&self) {
        let next = match self.window.fullscreen() {
            Some(_) => None,
            None => Some(Fullscreen::Borderless(None)),
        };
        self.window.set_fullscreen(next);
    }

    fn open_logs(&self) {
        links::open(&self.folder.logs().display().to_string());
    }

    fn on_download(&self, name: Option<String>, done: bool) {
        let name = name.unwrap_or_else(|| t!("The file", "Le fichier").into());
        if done {
            self.view
                .notify(t!("Download finished", "Téléchargement terminé"), &name);
        } else {
            self.view.notify(
                t!("Download failed", "Échec du téléchargement"),
                &t!(
                    format!("{name} was not saved."),
                    format!("{name} n’a pas été enregistré.")
                ),
            );
        }
    }

    #[cfg(target_os = "linux")]
    fn on_drag(&self, drag: Drag) {
        match drag {
            Drag::Over => self.view.drag("dragover", None),
            Drag::Left => self.view.drag("dragleave", None),
            Drag::Dropped(paths) => {
                self.view.drag("dragleave", None);
                let proxy = self.proxy.clone();
                self.runtime.spawn_blocking(move || {
                    let _ = proxy.send_event(Event::Dropped(drop::read(&paths)));
                });
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn on_dropped(&self, files: &[std::io::Result<Dropped>]) {
        for file in files {
            match file {
                Ok(file) => self.view.drag("drop", Some(file)),
                Err(error) => self
                    .view
                    .notify(t!("Not attached", "Non joint"), &error.to_string()),
            }
        }
    }

    /// `activation` comes from the desktop. Without it, some only show that the window asks
    /// for attention.
    fn raise(&self, activation: Option<String>) {
        if self.leaving == Leaving::Ending {
            return;
        }
        self.window.set_minimized(false);
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::GtkWindowExt;
            use tao::platform::unix::WindowExtUnix;
            if let Some(activation) = activation {
                self.window.gtk_window().set_startup_id(&activation);
            }
            self.window.gtk_window().present();
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = activation;
            self.window.set_focus();
        }
        self.view.focus();
    }

    /// Quits at once unless something would be lost.
    fn ask_to_leave(&mut self) {
        if self.leaving != Leaving::No {
            return;
        }
        self.leaving = Leaving::Asking;
        self.round += 1;
        let round = self.round;
        let answer = sender(&self.proxy, move |unsaved| Event::Checked {
            round,
            unsaved,
        });
        self.view.check_unsaved(answer.clone());
        self.runtime.spawn(async move {
            tokio::time::sleep(PAGE_ANSWER).await;
            answer(false);
        });
    }

    fn on_checked(&mut self, round: u32, unsaved: bool) {
        if self.leaving != Leaving::Asking || round != self.round {
            return;
        }
        // The other answer to this round is not needed any more.
        self.round += 1;
        let (backend, proxy) = (self.backend.clone(), self.proxy.clone());
        self.runtime.spawn(async move {
            let working = backend.working().await;
            let _ = proxy.send_event(Event::Counted(Losses { working, unsaved }));
        });
    }

    /// Closes the window now, and the program once the agents and the server have ended.
    fn end(&mut self) {
        self.leaving = Leaving::Ending;
        self.remembered.write(&self.folder);
        self.instance.close_door();
        self.window.set_visible(false);
        let (backend, proxy) = (self.backend.clone(), self.proxy.clone());
        self.runtime.spawn(async move {
            backend.close().await;
            let _ = proxy.send_event(Event::Ended);
        });
    }
}

/// What Windows does to a program.
#[cfg(windows)]
impl Desktop {
    fn on_page_stopped(&mut self, stopped: Stopped) {
        if stopped == Stopped::Browser {
            let new = View::new(&self.window, &self.folder, &self.remembered, &self.proxy);
            let replaced = new.and_then(|new| self.view.replace(new, &self.window));
            if let Err(error) = replaced {
                tracing::error!("could not show the page again: {error:#}");
            }
        }
        self.backend.open();
    }

    fn end_at_once(&mut self) {
        self.remembered.write(&self.folder);
        self.instance.close_door();
        let close = self.backend.close();
        let ended = async { tokio::time::timeout(SESSION_END, close).await };
        if self.runtime.block_on(ended).is_err() {
            tracing::warn!("ended before the server did");
        }
    }
}

/// Turns what another thread has to say into an event of the main one.
fn sender<T>(
    proxy: &EventLoopProxy<Event>,
    event: impl Fn(T) -> Event + Clone + Send + Sync + 'static,
) -> impl Fn(T) + Clone + Send + Sync + 'static {
    let proxy = proxy.clone();
    move |value| {
        // Fails only once the program ends.
        let _ = proxy.send_event(event(value));
    }
}

fn open_window(events: &EventLoop<Event>, remembered: &Remembered) -> anyhow::Result<Window> {
    let screens: Vec<Screen> = events
        .available_monitors()
        .map(|monitor| Screen::of(&monitor))
        .collect();
    // Elsewhere the desktop makes a window fit.
    let too_large = cfg!(windows)
        && events
            .primary_monitor()
            .is_some_and(|monitor| remembered.outgrows(&Screen::of(&monitor)));
    let mut builder = WindowBuilder::new()
        .with_title(PRODUCT)
        .with_inner_size(LogicalSize::new(remembered.size.0, remembered.size.1))
        .with_min_inner_size(LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1))
        .with_maximized(remembered.maximized || too_large)
        .with_theme(remembered.theme());
    #[cfg(not(windows))]
    {
        builder = builder.with_window_icon(icon());
    }
    if let Some(place) = remembered.place(&screens) {
        builder = builder.with_position(place);
    }
    #[cfg(windows)]
    {
        use tao::platform::windows::WindowBuilderExtWindows;
        let scale = events
            .primary_monitor()
            .map_or(1.0, |monitor| monitor.scale_factor());
        builder = builder
            .with_window_icon(icon(16.0 * scale))
            .with_taskbar_icon(icon(32.0 * scale));
    }
    if let Some((red, green, blue)) = remembered.background {
        builder = builder.with_background_color((red, green, blue, u8::MAX));
    }
    builder.build(events).context(t!(
        "cannot open a window",
        "impossible d’ouvrir une fenêtre"
    ))
}

#[cfg(windows)]
fn prepare_windows() {
    // Without the entry in the Start menu, the taskbar finds no icon for the name.
    if windows::is_installed()
        && let Err(error) = rustycrew_platform::set_app_id(windows::APP_ID)
    {
        tracing::warn!("Windows does not know the name of this program: {error}");
    }
    // Before anything is started.
    if let Err(error) = rustycrew_platform::console::share_hidden() {
        tracing::warn!("agents will be ended without being asked to stop first: {error}");
    }
}

/// The icon of the program, which has every size.
#[cfg(windows)]
fn icon(size: f64) -> Option<Icon> {
    use tao::{dpi::PhysicalSize, platform::windows::IconExtWindows};
    /// What the build script calls it.
    const ICON: u16 = 1;
    let size = size.round() as u32;
    Icon::from_resource(ICON, Some(PhysicalSize::new(size, size)))
        .inspect_err(|error| tracing::warn!("no icon: {error}"))
        .ok()
}

/// For desktops that do not take it from the `.desktop` file.
#[cfg(not(windows))]
fn icon() -> Option<Icon> {
    let picture = image::load_from_memory(include_bytes!("../icons/rustycrew.png"))
        .ok()?
        .into_rgba8();
    let (width, height) = picture.dimensions();
    Icon::from_rgba(picture.into_raw(), width, height).ok()
}

/// Another program that asks this one to end.
#[cfg(windows)]
async fn watch_signals(proxy: EventLoopProxy<Event>) {
    let mut asks = match rustycrew_platform::stop::Asks::new() {
        Ok(asks) => asks,
        Err(error) => return tracing::warn!("nobody can ask this program to end: {error}"),
    };
    loop {
        asks.next().await;
        if proxy.send_event(Event::Terminated).is_err() {
            return;
        }
    }
}

/// Ctrl+C in a terminal, `kill`, or the end of the session.
#[cfg(unix)]
async fn watch_signals(proxy: EventLoopProxy<Event>) {
    loop {
        if !signal().await || proxy.send_event(Event::Terminated).is_err() {
            return;
        }
    }
}

/// False when this program cannot know.
#[cfg(unix)]
async fn signal() -> bool {
    use tokio::signal::unix::{SignalKind, signal};
    let kinds = [SignalKind::terminate(), SignalKind::hangup()].map(signal);
    let [Ok(mut terminate), Ok(mut hangup)] = kinds else {
        return false;
    };
    tokio::select! {
        _ = terminate.recv() => true,
        _ = hangup.recv() => true,
        interrupted = tokio::signal::ctrl_c() => interrupted.is_ok(),
    }
}
